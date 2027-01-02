import { aspectOf, mediaUrl, nameTags, parentDir, TAG_RING, thumbUrl, type MediaItem } from "./api";
import { pileOf } from "./cull";
import { watchDrag, type Drag } from "./drag";
import { firstRowBelow, justify, type Layout, type Span } from "./layout";
import { icons } from "./icons";

const GAP = 4;
const PADDING = 12;
const OVERSCAN = 800;
const HEADER_HEIGHT = 48;
const STICKY_HEIGHT = 36;
const GLIDE_MS = 200;
const LOADS = Math.max(2, navigator.hardwareConcurrency || 4);

export interface Section extends Span {
  key: string;
  path: string[];
  folders: (string | null)[];
  detail: string;
}

interface Options {
  onOpen: (index: number) => void;
  onFolder: (folder: string) => void;
  onMarks: (paths: string[]) => void;
  onSelect: () => void;
  onDrag: (paths: string[]) => Drag | null;
  onMenu: (e: MouseEvent, paths: string[]) => void;
}

export class Grid {
  private items: MediaItem[] = [];
  private sections: Section[] = [];
  private layout: Layout = { rows: [], headers: [], height: 0 };
  private rowOf: number[] = [];
  private tiles = new Map<number, HTMLElement>();
  private headers = new Map<number, HTMLElement>();
  private spareTiles = new Map<string, HTMLElement>();
  private spareHeaders = new Map<string, HTMLElement>();
  private loading = new Set<HTMLImageElement>();
  private glideTimer = 0;
  private indexOf = new Map<string, number>();
  private markOrder = new Map<string, number>();
  private numbered = false;
  private pivot: string | null = null;
  private pending = new Set<string>();
  private canvas: HTMLElement;
  private sticky: HTMLElement;
  private stickySection = -1;
  private frame = 0;
  private learnTimer = 0;
  private rowHeight = 220;
  private width = 0;
  selected = -1;
  marked: string[] = [];

  constructor(
    private scroller: HTMLElement,
    private opts: Options,
  ) {
    this.canvas = document.createElement("div");
    this.canvas.className = "grid-canvas";
    this.canvas.setAttribute("role", "presentation");
    scroller.append(this.canvas);

    this.sticky = document.createElement("div");
    this.sticky.className = "section-sticky";
    this.sticky.hidden = true;
    this.sticky.setAttribute("aria-hidden", "true");
    scroller.after(this.sticky);
    this.sticky.addEventListener("click", (e) => this.followLink(e));

    scroller.addEventListener("scroll", () => this.schedule(), { passive: true });
    new ResizeObserver(() => {
      if (this.scroller.clientWidth !== this.width) this.relayoutInPlace();
    }).observe(scroller);

    this.canvas.addEventListener("click", (e) => {
      if (this.followLink(e)) return;
      const tile = (e.target as HTMLElement).closest<HTMLElement>(".tile");
      const adding = e.metaKey || e.ctrlKey;
      if (!tile) return void (!adding && !e.shiftKey && this.clearMarks());
      const index = Number(tile.dataset.index);
      if (e.shiftKey) return this.extendTo(index, adding, false);
      if (adding) return this.toggleMark(index);
      this.clearMarks();
      this.select(index, false);
    });
    this.canvas.addEventListener("pointerdown", (e) => {
      const path = (e.target as HTMLElement).closest<HTMLElement>(".tile")?.dataset.path;
      if (!path || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey) return;
      watchDrag(e, () => this.opts.onDrag(this.selectionAt(path)));
    });
    this.canvas.addEventListener("contextmenu", (e) => {
      const path = (e.target as HTMLElement).closest<HTMLElement>(".tile")?.dataset.path;
      const paths = path ? this.selectionAt(path) : [];
      if (paths.length) this.opts.onMenu(e, paths);
    });
    this.canvas.addEventListener("dblclick", (e) => {
      const tile = (e.target as HTMLElement).closest<HTMLElement>(".tile");
      if (tile) this.opts.onOpen(Number(tile.dataset.index));
    });
  }

  setItems(items: MediaItem[], selected = -1, sections: Section[] = [], keepScroll = false) {
    for (const tile of this.tiles.values()) {
      if (tile.classList.contains("loaded")) this.spareTiles.set(tile.dataset.path!, tile);
      else tile.remove();
    }
    this.tiles.clear();
    this.items = items;
    this.sections = sections;
    this.stickySection = -1;
    this.selected = Math.min(selected, items.length - 1);
    this.indexOf = new Map(items.map((item, i) => [item.path, i]));
    if (this.pivot && !this.indexOf.has(this.pivot)) this.pivot = null;
    const kept = this.marked.filter((p) => this.indexOf.has(p));
    const dropped = kept.length !== this.marked.length;
    this.marked = kept;
    this.indexMarks();
    if (dropped) this.opts.onMarks([...kept]);
    if (keepScroll) this.glide();
    else this.scroller.scrollTop = 0;
    this.relayout();
    for (const tile of this.spareTiles.values()) tile.remove();
    this.spareTiles.clear();
    if (this.selected >= 0) this.reveal(this.selected, keepScroll ? "nearest" : "center");
  }

  rename(from: string, to: string) {
    for (const tile of this.tiles.values()) {
      if (tile.dataset.path === from) tile.dataset.path = to;
    }
  }

  private glide() {
    this.canvas.classList.add("settling");
    clearTimeout(this.glideTimer);
    this.glideTimer = window.setTimeout(() => this.canvas.classList.remove("settling"), GLIDE_MS + 40);
  }

  setRowHeight(height: number) {
    if (height === this.rowHeight) return;
    this.rowHeight = height;
    this.relayoutInPlace();
  }

  private relayoutInPlace() {
    const anchor = this.anchorIndex();
    const offset = anchor >= 0 ? this.rowTopOf(anchor) - this.scroller.scrollTop : 0;
    this.relayout();
    if (anchor >= 0) {
      this.scroller.scrollTop = this.rowTopOf(anchor) - offset;
      this.render();
    }
  }

  private learnShape(item: MediaItem, width: number, height: number, approx = false) {
    if (item.width || item.height || !width || !height) return;
    item.width = width;
    item.height = height;
    item.approx = approx;
    clearTimeout(this.learnTimer);
    this.learnTimer = window.setTimeout(() => this.relayoutInPlace(), 120);
  }

  relayout() {
    this.width = this.scroller.clientWidth;
    this.layout = justify(this.items.map(aspectOf), this.sections, {
      width: this.width,
      rowHeight: this.rowHeight,
      gap: GAP,
      padding: PADDING,
      headerHeight: HEADER_HEIGHT,
    });
    this.rowOf = new Array(this.items.length);
    this.layout.rows.forEach((row, r) => row.cells.forEach((c) => (this.rowOf[c.index] = r)));
    this.canvas.style.height = `${this.layout.height}px`;
    for (const [index, tile] of this.tiles) this.place(tile, index);
    for (const header of this.headers.values()) this.spareHeaders.set(header.dataset.key!, header);
    this.headers.clear();
    this.render();
    for (const header of this.spareHeaders.values()) header.remove();
    this.spareHeaders.clear();
  }

  select(index: number, scroll = true) {
    if (index < 0 || index >= this.items.length) return;
    this.focus(index, scroll);
    this.pivot = this.items[index].path;
  }

  private focus(index: number, scroll: boolean) {
    this.tiles.get(this.selected)?.classList.remove("selected");
    this.tiles.get(this.selected)?.setAttribute("aria-selected", "false");
    this.selected = index;
    this.tiles.get(index)?.classList.add("selected");
    if (scroll) this.reveal(index);
    this.describeActive();
    this.opts.onSelect();
  }

  private describeActive() {
    const tile = this.tiles.get(this.selected);
    if (!tile) return this.scroller.removeAttribute("aria-activedescendant");
    this.scroller.setAttribute("aria-activedescendant", tile.id);
    if (!this.marked.length) tile.setAttribute("aria-selected", "true");
  }

  private identify(tile: HTMLElement, index: number) {
    tile.id = `tile-${index}`;
    tile.dataset.index = String(index);
    tile.setAttribute("aria-label", this.items[index].name);
    tile.setAttribute("aria-posinset", String(index + 1));
    tile.setAttribute("aria-setsize", String(this.items.length));
    tile.setAttribute("aria-selected", String(this.isSelected(index)));
  }

  private isSelected(index: number) {
    return this.marked.length ? this.markOrder.has(this.items[index].path) : index === this.selected;
  }

  toggleMark(index: number) {
    const item = this.items[index];
    const focused = this.items[this.selected];
    if (!this.marked.length && focused && focused !== item && focused.kind === item.kind) {
      this.marked.push(focused.path);
    }
    const at = this.marked.indexOf(item.path);
    if (at >= 0) this.marked.splice(at, 1);
    else this.marked.push(item.path);
    this.select(index, false);
    this.syncMarks();
  }

  extendTo(index: number, adding = false, scroll = true) {
    if (index < 0 || index >= this.items.length) return;
    const from = this.pivot === null ? -1 : (this.indexOf.get(this.pivot) ?? -1);
    const start = from >= 0 ? from : this.selected >= 0 ? this.selected : index;
    const range: string[] = [];
    for (let i = Math.min(start, index); i <= Math.max(start, index); i++) range.push(this.items[i].path);
    const inRange = new Set(range);
    this.marked = adding ? [...this.marked.filter((p) => !inRange.has(p)), ...range] : range;
    this.focus(index, scroll);
    this.pivot = this.items[start].path;
    this.syncMarks();
  }

  jump(index: number, extend = false) {
    if (extend) return this.extendTo(index);
    this.clearMarks();
    this.select(index);
  }

  selectAll() {
    if (!this.items.length) return;
    this.marked = this.items.map((i) => i.path);
    if (this.selected < 0) this.select(this.anchorIndex(), false);
    this.syncMarks();
  }

  private selectionAt(path: string) {
    const index = this.indexOf.get(path);
    if (index === undefined) return [];
    if (this.marked.includes(path)) return [...this.marked];
    this.clearMarks();
    this.select(index, false);
    return [path];
  }

  setPending(paths: string[], on: boolean) {
    for (const path of paths) {
      if (on) this.pending.add(path);
      else this.pending.delete(path);
    }
    for (const [index, tile] of this.tiles) tile.classList.toggle("pending", this.pending.has(this.items[index].path));
  }

  setMarks(paths: string[]) {
    this.marked = paths.filter((p) => this.indexOf.has(p));
    this.syncMarks();
  }

  clearMarks() {
    if (!this.marked.length) return;
    this.marked = [];
    this.syncMarks();
  }

  private indexMarks() {
    this.markOrder = new Map(this.marked.map((path, order) => [path, order]));
    this.numbered =
      this.marked.length > 0 && this.marked.every((p) => this.items[this.indexOf.get(p) ?? -1]?.kind === "video");
  }

  private syncMarks() {
    this.indexMarks();
    for (const [index, tile] of this.tiles) this.paintMark(tile, index);
    this.opts.onMarks([...this.marked]);
  }

  private paintMark(tile: HTMLElement, index: number) {
    const order = this.markOrder.get(this.items[index].path) ?? -1;
    tile.classList.toggle("marked", order >= 0);
    tile.setAttribute("aria-selected", String(this.isSelected(index)));
    let badge = tile.querySelector<HTMLElement>(".mark-badge");
    if (order < 0) return badge?.remove();
    if (!badge) {
      badge = document.createElement("span");
      tile.append(badge);
    }
    if (!this.numbered) {
      if (badge.classList.contains("check")) return;
      badge.className = "mark-badge check";
      badge.innerHTML = icons.check;
      badge.title = "";
      return;
    }
    badge.className = order === 0 ? "mark-badge key" : "mark-badge";
    badge.textContent = String(order + 1);
    badge.title = order === 0 ? "Key video: the result uses its format" : "";
  }

  move(direction: "left" | "right" | "up" | "down", extend = false) {
    if (!this.items.length) return;
    if (this.selected < 0) return this.select(this.anchorIndex());
    const target = this.neighbour(direction);
    if (extend) return this.extendTo(target);
    this.clearMarks();
    this.select(target);
  }

  private neighbour(direction: "left" | "right" | "up" | "down") {
    if (direction === "left") return Math.max(0, this.selected - 1);
    if (direction === "right") return Math.min(this.items.length - 1, this.selected + 1);
    const rows = this.layout.rows;
    const r = this.rowOf[this.selected] + (direction === "up" ? -1 : 1);
    if (r < 0 || r >= rows.length) return this.selected;
    const current = rows[this.rowOf[this.selected]].cells.find((c) => c.index === this.selected)!;
    const center = current.left + current.width / 2;
    return rows[r].cells.reduce((best, c) =>
      Math.abs(c.left + c.width / 2 - center) < Math.abs(best.left + best.width / 2 - center) ? c : best,
    ).index;
  }

  page(direction: 1 | -1) {
    this.scroller.scrollBy({ top: direction * this.scroller.clientHeight * 0.9 });
  }

  reveal(index: number, align: "nearest" | "center" = "nearest") {
    const row = this.layout.rows[this.rowOf[index]];
    if (!row) return;
    const view = this.viewHeight();
    const top = this.scroller.scrollTop;
    const inset = this.sections.length ? STICKY_HEIGHT + 12 : 12;
    if (align === "center") {
      this.scroller.scrollTop = row.top + row.height / 2 - (view + inset) / 2;
    } else if (row.top - inset < top) {
      this.scroller.scrollTop = row.top - inset;
    } else if (row.top + row.height + PADDING > top + view) {
      this.scroller.scrollTop = row.top + row.height + PADDING - view;
    }
    this.render();
  }

  private viewHeight() {
    return this.scroller.clientHeight - this.canvas.offsetTop;
  }

  private rowTopOf(index: number) {
    return this.layout.rows[this.rowOf[index]]?.top ?? 0;
  }

  refreshTile(index: number) {
    this.tiles.get(index)?.remove();
    this.tiles.delete(index);
    this.render();
  }

  private anchorIndex() {
    if (this.selected >= 0 && this.isVisible(this.selected)) return this.selected;
    const row = this.layout.rows[firstRowBelow(this.layout.rows, this.scroller.scrollTop + 1)];
    return row?.cells[0].index ?? -1;
  }

  private isVisible(index: number) {
    const row = this.layout.rows[this.rowOf[index]];
    if (!row) return false;
    const top = this.scroller.scrollTop;
    return row.top + row.height > top && row.top < top + this.viewHeight();
  }

  private schedule() {
    if (!this.frame) this.frame = requestAnimationFrame(() => this.render());
  }

  private render() {
    this.frame = 0;
    const { rows } = this.layout;
    const top = this.scroller.scrollTop - OVERSCAN;
    const bottom = this.scroller.scrollTop + this.scroller.clientHeight + OVERSCAN;

    const wanted = new Set<number>();
    for (let r = firstRowBelow(rows, top); r < rows.length && rows[r].top < bottom; r++) {
      for (const cell of rows[r].cells) wanted.add(cell.index);
    }

    for (const [index, tile] of this.tiles) {
      if (!wanted.has(index)) {
        tile.remove();
        this.tiles.delete(index);
      }
    }
    for (const index of wanted) {
      if (!this.tiles.has(index)) {
        const tile = this.adoptTile(index) ?? this.createTile(index);
        this.tiles.set(index, tile);
        if (!tile.isConnected) this.canvas.append(tile);
      }
    }

    this.layout.headers.forEach((header, h) => {
      const inView = header.top + HEADER_HEIGHT > top && header.top < bottom;
      const el = this.headers.get(h);
      if (inView && !el) {
        const created = this.adoptHeader(header.section) ?? this.createHeader(header.section);
        created.style.transform = `translateY(${header.top}px)`;
        this.headers.set(h, created);
        if (!created.isConnected) this.canvas.append(created);
      } else if (!inView && el) {
        el.remove();
        this.headers.delete(h);
      }
    });
    this.updateSticky();
    this.describeActive();
    this.load();
  }

  private load() {
    if (this.loading.size >= LOADS) return;
    const top = this.scroller.scrollTop;
    const bottom = top + this.viewHeight();
    const waiting: { index: number; img: HTMLImageElement; away: number }[] = [];
    for (const [index, tile] of this.tiles) {
      const img = tile.querySelector<HTMLImageElement>("img:not([src])");
      const row = this.layout.rows[this.rowOf[index]];
      if (img && row) waiting.push({ index, img, away: Math.max(0, top - row.top - row.height, row.top - bottom) });
    }
    waiting.sort((a, b) => a.away - b.away || a.index - b.index);
    for (const { index, img } of waiting.slice(0, LOADS - this.loading.size)) {
      this.loading.add(img);
      img.src = thumbUrl(this.items[index]);
    }
  }

  private updateSticky() {
    const { headers } = this.layout;
    const y = this.scroller.scrollTop;
    let current = -1;
    while (current + 1 < headers.length && headers[current + 1].top < y) current++;

    this.sticky.hidden = current < 0;
    if (current < 0) return;
    if (current !== this.stickySection) {
      this.stickySection = current;
      this.fillHeader(this.sticky, this.sections[headers[current].section]);
    }
    const next = headers[current + 1];
    const push = next ? Math.min(0, next.top - y - STICKY_HEIGHT) : 0;
    this.sticky.style.transform = `translateY(${push}px)`;
  }

  private createHeader(section: number) {
    const el = document.createElement("h2");
    el.className = "section-header";
    el.style.height = `${HEADER_HEIGHT}px`;
    el.dataset.key = this.sections[section].key;
    this.fillHeader(el, this.sections[section]);
    return el;
  }

  private adoptHeader(section: number) {
    const key = this.sections[section].key;
    const el = this.spareHeaders.get(key);
    if (!el) return null;
    this.spareHeaders.delete(key);
    this.fillHeader(el, this.sections[section]);
    return el;
  }

  private followLink(e: MouseEvent) {
    const link = (e.target as HTMLElement).closest<HTMLElement>(".section-link");
    if (link?.dataset.folder) this.opts.onFolder(link.dataset.folder);
    return Boolean(link);
  }

  private fillHeader(el: HTMLElement, section: Section) {
    const focusable = el !== this.sticky;
    const title = document.createElement("span");
    title.className = "section-path";
    section.path.forEach((segment, i) => {
      if (i > 0) {
        const sep = document.createElement("span");
        sep.className = "section-sep";
        sep.textContent = "/";
        title.append(sep);
      }
      const folder = section.folders[i];
      const part = document.createElement(folder ? "button" : "span");
      part.className = i === section.path.length - 1 ? "section-leaf" : "section-parent";
      part.textContent = segment;
      if (folder) {
        part.classList.add("section-link");
        part.dataset.folder = folder;
        part.dataset.tip = `Open ${segment}`;
        if (!focusable) part.tabIndex = -1;
      }
      title.append(part);
    });
    const detail = document.createElement("span");
    detail.className = "section-detail";
    detail.textContent = section.detail;
    el.replaceChildren(title, detail);
  }

  private place(tile: HTMLElement, index: number) {
    const row = this.layout.rows[this.rowOf[index]];
    const cell = row.cells.find((c) => c.index === index)!;
    tile.style.transform = `translate(${cell.left}px, ${row.top}px)`;
    tile.style.width = `${cell.width}px`;
    tile.style.height = `${row.height}px`;
  }

  private adoptTile(index: number) {
    const item = this.items[index];
    const tile = this.spareTiles.get(item.path);
    if (!tile || tile.dataset.modified !== String(item.modified)) return null;
    this.spareTiles.delete(item.path);
    this.identify(tile, index);
    tile.title = item.name;
    tile.dataset.pile = pileOf(parentDir(item.path)) ?? "";
    tile.classList.toggle("selected", index === this.selected);
    tile.classList.toggle("pending", this.pending.has(item.path));
    this.place(tile, index);
    if (this.marked.length || tile.classList.contains("marked")) this.paintMark(tile, index);
    this.watchShape(tile, item);
    return tile;
  }

  private watchShape(tile: HTMLElement, item: MediaItem) {
    const media = tile.querySelector<HTMLImageElement | HTMLVideoElement>("img, video");
    if (media instanceof HTMLImageElement) {
      media.onload = () => {
        tile.classList.add("loaded");
        this.learnShape(item, media.naturalWidth, media.naturalHeight, true);
      };
      if (media.complete) this.learnShape(item, media.naturalWidth, media.naturalHeight, true);
    } else if (media instanceof HTMLVideoElement) {
      media.onloadeddata = () => {
        tile.classList.add("loaded");
        this.learnShape(item, media.videoWidth, media.videoHeight);
      };
      if (media.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) this.learnShape(item, media.videoWidth, media.videoHeight);
    }
  }

  private createTile(index: number) {
    const item = this.items[index];
    const tile = document.createElement("div");
    const tags = nameTags(item);
    tile.className = ["tile", ...tags].join(" ");
    if (tags.includes("slowmo")) tile.insertAdjacentHTML("beforeend", TAG_RING);
    this.identify(tile, index);
    tile.dataset.path = item.path;
    tile.dataset.modified = String(item.modified);
    tile.dataset.pile = pileOf(parentDir(item.path)) ?? "";
    tile.setAttribute("role", "option");
    tile.title = item.name;
    if (index === this.selected) tile.classList.add("selected");
    if (this.pending.has(item.path)) tile.classList.add("pending");
    this.place(tile, index);
    if (this.marked.length) this.paintMark(tile, index);

    const img = document.createElement("img");
    img.decoding = "async";
    img.draggable = false;
    img.alt = "";
    img.onerror = () => this.fallback(tile, item);
    const settle = () => {
      if (this.loading.delete(img)) this.load();
    };
    img.addEventListener("load", settle);
    img.addEventListener("error", settle);
    tile.append(img);
    tile.insertAdjacentHTML("beforeend", `<span class="pile-dot" aria-hidden="true"></span>`);
    this.watchShape(tile, item);

    if (item.kind === "video") {
      const badge = document.createElement("span");
      badge.className = "badge";
      badge.innerHTML = icons.play;
      tile.append(badge);
    }
    return tile;
  }

  private fallback(tile: HTMLElement, item: MediaItem) {
    tile.querySelector("img")?.remove();
    if (item.kind === "video") {
      const video = document.createElement("video");
      video.muted = true;
      video.preload = "metadata";
      video.src = `${mediaUrl(item.path)}#t=0.5`;
      tile.prepend(video);
      this.watchShape(tile, item);
    } else {
      const label = document.createElement("span");
      label.className = "tile-ext";
      label.textContent = item.name.split(".").pop()?.toUpperCase() ?? "";
      tile.prepend(label);
      tile.classList.add("loaded");
    }
  }
}

