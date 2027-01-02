import { baseName, parentDir } from "./api";

const STORAGE_KEY = "looky.sortFolders";
const OPEN_KEY = "looky.sortFoldersOpen";

export const SLOTS = 9;

export type Pile = "keep" | "delete";

export const PILES: Record<Pile, string> = { keep: "Keep", delete: "Delete" };

const PILE_ORDER = Object.keys(PILES) as Pile[];

export function pileOf(folder: string): Pile | null {
  const name = baseName(folder).toLowerCase();
  return PILE_ORDER.find((pile) => PILES[pile].toLowerCase() === name) ?? null;
}

export function pileRank(folder: string) {
  const pile = pileOf(folder);
  return pile ? PILE_ORDER.indexOf(pile) : PILE_ORDER.length;
}

export function homeOf(path: string) {
  const folder = parentDir(path);
  return pileOf(folder) ? parentDir(folder) : folder;
}

export function pileFolder(path: string, pile: Pile) {
  return `${homeOf(path).replace(/\/$/, "")}/${PILES[pile]}`;
}

export class SortFolders {
  private names = load();
  private rows: HTMLLIElement[];
  private inputs: HTMLInputElement[];
  private returnFocus: HTMLElement | null = null;

  constructor(
    private drawer: HTMLElement,
    private onChange: () => void,
    private onToggle: (open: boolean) => void,
  ) {
    const list = drawer.querySelector("ol")!;
    list.innerHTML = Array.from(
      { length: SLOTS },
      (_, i) =>
        `<li><label><kbd>${i + 1}</kbd><span class="visually-hidden">Folder for key ${i + 1}</span><input placeholder=" " autocomplete="off" spellcheck="false" /></label></li>`,
    ).join("");
    this.rows = [...list.querySelectorAll("li")];
    this.inputs = this.rows.map((row) => row.querySelector("input")!);
    this.inputs.forEach((input, i) => {
      input.value = this.names[i];
      input.addEventListener("blur", () => this.save());
      input.addEventListener("keydown", (e) => this.onKey(e, i));
    });
    drawer.addEventListener("focusin", (e) => {
      const from = e.relatedTarget as HTMLElement | null;
      if (!from || !drawer.contains(from)) this.returnFocus = from;
    });
    drawer.hidden = localStorage.getItem(OPEN_KEY) !== "1";
  }

  get isOpen() {
    return !this.drawer.hidden;
  }

  name(slot: number) {
    return this.names[slot - 1] ?? "";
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
