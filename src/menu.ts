import { LogicalPosition } from "@tauri-apps/api/dpi";
import { CheckMenuItem, Menu, MenuItem } from "@tauri-apps/api/menu";

type Entry<T> = [text: string | ((subject: T) => string), run: (subject: T) => void, checked?: (subject: T) => boolean] | null;

let turn: Promise<unknown> = Promise.resolve();

export function inTurn<T>(run: () => Promise<T>): Promise<T> {
  const next = turn.then(run, run);
  turn = next.catch(() => undefined);
  return next;
}

export class ContextMenu<T> {
  private menu?: Promise<Menu>;
  private checks: [CheckMenuItem, (subject: T) => boolean][] = [];
  private labels: [MenuItem | CheckMenuItem, (subject: T) => string][] = [];
  private subject!: T;

  constructor(private entries: Entry<T>[]) {}

  popup(e: MouseEvent, subject: T) {
    e.preventDefault();
    const at = new LogicalPosition(e.clientX, e.clientY);
    return inTurn(async () => {
      this.subject = subject;
      const menu = await (this.menu ??= this.build());
      await Promise.all([
        ...this.checks.map(([item, checked]) => item.setChecked(checked(subject))),
        ...this.labels.map(([item, label]) => item.setText(label(subject))),
      ]);
      await menu.popup(at);
    });
  }

  private async build() {
    return Menu.new({ items: await Promise.all(this.entries.map((entry) => this.item(entry))) });
  }

  private async item(entry: Entry<T>) {
    if (!entry) return { item: "Separator" as const };
    const [label, run, checked] = entry;
    const action = () => run(this.subject);
    const text = typeof label === "string" ? label : label(this.subject);
    const item = checked ? await CheckMenuItem.new({ text, action }) : await MenuItem.new({ text, action });
    if (typeof label !== "string") this.labels.push([item, label]);
    if (checked) this.checks.push([item as CheckMenuItem, checked]);
    return item;
  }
}
