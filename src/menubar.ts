import { CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu } from "@tauri-apps/api/menu";
import { LogicalPosition } from "@tauri-apps/api/dpi";
import { baseName } from "./api";

type Command = { text: string; label?: () => string; keys?: string; run: () => void; enabled?: () => boolean; checked?: () => boolean };
type Predefined = NonNullable<Parameters<typeof PredefinedMenuItem.new>[0]>;
type Entry = Command | Submenu | Predefined | null;
type Item = MenuItem | CheckMenuItem;

interface Tracked {
  command: Command;
  item: Item;
  text: string;
  enabled: boolean;
  checked?: boolean;
}

export interface Recent {
  folders: () => string[];
  open: (folder: string) => void;
  clear: () => void;
}

const isTextField = (el: Element | null) =>
  el instanceof HTMLInputElement && el.type !== "range";

export function outsideText(run: () => void) {
  return () => {
    if (!isTextField(document.activeElement)) run();
  };
}

export function orInText(command: "undo" | "selectAll", run: () => void) {
  return () => {
    if (isTextField(document.activeElement)) document.execCommand(command);
    else run();
  };
}

export class MenuBar {
  private tracked: Tracked[] = [];
  private items = new Map<Command, Item>();
  private recentMenu?: Submenu;
  private recentItems: Item[] = [];
  private recentKey = "";
  private queued = false;
  private work: Promise<unknown> = Promise.resolve();
  private popupMenu?: Menu;

  constructor(private recent: Recent) {}

  async submenu(text: string, entries: Entry[]) {
    const items = await Promise.all(
      entries.map((entry) => {
        if (entry === null) return PredefinedMenuItem.new({ item: "Separator" });
        if (entry instanceof Submenu) return entry;
        if ("run" in entry) return this.command(entry);
        return PredefinedMenuItem.new(entry);
      }),
    );
    return Submenu.new({ text, items });
  }

  async recentSubmenu() {
    this.recentMenu = await Submenu.new({ text: "Open Recent" });
    return this.recentMenu;
  }

  async install(menus: Submenu[], popup: (Command | null)[]) {
    const bar = await Menu.new({ items: menus });
    await bar.setAsAppMenu();
    this.popupMenu = await Menu.new({
      items: popup.map((command) => (command ? this.items.get(command)! : { item: "Separator" as const })),
    });
    this.sync();
  }

  popup(anchor: HTMLElement) {
    const { left, bottom } = anchor.getBoundingClientRect();
    return this.popupMenu?.popup(new LogicalPosition(left, bottom + 4));
  }

  sync() {
    if (this.queued) return;
    this.queued = true;
    requestAnimationFrame(() => {
      this.queued = false;
      this.work = this.work.then(() => this.apply()).catch(console.error);
    });
  }

  private async command(command: Command) {
    const enabled = command.enabled?.() ?? true;
    const checked = command.checked?.();
    let tracked: Tracked;
    const action = () => {
      if (command.checked) tracked.checked = undefined;
      if (!document.querySelector("dialog[open]")) command.run();
      this.sync();
    };
    const text = command.label?.() ?? command.text;
    const options = { text, accelerator: command.keys, enabled, action };
    const item = checked === undefined ? await MenuItem.new(options) : await CheckMenuItem.new({ ...options, checked });
    tracked = { command, item, text, enabled, checked };
    this.tracked.push(tracked);
    this.items.set(command, item);
    return item;
  }

  private async apply() {
    for (const entry of this.tracked) {
      const enabled = entry.command.enabled?.() ?? true;
      if (enabled !== entry.enabled) {
        entry.enabled = enabled;
        await entry.item.setEnabled(enabled);
      }
      const text = entry.command.label?.() ?? entry.text;
      if (text !== entry.text) {
        entry.text = text;
        await entry.item.setText(text);
      }
      const checked = entry.command.checked?.();
      if (checked !== undefined && checked !== entry.checked) {
        entry.checked = checked;
        await (entry.item as CheckMenuItem).setChecked(checked);
      }
    }
    await this.applyRecent();
  }

  private async applyRecent() {
    const menu = this.recentMenu;
    const folders = this.recent.folders();
    const key = folders.join("\n");
    if (!menu || key === this.recentKey) return;
    this.recentKey = key;
    for (const item of this.recentItems) {
      await menu.remove(item);
      await item.close();
    }
    this.recentItems = await Promise.all([
      ...folders.map((folder) => MenuItem.new({ text: baseName(folder), action: () => this.recent.open(folder) })),
      MenuItem.new({ text: "Clear Menu", enabled: folders.length > 0, action: () => this.recent.clear() }),
    ]);
    await menu.append(this.recentItems);
  }
}

export const commands = <T extends Record<string, Command>>(list: T): Record<keyof T, Command> => list;
