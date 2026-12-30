import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu, MenuItem } from "@tauri-apps/api/menu";

type Entry<T> = [text: string, run: (subject: T) => void] | null;

export class ContextMenu<T> {
  private menu?: Promise<Menu>;
  private subject!: T;

  constructor(private entries: Entry<T>[]) {}

  async popup(e: MouseEvent, subject: T) {
    e.preventDefault();
    this.subject = subject;
    const menu = await (this.menu ??= this.build());
    await menu.popup(new LogicalPosition(e.clientX, e.clientY));
  }

  private async build() {
    const items = await Promise.all(
      this.entries.map((entry) =>
        entry
          ? MenuItem.new({ text: entry[0], action: () => entry[1](this.subject) })
          : { item: "Separator" as const },
      ),
    );
    return Menu.new({ items });
  }
}
