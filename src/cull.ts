import { icons } from "./icons";

const STORAGE_KEY = "looky.sortFolders";
const OPEN_KEY = "looky.sortFoldersOpen";
const OUTPUT_KEY = "looky.outputSlot";
const PLACEHOLDERS = ["Keep", "Maybe", "Edit", "Reject", "Share", "Archive", "Print", "Family", "Later"];

export const SLOTS = PLACEHOLDERS.length;

export class SortFolders {
  private names = load();
  private rows: HTMLLIElement[];
  private inputs: HTMLInputElement[];
  private outputs: HTMLButtonElement[];
  private outputSlot = Number(localStorage.getItem(OUTPUT_KEY));
  private returnFocus: HTMLElement | null = null;

  constructor(
    private drawer: HTMLElement,
    private onChange: () => void,
    private onToggle: (open: boolean) => void,
  ) {
    const list = drawer.querySelector("ol")!;
    list.innerHTML = PLACEHOLDERS.map(
      (placeholder, i) =>
        `<li><label><kbd>${i + 1}</kbd><span class="visually-hidden">Folder for key ${i + 1}</span><input placeholder="${placeholder}" autocomplete="off" spellcheck="false" /></label><button class="icon-button slot-output" aria-label="Output to folder ${i + 1}" data-tip="Output folder">${icons.video}</button></li>`,
    ).join("");
    this.rows = [...list.querySelectorAll("li")];
    this.inputs = this.rows.map((row) => row.querySelector("input")!);
    this.inputs.forEach((input, i) => {
      input.value = this.names[i];
      input.addEventListener("blur", () => this.save());
      input.addEventListener("keydown", (e) => this.onKey(e, i));
    });
    this.outputs = this.rows.map((row) => row.querySelector("button")!);
    this.outputs.forEach((button, i) => button.addEventListener("click", () => this.pickOutput(i + 1)));
    this.syncOutput();
    drawer.addEventListener("focusin", (e) => {
      const from = e.relatedTarget as HTMLElement | null;
      if (!from || !drawer.contains(from)) this.returnFocus = from;
    });
    const close = drawer.querySelector<HTMLElement>('[data-action="close"]')!;
    close.innerHTML = icons.close;
    close.addEventListener("click", () => this.toggle(false));
    drawer.hidden = localStorage.getItem(OPEN_KEY) === "0";
  }

  get isOpen() {
    return !this.drawer.hidden;
  }

  name(slot: number) {
    return this.names[slot - 1] ?? "";
  }

  get output() {
    return this.name(this.outputSlot);
  }

  toggle(open = !this.isOpen) {
    if (!open && this.drawer.contains(document.activeElement)) this.leave();
    this.drawer.hidden = !open;
    localStorage.setItem(OPEN_KEY, open ? "1" : "0");
    this.onToggle(open);
    if (open && !this.names.some(Boolean)) this.inputs[0].focus();
  }

  flash(slot: number) {
    const row = this.rows[slot - 1];
    row.classList.remove("hit");
    void row.offsetWidth;
    row.classList.add("hit");
  }

  private pickOutput(slot: number) {
    this.save();
    this.outputSlot = slot === this.outputSlot ? 0 : slot;
    this.syncOutput();
  }

  private syncOutput() {
    if (!this.output) this.outputSlot = 0;
    localStorage.setItem(OUTPUT_KEY, String(this.outputSlot));
    this.outputs.forEach((button, i) => button.setAttribute("aria-pressed", String(i + 1 === this.outputSlot)));
  }

  private onKey(e: KeyboardEvent, i: number) {
    e.stopPropagation();
    if (e.key === "Escape") this.inputs[i].value = this.names[i];
    if (e.key === "Escape" || e.key === "Enter") {
      e.preventDefault();
      this.leave();
    }
  }

  private leave() {
    const target = this.returnFocus;
    this.returnFocus = null;
    if (target?.isConnected) target.focus({ preventScroll: true });
    else (document.activeElement as HTMLElement | null)?.blur();
  }

  private save() {
    const names = this.inputs.map((input) => clean(input.value));
    this.inputs.forEach((input, i) => (input.value = names[i]));
    if (names.every((name, i) => name === this.names[i])) return;
    this.names = names;
    localStorage.setItem(STORAGE_KEY, JSON.stringify(this.names));
    this.syncOutput();
    this.onChange();
  }
}

function clean(name: string) {
  return name.trim().replace(/^[\\/]+|[\\/]+$/g, "");
}

function load(): string[] {
  const raw = localStorage.getItem(STORAGE_KEY);
  const names = raw ? (JSON.parse(raw) as string[]) : [];
  return Array.from({ length: SLOTS }, (_, i) => clean(names[i] ?? ""));
}
