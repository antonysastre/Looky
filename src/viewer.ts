import { getCurrentWindow } from "@tauri-apps/api/window";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  fpsLabel,
  imageUrl,
  nameTags,
  TAG_RING,
  keyOf,
  mediaUrl,
  formatBytes,
  formatDate,
  parentDir,
  readExif,
  thumbUrl,
  type EditMode,
  type MediaItem,
  type Section,
} from "./api";
import { icons } from "./icons";
import { Trimmer } from "./trim";

const BACKGROUNDS = ["black", "graphite", "grey"] as const;
const SLIDE_MS = 4000;
const IDLE_MS = 2200;
const MAX_SCALE = 16;

interface Options {
  onIndexChange: (index: number) => void;
  onClose: (index: number) => void;
  onTrash: (item: MediaItem) => Promise<unknown>;
  onMenu: (e: MouseEvent, item: MediaItem) => void;
  folderLabel: (item: MediaItem) => string;
  gridLabel: () => string;
  onFolder: (item: MediaItem) => void;
  onSortFolders: () => void;
  onEdit: (item: MediaItem, sections: Section[], mode: EditMode) => void;
  onHint: (text: string) => void;
}

interface View {
  scale: number;
  x: number;
  y: number;
  fitW: number;
  fitH: number;
  naturalW: number;
  naturalH: number;
}

export class Viewer {
  private items: MediaItem[] = [];
  private index = 0;
  private root: HTMLElement;
  private bar: HTMLElement;
  private backLabel: HTMLElement;
  private infoButton: HTMLButtonElement;
  private stage: HTMLElement;
  private frame: HTMLElement;
  private title: HTMLElement;
  private counter: HTMLElement;
  private folder: HTMLElement;
  private zoomLabel: HTMLElement;
  private strip: HTMLElement;
  private info: HTMLElement;
  private slideButton: HTMLButtonElement;
  private trimmer: Trimmer;
  private view: View = { scale: 1, x: 0, y: 0, fitW: 0, fitH: 0, naturalW: 0, naturalH: 0 };
  private preloaded = new Map<string, HTMLImageElement>();
  private background = 0;
  private slideTimer = 0;
  private infoToken = 0;
  private idleTimer = 0;
  private wheelLock = 0;
  private wheelAccum = 0;
  private token = 0;
  private enteredFullscreen = false;
  private previousFocus: Element | null = null;
  isOpen = false;

  constructor(
    host: HTMLElement,
    toolbar: HTMLElement,
    private opts: Options,
  ) {
    this.background = Number(localStorage.getItem("looky.background") ?? 0) % BACKGROUNDS.length;
    host.insertAdjacentHTML(
      "beforeend",
      `<div class="viewer" hidden tabindex="-1" role="dialog" aria-modal="true" aria-label="Viewer">
        <div class="stage"><div class="frame"></div></div>
        <div class="viewer-loading" aria-hidden="true"></div>
        <button class="nav nav-prev" data-action="prev" aria-label="Previous">${icons.prev}</button>
        <button class="nav nav-next" data-action="next" aria-label="Next">${icons.next}</button>
        <nav class="filmstrip" aria-label="Filmstrip"></nav>
        <aside class="info" hidden></aside>
        <div class="editbar" role="region" aria-label="Edit video" hidden></div>
      </div>`,
    );
    toolbar.insertAdjacentHTML(
      "beforeend",
      `<div class="viewer-bar" hidden data-tauri-drag-region>
          <button class="viewer-back" data-action="close" aria-label="Back to grid" data-tip="Back to grid" data-key="Esc">${icons.prev}<span class="viewer-back-label"></span></button>
          <div class="viewer-title" data-tauri-drag-region>
            <span class="viewer-name"></span>
            <button class="viewer-folder" data-action="folder"></button>
            <span class="viewer-count"></span>
          </div>
          <span class="viewer-zoom" aria-live="polite"></span>
          <button class="icon-button" data-action="background" aria-label="Change backdrop" data-tip="Change backdrop" data-key="B">${icons.background}</button>
          <button class="icon-button" data-action="slideshow" aria-label="Play slideshow" aria-pressed="false" data-tip="Play slideshow" data-key="S">${icons.slideshow}</button>
          <button class="icon-button" data-action="sortFolders" aria-label="Sort folders" data-tip="Sort folders">${icons.sortFolders}</button>
          <button class="icon-button" data-action="reveal" aria-label="Show in Finder" data-tip="Show in Finder">${icons.reveal}</button>
          <button class="icon-button" data-action="trash" aria-label="Move to Trash" data-tip="Move to Trash" data-key="⌘⌫">${icons.trash}</button>
          <button class="icon-button" data-action="info" aria-label="Show info" aria-pressed="false" data-tip="Info" data-key="I">${icons.info}</button>
      </div>`,
    );
    this.root = host.querySelector(".viewer")!;
    this.bar = toolbar.querySelector(".viewer-bar")!;
    this.backLabel = this.bar.querySelector(".viewer-back-label")!;
    this.infoButton = this.bar.querySelector('[data-action="info"]')!;
    this.stage = this.root.querySelector(".stage")!;
    this.frame = this.root.querySelector(".frame")!;
    this.title = this.bar.querySelector(".viewer-name")!;
    this.counter = this.bar.querySelector(".viewer-count")!;
    this.folder = this.bar.querySelector(".viewer-folder")!;
    this.zoomLabel = this.bar.querySelector(".viewer-zoom")!;
    this.strip = this.root.querySelector(".filmstrip")!;
    this.info = this.root.querySelector(".info")!;
    this.slideButton = this.bar.querySelector('[data-action="slideshow"]')!;
    this.trimmer = new Trimmer(this.root.querySelector(".editbar")!, {
      onRun: (item, sections, mode) => this.opts.onEdit(item, sections, mode),
      onHint: (text) => this.opts.onHint(text),
      onModeChange: () => this.syncInfoKey(),
    });
    this.bind();
  }

  open(items: MediaItem[], index: number) {
    this.items = items;
    this.previousFocus = document.activeElement;
    this.isOpen = true;
    this.root.hidden = false;
    this.bar.hidden = false;
    this.backLabel.textContent = this.opts.gridLabel();
    this.root.dataset.background = BACKGROUNDS[this.background];
    document.body.classList.add("viewing");
    this.show(index);
    this.wake();
    this.root.focus({ preventScroll: true });
  }

  update(items: MediaItem[], index: number) {
    this.items = items;
    if (!items.length) return this.close();
    this.show(Math.min(index, items.length - 1));
  }

  close() {
    if (!this.isOpen) return;
    this.stopSlideshow();
    this.isOpen = false;
    this.root.hidden = true;
    this.root.classList.remove("loading");
    this.bar.hidden = true;
    this.trimmer.detach();
    this.trimmer.setEditing(false);
    this.frame.replaceChildren();
    document.body.classList.remove("viewing");
    if (this.enteredFullscreen) {
      this.enteredFullscreen = false;
      getCurrentWindow().setFullscreen(false);
    }
    (this.previousFocus as HTMLElement | null)?.focus?.({ preventScroll: true });
    this.opts.onClose(this.index);
  }

  handleKey(e: KeyboardEvent) {
    const video = this.frame.querySelector("video");
    const mod = e.metaKey || e.ctrlKey;
    if (mod && !["=", "+", "-", "0", "1", "Backspace", "Delete"].includes(e.key)) return;
    if (video && this.trimmer.editing && this.handleEditKey(keyOf(e))) {
      e.preventDefault();
      return;
    }
    switch (keyOf(e)) {
      case "Escape":
        if (!this.info.hidden) this.toggleInfo();
        else this.close();
        break;
      case "ArrowLeft":
      case "ArrowUp":
      case "PageUp":
        this.go(-1);
        break;
      case "ArrowRight":
      case "ArrowDown":
      case "PageDown":
        this.go(1);
        break;
      case "Home":
        this.show(0);
        break;
      case "End":
        this.show(this.items.length - 1);
        break;
      case " ":
        if (video) this.trimmer.toggle();
        else this.go(e.shiftKey ? -1 : 1);
        break;
      case "k":
        if (!video) return;
        this.trimmer.toggle();
        break;
      case "j":
        if (!video) return;
        this.trimmer.skip(-5);
        break;
      case "l":
        if (!video) return;
        this.trimmer.skip(5);
        break;
      case "m":
        if (!video) return;
        this.trimmer.toggleMute();
        break;
      case "e":
        if (!video) return;
        this.trimmer.setEditing(!this.trimmer.editing);
        break;
      case "Enter":
        this.close();
        break;
      case "i":
        this.toggleInfo();
        break;
      case "b":
        this.cycleBackground();
        break;
      case "s":
        this.toggleSlideshow();
        break;
      case "f":
        this.toggleFullscreen();
        break;
      case "=":
      case "+":
        this.zoomBy(1.25);
        break;
      case "-":
        this.zoomBy(0.8);
        break;
      case "0":
        this.fit();
        break;
      case "1":
        this.actualSize();
        break;
      case "Backspace":
      case "Delete":
        if (mod || e.key === "Delete") this.trash();
        else return;
        break;
      default:
        return;
    }
    e.preventDefault();
  }

  private handleEditKey(key: string) {
    switch (key) {
      case "ArrowLeft":
        this.trimmer.stepSpeed(-1);
        return true;
      case "ArrowRight":
        this.trimmer.stepSpeed(1);
        return true;
      case "i":
        this.trimmer.markIn();
        return true;
      case "o":
        this.trimmer.markOut();
        return true;
      case "s":
        this.trimmer.saveClips();
        return true;
    }
    return false;
  }

  private syncInfoKey() {
    const editingVideo = this.items[this.index]?.kind === "video" && this.trimmer.editing;
    this.infoButton.dataset.key = editingVideo ? "" : "I";
  }

  private bind() {
    const onAction = (e: MouseEvent) => {
      const action = (e.target as HTMLElement).closest<HTMLElement>("[data-action]")?.dataset.action;
      if (!action) return;
      const actions: Record<string, () => unknown> = {
        close: () => this.close(),
        prev: () => this.go(-1),
        next: () => this.go(1),
        info: () => this.toggleInfo(),
        background: () => this.cycleBackground(),
        slideshow: () => this.toggleSlideshow(),
        reveal: () => revealItemInDir(this.items[this.index].path),
        trash: () => this.trash(),
        folder: () => this.opts.onFolder(this.items[this.index]),
        sortFolders: () => this.opts.onSortFolders(),
      };
      actions[action]?.();
    };
    this.stage.addEventListener("contextmenu", (e) => {
      const item = this.items[this.index];
      if (item) this.opts.onMenu(e, item);
    });
    this.root.addEventListener("click", onAction);
    this.bar.addEventListener("click", onAction);

    this.strip.addEventListener("click", (e) => {
      const thumb = (e.target as HTMLElement).closest<HTMLElement>("[data-index]");
      if (thumb) this.show(Number(thumb.dataset.index));
    });

    this.root.addEventListener("mousemove", () => this.wake());

    this.stage.addEventListener("wheel", (e) => this.onWheel(e), { passive: false });
    this.stage.addEventListener("dblclick", (e) => {
      if (this.frame.querySelector("video")) return;
      if (this.view.scale > 1.01) this.fit();
      else this.zoomTo(this.actualScale() > 1.01 ? this.actualScale() : 2.5, e.clientX, e.clientY);
    });
    this.stage.addEventListener("pointerdown", (e) => this.onPointerDown(e));

    let resizeFrame = 0;
    new ResizeObserver(() => {
      cancelAnimationFrame(resizeFrame);
      resizeFrame = requestAnimationFrame(() => {
        if (this.isOpen && this.view.naturalW) this.measure(this.view.naturalW, this.view.naturalH, true);
      });
    }).observe(this.stage);
  }

  private go(delta: number) {
    const next = this.index + delta;
    if (next < 0 || next >= this.items.length) {
      this.frame.animate(
        [{ translate: "0" }, { translate: `${-delta * 14}px` }, { translate: "0" }],
        { duration: 220, easing: "ease-out" },
      );
      return;
    }
    this.show(next);
  }

  private show(index: number) {
    this.index = index;
    const item = this.items[index];
    const token = ++this.token;
    this.title.textContent = item.name;
    this.counter.textContent = `${index + 1} of ${this.items.length}`;
    const folder = this.opts.folderLabel(item);
    this.folder.textContent = folder ? `in ${folder}` : "";
    this.folder.dataset.tip = folder ? `Open ${folder}` : "";
    this.folder.hidden = !folder;
    this.root.classList.toggle("at-start", index === 0);
    this.root.classList.toggle("at-end", index === this.items.length - 1);
    this.root.classList.toggle("showing-video", item.kind === "video");
    this.syncInfoKey();
    this.trimmer.detach();
    this.opts.onIndexChange(index);

    this.frame.replaceChildren();
    this.frame.classList.remove("sharp", "is-video");
    this.root.classList.add("loading");
    this.view.scale = 1;
    this.view.x = this.view.y = 0;

    if (item.kind === "video") this.showVideo(item, token);
    else this.showImage(item, token);

    this.renderStrip();
    if (!this.info.hidden) this.renderInfo();
    this.preloadAround(index);
    if (this.slideTimer) this.restartSlideshow();
  }

  private showImage(item: MediaItem, token: number) {
    const low = document.createElement("img");
    low.className = "low";
    low.src = thumbUrl(item);
    low.alt = "";
    low.draggable = false;

    if (item.width && item.height) this.measure(item.width, item.height);
    this.frame.append(low);

    const full = this.preloaded.get(item.path) ?? this.load(item);
    full.className = "full";
    full.alt = item.name;
    full.draggable = false;

    const reveal = () => {
      if (token !== this.token) return;
      const w = full.naturalWidth || item.width;
      const h = full.naturalHeight || item.height;
      if (full.naturalWidth && full.naturalHeight) {
        item.width = full.naturalWidth;
        item.height = full.naturalHeight;
        item.approx = false;
      }
      if (w && h && (w !== this.view.naturalW || h !== this.view.naturalH)) this.measure(w, h, true);
      this.frame.append(full);
      this.frame.classList.add("sharp");
      this.root.classList.remove("loading");
      this.updateZoomLabel();
    };
    full.complete && full.naturalWidth ? reveal() : full.decode().then(reveal, reveal);
  }

  private showVideo(item: MediaItem, token: number) {
    const video = document.createElement("video");
    const loading = (on: boolean) => () => {
      if (token === this.token) this.root.classList.toggle("loading", on);
    };
    for (const event of ["waiting", "seeking"]) video.addEventListener(event, loading(true));
    for (const event of ["loadeddata", "canplay", "playing", "seeked", "error"]) video.addEventListener(event, loading(false));
    video.src = mediaUrl(item.path);
    video.autoplay = true;
    video.playsInline = true;
    video.poster = thumbUrl(item);
    video.addEventListener("ended", () => {
      if (this.slideTimer) this.advance();
    });
    video.addEventListener("click", () => this.trimmer.toggle());
    const box = document.createElement("div");
    box.className = "video-box";
    const fitBox = (w: number, h: number) => {
      if (w && h) box.style.setProperty("--ratio", `${w} / ${h}`);
    };
    fitBox(item.width, item.height);
    video.addEventListener("loadedmetadata", () => fitBox(video.videoWidth, video.videoHeight));
    box.append(video);
    const fps = fpsLabel(item);
    if (fps) {
      const pill = document.createElement("span");
      pill.className = "fps-pill";
      pill.textContent = fps;
      box.append(pill);
    }
    this.frame.append(box);
    this.trimmer.attach(item, video);
    this.frame.classList.add("sharp", "is-video");
    this.frame.style.width = this.frame.style.height = "";
    this.frame.style.transform = "";
    this.view.naturalW = 0;
    this.zoomLabel.textContent = "";
  }

  private load(item: MediaItem) {
    const img = new Image();
    img.decoding = "async";
    img.src = imageUrl(item);
    return img;
  }

  private preloadAround(index: number) {
    const keep = new Set<string>();
    for (const offset of [1, -1, 2]) {
      const item = this.items[index + offset];
      if (!item || item.kind !== "image") continue;
      keep.add(item.path);
      if (!this.preloaded.has(item.path)) {
        const img = this.load(item);
        img.decode().catch(() => {});
        this.preloaded.set(item.path, img);
      }
    }
    for (const path of this.preloaded.keys()) {
      if (!keep.has(path)) this.preloaded.delete(path);
    }
  }

  private measure(naturalW: number, naturalH: number, keepZoom = false) {
    const stageW = this.stage.clientWidth;
    const stageH = this.stage.clientHeight;
    const fit = Math.min(stageW / naturalW, stageH / naturalH, 1);
    const ratio = keepZoom ? this.view.scale : 1;
    this.frame.classList.remove("is-video");
    this.view = {
      ...this.view,
      naturalW,
      naturalH,
      fitW: naturalW * fit,
      fitH: naturalH * fit,
      scale: ratio,
    };
    this.apply();
  }

  private actualScale() {
    return this.view.fitW ? this.view.naturalW / this.view.fitW : 1;
  }

  private apply() {
    const { fitW, fitH, scale } = this.view;
    const w = fitW * scale;
    const h = fitH * scale;
    const maxX = Math.max(0, (w - this.stage.clientWidth) / 2);
    const maxY = Math.max(0, (h - this.stage.clientHeight) / 2);
    this.view.x = Math.max(-maxX, Math.min(maxX, this.view.x));
    this.view.y = Math.max(-maxY, Math.min(maxY, this.view.y));
    this.frame.style.width = `${w}px`;
    this.frame.style.height = `${h}px`;
    this.frame.style.transform = `translate(${this.view.x}px, ${this.view.y}px)`;
    this.root.classList.toggle("zoomed", scale > 1.01);
    this.updateZoomLabel();
  }

  private updateZoomLabel() {
    if (!this.view.naturalW) return;
    const percent = Math.round(((this.view.fitW * this.view.scale) / this.view.naturalW) * 100);
    this.zoomLabel.textContent = `${percent}%`;
  }

  private zoomTo(scale: number, clientX?: number, clientY?: number) {
    if (!this.view.naturalW) return;
    const next = Math.max(1, Math.min(MAX_SCALE, scale));
    const rect = this.stage.getBoundingClientRect();
    const cx = (clientX ?? rect.left + rect.width / 2) - rect.left - rect.width / 2;
    const cy = (clientY ?? rect.top + rect.height / 2) - rect.top - rect.height / 2;
    const k = next / this.view.scale;
    this.view.x = cx - (cx - this.view.x) * k;
    this.view.y = cy - (cy - this.view.y) * k;
    this.view.scale = next;
    this.apply();
  }

  private zoomBy(factor: number) {
    this.zoomTo(this.view.scale * factor);
  }

  private fit() {
    this.view.x = this.view.y = 0;
    this.zoomTo(1);
  }

  private actualSize() {
    this.zoomTo(this.actualScale());
  }

  private onWheel(e: WheelEvent) {
    e.preventDefault();
    if (this.frame.querySelector("video")) return;
    if (e.ctrlKey || e.metaKey) {
      this.zoomTo(this.view.scale * Math.exp(-e.deltaY * 0.01), e.clientX, e.clientY);
      return;
    }
    if (this.view.scale > 1.01) {
      this.view.x -= e.deltaX;
      this.view.y -= e.deltaY;
      this.apply();
      return;
    }
    const now = performance.now();
    if (now < this.wheelLock) {
      this.wheelLock = now + 180;
      return;
    }
    this.wheelAccum += Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (Math.abs(this.wheelAccum) > 60) {
      this.go(Math.sign(this.wheelAccum));
      this.wheelAccum = 0;
      this.wheelLock = now + 180;
    }
  }

  private onPointerDown(e: PointerEvent) {
    if (e.button !== 0 || this.view.scale <= 1.01 || this.frame.querySelector("video")) return;
    const startX = e.clientX - this.view.x;
    const startY = e.clientY - this.view.y;
    this.stage.setPointerCapture(e.pointerId);
    this.root.classList.add("panning");
    const move = (ev: PointerEvent) => {
      this.view.x = ev.clientX - startX;
      this.view.y = ev.clientY - startY;
      this.apply();
    };
    const up = () => {
      this.root.classList.remove("panning");
      this.stage.removeEventListener("pointermove", move);
      this.stage.removeEventListener("pointerup", up);
      this.stage.removeEventListener("pointercancel", up);
    };
    this.stage.addEventListener("pointermove", move);
    this.stage.addEventListener("pointerup", up);
    this.stage.addEventListener("pointercancel", up);
  }

  private renderStrip() {
    const radius = 40;
    const from = Math.max(0, this.index - radius);
    const to = Math.min(this.items.length, this.index + radius + 1);
    const html: string[] = [];
    for (let i = from; i < to; i++) {
      const current = i === this.index;
      const tags = nameTags(this.items[i]);
      const newFolder = i > from && parentDir(this.items[i].path) !== parentDir(this.items[i - 1].path);
      html.push(
        `<button class="strip-thumb${current ? " current" : ""}${newFolder ? " new-folder" : ""}${tags.map((t) => ` ${t}`).join("")}" data-index="${i}" aria-label="${escapeHtml(this.items[i].name)}"${current ? ' aria-current="true"' : ""}><img src="${thumbUrl(this.items[i])}" alt="" draggable="false" decoding="async">${tags.includes("slowmo") ? TAG_RING : ""}</button>`,
      );
    }
    this.strip.innerHTML = html.join("");
    const current = this.strip.querySelector<HTMLElement>(".current");
    if (current) {
      this.strip.scrollLeft = current.offsetLeft - this.strip.clientWidth / 2 + current.offsetWidth / 2;
    }
  }

  private toggleInfo() {
    this.info.hidden = !this.info.hidden;
    this.root.classList.toggle("with-info", !this.info.hidden);
    this.infoButton.setAttribute("aria-pressed", String(!this.info.hidden));
    if (!this.info.hidden) this.renderInfo();
  }

  private async renderInfo() {
    const item = this.items[this.index];
    const token = ++this.infoToken;
    const rows: [string, string][] = [
      ["Dimensions", item.width && !item.approx ? `${item.width} × ${item.height}` : "—"],
      ["File size", formatBytes(item.size)],
      ["Modified", formatDate(item.modified)],
      ["Folder", parentDir(item.path)],
    ];
    const table = (pairs: [string, string][]) =>
      `<dl>${pairs.map(([k, v]) => `<dt>${k}</dt><dd>${escapeHtml(v)}</dd>`).join("")}</dl>`;
    this.info.innerHTML = `<h2>${escapeHtml(item.name)}</h2>${table(rows)}`;

    if (item.kind !== "image") return;
    const exif = await readExif(item.path);
    if (token !== this.infoToken || this.info.hidden || !exif.length) return;
    this.info.insertAdjacentHTML(
      "beforeend",
      `<h3>Camera</h3>${table(exif.map((f) => [f.label, f.value]))}`,
    );
  }

  private cycleBackground() {
    this.background = (this.background + 1) % BACKGROUNDS.length;
    this.root.dataset.background = BACKGROUNDS[this.background];
    localStorage.setItem("looky.background", String(this.background));
  }

  private toggleSlideshow() {
    if (this.slideTimer) this.stopSlideshow();
    else this.restartSlideshow();
  }

  private restartSlideshow() {
    clearInterval(this.slideTimer);
    this.slideTimer = window.setInterval(() => {
      const video = this.frame.querySelector("video");
      if (video && !video.paused && !video.ended) return;
      this.advance();
    }, SLIDE_MS);
    this.syncSlideButton();
  }

  private stopSlideshow() {
    clearInterval(this.slideTimer);
    this.slideTimer = 0;
    this.syncSlideButton();
  }

  private advance() {
    this.show(this.index >= this.items.length - 1 ? 0 : this.index + 1);
  }

  private syncSlideButton() {
    const playing = Boolean(this.slideTimer);
    this.root.classList.toggle("playing", playing);
    this.slideButton.setAttribute("aria-pressed", String(playing));
    this.slideButton.innerHTML = playing ? icons.pause : icons.slideshow;
    const label = playing ? "Pause slideshow" : "Play slideshow";
    this.slideButton.setAttribute("aria-label", label);
    this.slideButton.dataset.tip = label;
  }

  private async toggleFullscreen() {
    const win = getCurrentWindow();
    const next = !(await win.isFullscreen());
    await win.setFullscreen(next);
    this.enteredFullscreen = next;
  }

  private async trash() {
    const item = this.items[this.index];
    if (item) await this.opts.onTrash(item);
  }

  private wake() {
    this.root.classList.remove("idle");
    clearTimeout(this.idleTimer);
    this.idleTimer = window.setTimeout(() => {
      if (this.root.querySelector(".filmstrip:hover, .info:hover, .nav:hover")) return this.wake();
      this.root.classList.add("idle");
    }, IDLE_MS);
  }
}

function escapeHtml(value: string) {
  return value.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
}
