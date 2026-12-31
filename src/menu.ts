import { LogicalPosition } from "@tauri-apps/api/dpi";
import { CheckMenuItem, Menu, MenuItem } from "@tauri-apps/api/menu";

type Entry<T> = [text: string, run: (subject: T) => void, checked?: (subject: T) => boolean] | null;

export class ContextMenu<T> {
  private menu?: Promise<Menu>;
  private checks: [CheckMenuItem, (subject: T) => boolean][] = [];
  private subject!: T;

  constructor(private entries: Entry<T>[]) {}

  async popup(e: MouseEvent, subject: T) {
    e.preventDefault();
    this.subject = subject;
    const menu = await (this.menu ??= this.build());
    await Promise.all(this.checks.map(([item, checked]) => item.setChecked(checked(subject))));
    await menu.popup(new LogicalPosition(e.clientX, e.clientY));
  }

  private async build() {
    return Menu.new({ items: await Promise.all(this.entries.map((entry) => this.item(entry))) });
  }

  private async item(entry: Entry<T>) {
    if (!entry) return { item: "Separator" as const };
    const [text, run, checked] = entry;
    const action = () => run(this.subject);
    if (!checked) return MenuItem.new({ text, action });
    const item = await CheckMenuItem.new({ text, action });
    this.checks.push([item, checked]);
    return item;
  }
}
