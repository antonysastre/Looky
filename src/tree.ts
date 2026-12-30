import { listen } from "@tauri-apps/api/event";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  baseName,
  collator,
  createFolder,
  listFolders,
  moveKeyOf,
  parentDir,
  rebase,
  renameFolder,
  watchFolders,
  type Folder,
  type Listing,
} from "./api";
import { icons } from "./icons";
import { ContextMenu } from "./menu";

interface Row extends Folder {
  level: number;
}

interface Options {
  onOpen: (folder: string) => void;
  onFocus: (folder: string) => void;
  onMoved: (from: string, to: string) => void;
  onTrash: (folder: string) => void;
  onHint: (text: string) => void;
}

export class FolderTree {
  root = "";
  private current = "";
  private active = "";
  private rows: Row[] = [];
  private expanded = new Set<string>();
  private listings = new Map<string, Listing>();
  private requests = new Map<string, number>();
  private requestId = 0;
  private revealing = false;
  private watching: Promise<unknown> = Promise.resolve();
  private editing = "";
  private input: HTMLInputElement | null = null;
  private menuRow = "";
  private rowMenu = new ContextMenu<string>([
    ["New Folder", (path) => this.create(path)],
    ["Rename", (path) => this.edit(path)],
    null,
    ["Show in Finder", (path) => revealItemInDir(path)],
    null,
    ["Move to Trash", (path) => this.opts.onTrash(path)],
  ]);
  private blankMenu = new ContextMenu<string>([["New Folder", (path) => this.create(path)]]);

  constructor(
    private el: HTMLElement,
    private opts: Options,
  ) {
    el.addEventListener("click", (e) => this.onClick(e));
    el.addEventListener("keydown", (e) => this.onKey(e));
    el.addEventListener("contextmenu", (e) => this.onMenu(e));
    listen<{ root: string; folders: string[] | null }>("folders-changed", ({ payload }) => {
      if (payload.root === this.root) this.reload(payload.folders);
    });
  }

  show(folder: string, asRoot = false) {
    if (folder !== this.root && (asRoot || !this.holds(folder))) this.setRoot(folder);
    this.current = this.active = folder;
    this.expanded.add(this.root);
    for (let dir = folder; dir !== this.root; ) this.expanded.add((dir = parentDir(dir)));
    this.revealing = true;
    this.sync();
  }

  isFocusedOn(folder: string) {
    const active = document.activeElement;
    return active instanceof HTMLElement && active.parentElement === this.el && active.dataset.path === folder;
  }

  aim(x?: number, y?: number) {
    const hit = x === undefined || y === undefined ? null : document.elementFromPoint(x, y);
    const row = hit?.closest<HTMLElement>(".tree-row");
    const target = row && this.el.contains(row) ? row : null;
    this.el.querySelector(".drop")?.classList.remove("drop");
    target?.classList.add("drop");
    return target?.dataset.path ?? null;
  }

  private holds(folder: string) {
    if (!this.root) return false;
    return folder === this.root || folder.startsWith(this.root.endsWith("/") ? this.root : `${this.root}/`);
  }

  private setRoot(root: string) {
    this.root = root;
    this.listings.clear();
    this.requests.clear();
    this.watching = this.watching.then(() => watchFolders(root)).catch(() => undefined);
  }

  private load(dir: string) {
    const id = ++this.requestId;
    this.requests.set(dir, id);
    return listFolders(dir)
      .catch((): Listing => ({ count: 0, folders: [] }))
      .then((listing) => {
        if (this.requests.get(dir) !== id) return;
        listing.folders.sort((a, b) => collator.compare(a.name, b.name));
        this.listings.set(dir, listing);
        this.sync();
      });
  }

  private reload(folders: string[] | null) {
    const dirs = folders ? new Set(folders.flatMap((folder) => [folder, parentDir(folder)])) : [...this.requests.keys()];
    for (const dir of dirs) if (this.requests.has(dir)) this.load(dir);
  }

  private toggle(path: string, open = !this.expanded.has(path)) {
    if (open) this.expanded.add(path);
    else this.expanded.delete(path);
    this.sync();
  }

  private async onMenu(e: MouseEvent) {
    if (this.input) return;
    const row = (e.target as HTMLElement).closest<HTMLElement>(".tree-row");
    const path = row?.dataset.path;
    if (!row || !path) return this.blankMenu.popup(e, this.root);
    this.menuRow = path;
    row.classList.add("targeted");
    try {
      await this.rowMenu.popup(e, path);
    } finally {
      if (this.menuRow === path) this.menuRow = "";
      this.el.querySelector(".targeted")?.classList.remove("targeted");
    }
  }

  private async create(parent: string) {
    try {
      const folder = await createFolder(parent);
      this.expanded.add(parent);
      await this.load(parent);
      this.edit(folder);
    } catch (error) {
      this.opts.onHint(`Couldn’t create a folder: ${error}`);
    }
  }

  private edit(path: string) {
    if (this.input || !this.rows.some((row) => row.path === path)) return;
    this.editing = this.active = path;
    this.sync();
    this.input = this.el.querySelector("input");
    this.input?.addEventListener("blur", () => this.finishEdit(true));
    this.input?.focus({ preventScroll: true });
    this.input?.select();
    this.input?.scrollIntoView({ block: "nearest" });
  }

  private async finishEdit(save: boolean) {
    const path = this.editing;
    const name = this.input?.value.trim();
    if (!this.input) return;
    this.input = null;
    this.editing = "";
    this.sync();
    if (!save || !name || name === baseName(path)) return;
    try {
      this.moved(path, await renameFolder(path, name));
    } catch (error) {
      this.opts.onHint(`Couldn’t rename “${baseName(path)}”: ${error}`);
    }
  }

  private moved(from: string, to: string) {
    const move = (path: string) => rebase(path, from, to);
    this.expanded = new Set([...this.expanded].map(move));
    this.current = move(this.current);
    this.active = move(this.active);
    if (this.root === from) this.setRoot(to);
    if (this.root === to) this.sync();
    else this.load(parentDir(to));
    this.opts.onMoved(from, to);
  }

  private sync() {
    if (this.input) return;
    const rows: Row[] = [];
    const visit = (folder: Folder, level: number) => {
      rows.push({ ...folder, level });
      if (!this.expanded.has(folder.path)) return;
      if (!this.requests.has(folder.path)) this.load(folder.path);
      for (const child of this.listings.get(folder.path)?.folders ?? []) visit(child, level + 1);
    };
    const top = this.listings.get(this.root);
    visit({ path: this.root, name: baseName(this.root), count: top?.count ?? 0, hasFolders: Boolean(top?.folders.length) }, 1);
    this.rows = rows;
    if (!rows.some((row) => row.path === this.active)) this.active = this.root;

    const focused = this.el.contains(document.activeElement);
    this.el.replaceChildren(...rows.map((row) => this.createRow(row)));
    if (focused) this.focusActive();
    const selected = this.revealing && this.el.querySelector('[aria-selected="true"]');
    if (!selected) return;
    this.revealing = false;
    selected.scrollIntoView({ block: "nearest" });
  }

  private createRow(row: Row) {
    const el = document.createElement("div");
    el.className = "tree-row";
    el.classList.toggle("targeted", row.path === this.menuRow);
    el.setAttribute("role", "treeitem");
    el.setAttribute("aria-level", String(row.level));
    el.setAttribute("aria-selected", String(row.path === this.current));
    if (row.hasFolders) el.setAttribute("aria-expanded", String(this.expanded.has(row.path)));
    el.tabIndex = row.path === this.active ? 0 : -1;
    el.dataset.path = row.path;
    el.style.setProperty("--level", String(row.level));
    el.innerHTML = `<span class="tree-twist" aria-hidden="true">${row.hasFolders ? icons.next : ""}</span><span class="tree-name"></span><span class="tree-count"></span>`;
    el.children[1].textContent = row.name;
    el.children[2].textContent = row.count ? row.count.toLocaleString() : "";
    if (row.path !== this.editing) return el;
    const input = document.createElement("input");
    input.className = "tree-input";
    input.value = row.name;
    input.autocomplete = "off";
    input.spellcheck = false;
    input.setAttribute("aria-label", `Name of ${row.name}`);
    el.children[1].replaceWith(input);
    return el;
  }

  private focusActive() {
    const el = this.el.querySelector<HTMLElement>('[tabindex="0"]');
    el?.focus({ preventScroll: true });
    el?.scrollIntoView({ block: "nearest" });
  }

  private activate(row: Row | undefined) {
    if (!row) return;
    this.active = row.path;
    this.sync();
  }

  private onClick(e: MouseEvent) {
    const target = e.target as HTMLElement;
    const path = target.closest<HTMLElement>(".tree-row")?.dataset.path;
    const row = this.rows.find((r) => r.path === path);
    if (!row || target === this.input) return;
    if (row.hasFolders && target.closest(".tree-twist")) {
      this.active = row.path;
      return this.toggle(row.path);
    }
    if (e.detail > 1) this.opts.onFocus(row.path);
    else this.opts.onOpen(row.path);
  }

  private onEditKey(e: KeyboardEvent) {
    e.stopPropagation();
    if (e.key !== "Enter" && e.key !== "Escape") return;
    e.preventDefault();
    this.finishEdit(e.key === "Enter");
  }

  private onKey(e: KeyboardEvent) {
    if (this.input) return this.onEditKey(e);
    const focused = (e.target as HTMLElement).closest<HTMLElement>(".tree-row")?.dataset.path;
    if (e.metaKey && e.key === "Backspace" && focused) {
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) this.opts.onTrash(focused);
      return;
    }
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const index = this.rows.findIndex((row) => row.path === this.active);
    const row = this.rows[index];
    if (!row) return;
    const key = moveKeyOf(e);
    const open = row.hasFolders && this.expanded.has(row.path);
    if (key === "ArrowDown") this.activate(this.rows[index + 1]);
    else if (key === "ArrowUp") this.activate(this.rows[index - 1]);
    else if (key === "Home") this.activate(this.rows[0]);
    else if (key === "End") this.activate(this.rows[this.rows.length - 1]);
    else if (key === "ArrowRight" && open) this.activate(this.rows[index + 1]);
    else if (key === "ArrowRight" && row.hasFolders) this.toggle(row.path, true);
    else if (key === "ArrowLeft" && open) this.toggle(row.path, false);
    else if (key === "ArrowLeft") this.activate(this.rows.slice(0, index).reverse().find((r) => r.level < row.level));
    else if (key === "Enter" || key === " ") this.opts.onOpen(row.path);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }
}
