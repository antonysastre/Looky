const STORAGE_KEY = "looky.sortFolders";

export const SLOTS = 4;

export class SortFolders {
  private names: string[];
  private inputs: HTMLInputElement[];
  private previousFocus: Element | null = null;

  constructor(
    private dialog: HTMLDialogElement,
    private onChange: () => void,
  ) {
    this.names = load();
    this.inputs = [...dialog.querySelectorAll<HTMLInputElement>("input")];
    dialog.querySelector('[data-action="cancel"]')!.addEventListener("click", () => dialog.close());
    dialog.addEventListener("close", () => {
      if (dialog.returnValue === "save") this.save(this.inputs.map((i) => i.value));
      (this.previousFocus as HTMLElement | null)?.focus?.({ preventScroll: true });
    });
  }

  get isOpen() {
    return this.dialog.open;
  }

  name(slot: number) {
    return this.names[slot - 1] ?? "";
  }

  summary() {
    const set = this.names.map((name, i) => (name ? `${i + 1} ${name}` : "")).filter(Boolean);
    return set.length ? `Sort folders: ${set.join(" · ")}` : "Sort folders";
  }

  edit(slot = 1) {
    this.previousFocus = document.activeElement;
    this.inputs.forEach((input, i) => (input.value = this.names[i] ?? ""));
    this.dialog.returnValue = "";
    this.dialog.showModal();
    this.inputs[slot - 1].focus();
    this.inputs[slot - 1].select();
  }

  private save(values: string[]) {
    this.names = values.map(clean);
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
