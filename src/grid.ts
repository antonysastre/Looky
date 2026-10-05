import { aspectOf, mediaUrl, thumbUrl, type MediaItem } from "./api";
import { firstRowBelow, justify, type Layout, type Span } from "./layout";
import { icons } from "./icons";

const GAP = 4;
const PADDING = 12;
const OVERSCAN = 800;
const HEADER_HEIGHT = 48;
const STICKY_HEIGHT = 36;

export interface Section extends Span {
  path: string[];
  folders: (string | null)[];
  detail: string;
}

interface Options {
  onOpen: (index: number) => void;
  onFolder: (folder: string) => void;
  onMarks: (paths: string[]) => void;
}

export class Grid {
  private items: MediaItem[] = [];
  private sections: Section[] = [];
  private layout: Layout = { rows: [], headers: [], height: 0 };
  private rowOf: number[] = [];
  private tiles = new Map<number, HTMLElement>();
  private headers = new Map<number, HTMLElement>();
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
    this.canvas.setAttribute("role", "grid");
    this.canvas.setAttribute("aria-label", "Media");
    scroller.append(this.canvas);

    this.sticky = document.createElement("div");
    this.sticky.className = "section-sticky";
    this.sticky.hidden = true;
    this.sticky.setAttribute("aria-hidden", "true");
    scroller.after(this.sticky);
    this.sticky.addEventListener("click", (e) => this.followLink(e));

    scroller.addEventListener("scroll", () => this.schedule(), { passive: true });
    new ResizeObserver(() => {
      if (this.scroller.clientWidth !== this.width) this.relayout();
    }).observe(scroller);

    this.canvas.addEventListener("click", (e) => {
      if (this.followLink(e)) return;
      const tile = (e.target as HTMLElement).closest<HTMLElement>(".tile");
      if (!tile) return;
      const index = Number(tile.dataset.index);
      if (e.metaKey || e.ctrlKey) return this.toggleMark(index);
      this.clearMarks();
      this.select(index, false);
    });
    this.canvas.addEventListener("dblclick", (e) => {
      const tile = (e.target as HTMLElement).closest<HTMLElement>(".tile");
      if (tile) this.opts.onOpen(Number(tile.dataset.index));
    });
  }

  setItems(items: MediaItem[], selected = -1, sections: Section[] = [], keepScroll = false) {
    this.items = items;
    this.sections = sections;
    for (const tile of this.tiles.values()) tile.remove();
    this.tiles.clear();
    this.stickySection = -1;
    this.selected = Math.min(selected, items.length - 1);
    const paths = new Set(items.map((i) => i.path));
    const kept = this.marked.filter((p) => paths.has(p));
    if (kept.length !== this.marked.length) {
      this.marked = kept;
      this.opts.onMarks([...kept]);
    }
    if (!keepScroll) this.scroller.scrollTop = 0;
    this.relayout();
    if (this.selected >= 0) this.reveal(this.selected, keepScroll ? "nearest" : "center");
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
    for (const header of this.headers.values()) header.remove();
    this.headers.clear();
    this.render();
  }

  select(index: number, scroll = true) {
    if (index < 0 || index >= this.items.length) return;
    this.tiles.get(this.selected)?.classList.remove("selected");
    this.selected = index;
    const tile = this.tiles.get(index);
    tile?.classList.add("selected");
    if (scroll) this.reveal(index);
  }

  toggleMark(index: number) {
    const item = this.items[index];
    const anchor = this.items[this.selected];
    if (!this.marked.length && anchor && anchor !== item && anchor.kind === item.kind) {
      this.marked.push(anchor.path);
    }
    const at = this.marked.indexOf(item.path);
    if (at >= 0) this.marked.splice(at, 1);
    else this.marked.push(item.path);
    this.select(index, false);
    this.paintMarks();
  }

  clearMarks() {
    if (!this.marked.length) return;
    this.marked = [];
    this.paintMarks();
  }

  private paintMarks() {
    for (const [index, tile] of this.tiles) this.paintMark(tile, index);
    this.opts.onMarks([...this.marked]);
  }

  private paintMark(tile: HTMLElement, index: number) {
    const order = this.marked.indexOf(this.items[index].path);
    tile.classList.toggle("marked", order >= 0);
    tile.setAttribute("aria-selected", String(order >= 0));
    let badge = tile.querySelector<HTMLElement>(".mark-badge");
    if (order < 0) return badge?.remove();
    if (!badge) {
      badge = document.createElement("span");
      badge.className = "mark-badge";
      tile.append(badge);
    }
    badge.textContent = String(order + 1);
    badge.classList.toggle("key", order === 0);
    badge.title = order === 0 ? "Key video: the result uses its format" : "";
  }

  move(direction: "left" | "right" | "up" | "down") {
    if (!this.items.length) return;
    if (this.selected < 0) return this.select(this.anchorIndex());
    if (direction === "left") return this.select(Math.max(0, this.selected - 1));
    if (direction === "right") return this.select(Math.min(this.items.length - 1, this.selected + 1));

    const rows = this.layout.rows;
    const r = this.rowOf[this.selected] + (direction === "up" ? -1 : 1);
    if (r < 0 || r >= rows.length) return;
    const current = rows[this.rowOf[this.selected]].cells.find((c) => c.index === this.selected)!;
    const center = current.left + current.width / 2;
    const target = rows[r].cells.reduce((best, c) =>
      Math.abs(c.left + c.width / 2 - center) < Math.abs(best.left + best.width / 2 - center) ? c : best,
    );
    this.select(target.index);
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
        const tile = this.createTile(index);
        this.tiles.set(index, tile);
        this.canvas.append(tile);
      }
    }

    this.layout.headers.forEach((header, h) => {
      const inView = header.top + HEADER_HEIGHT > top && header.top < bottom;
      const el = this.headers.get(h);
      if (inView && !el) {
        const created = this.createHeader(header.section);
        created.style.transform = `translateY(${header.top}px)`;
        this.headers.set(h, created);
        this.canvas.append(created);
      } else if (!inView && el) {
        el.remove();
        this.headers.delete(h);
      }
    });
    this.updateSticky();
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

  private createTile(index: number) {
    const item = this.items[index];
    const tile = document.createElement("div");
    tile.className = "tile";
    tile.dataset.index = String(index);
    tile.setAttribute("role", "gridcell");
    tile.setAttribute("aria-label", item.name);
    tile.title = item.name;
    if (index === this.selected) tile.classList.add("selected");
    this.place(tile, index);
    if (this.marked.length) this.paintMark(tile, index);

    const img = document.createElement("img");
    img.decoding = "async";
    img.draggable = false;
    img.alt = "";
    img.onload = () => {
      tile.classList.add("loaded");
      this.learnShape(item, img.naturalWidth, img.naturalHeight, true);
    };
    img.onerror = () => this.fallback(tile, item);
    img.src = thumbUrl(item);
    tile.append(img);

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
      video.onloadeddata = () => {
        tile.classList.add("loaded");
        this.learnShape(item, video.videoWidth, video.videoHeight);
      };
      tile.prepend(video);
    } else {
      const label = document.createElement("span");
      label.className = "tile-ext";
      label.textContent = item.name.split(".").pop()?.toUpperCase() ?? "";
      tile.prepend(label);
      tile.classList.add("loaded");
    }
  }
}
