import { formatTime, LOSSLESS_SLOW_FPS, type EditMode, type MediaItem, type Section } from "./api";
import { icons } from "./icons";

const MERGE_KEY = "looky.merge";
const SKIP_STEPS = [60, 30, 15, 10, 5, 2, 1];
const SKIP_FRACTION = 12;
const DEFAULT_FPS = 30;
const FRAME_PHASE = 0.25;
const FRAME_SLACK = 0.01;
const SPEEDS = [0.5, 1, 1.5, 2];

interface Marks {
  sections: Section[];
  pendingIn: number | null;
}

interface Options {
  onRun: (item: MediaItem, sections: Section[], mode: EditMode, merge: boolean) => void;
  onHint: (text: string) => void;
}

export class Trimmer {
  private marks = new Map<string, Marks>();
  private item: MediaItem | null = null;
  private video: HTMLVideoElement | null = null;
  private frame = 0;
  private lastTime = "";
  private rate = 1;
  private muted = true;
  private backButton: HTMLButtonElement;
  private forwardButton: HTMLButtonElement;
  private playButton: HTMLButtonElement;
  private muteButton: HTMLButtonElement;
  private speed: HTMLSelectElement;
  private track: HTMLElement;
  private ranges: HTMLElement;
  private pending: HTMLElement;
  private playhead: HTMLElement;
  private time: HTMLElement;
  private badge: HTMLElement;
  private title: HTMLElement;
  private detail: HTMLElement;
  private clearButton: HTMLButtonElement;
  private removeButton: HTMLButtonElement;
  private mergeBox: HTMLInputElement;
  private clipButton: HTMLButtonElement;
  private slowButton: HTMLButtonElement;

  constructor(
    private root: HTMLElement,
    private opts: Options,
  ) {
    root.innerHTML = `
      <div class="edit-row">
        <button class="icon-button" data-edit="back" data-key="J">${icons.skipBack}</button>
        <button class="icon-button edit-play" data-edit="play" aria-label="Play" data-tip="Play" data-key="Space">${icons.play}</button>
        <button class="icon-button" data-edit="forward" data-key="L">${icons.skipForward}</button>
        <button class="icon-button edit-mute" data-edit="mute" data-key="M"></button>
        <span class="edit-time"></span>
        <div class="edit-track" role="slider" tabindex="0" aria-label="Timeline" aria-valuemin="0">
          <div class="edit-ranges"></div>
          <div class="edit-pending" hidden></div>
          <div class="edit-playhead"></div>
        </div>
        <label class="edit-speed">
          <span class="visually-hidden">Playback speed</span>
          <select>${SPEEDS.map((s) => `<option value="${s}"${s === 1 ? " selected" : ""}>${s}×</option>`).join("")}</select>
        </label>
      </div>
      <div class="edit-row">
        <span class="mark-badge key" aria-hidden="true"></span>
        <div class="selection-text" aria-live="polite">
          <p class="selection-title"></p>
          <p class="selection-detail"></p>
        </div>
        <button class="secondary" data-edit="clear" aria-keyshortcuts="Shift+U">Clear<kbd>⇧U</kbd></button>
        <label class="edit-merge" aria-keyshortcuts="V"><input type="checkbox"><span>Merge</span><kbd>V</kbd></label>
        <button class="secondary" data-edit="clips" aria-keyshortcuts="C">${icons.clip}<span>Clip</span><kbd>C</kbd></button>
        <button class="secondary" data-edit="slowmo" aria-keyshortcuts="Z">${icons.slowmo}<span>Slowmo 50%</span><kbd>Z</kbd></button>
        <button class="secondary" data-edit="remove" data-tip="Leave the selected sections out and join the rest into one new video" aria-keyshortcuts="X">${icons.remove}<span>Remove</span><kbd>X</kbd></button>
      </div>`;
    this.track = root.querySelector(".edit-track")!;
    this.ranges = root.querySelector(".edit-ranges")!;
    this.pending = root.querySelector(".edit-pending")!;
    this.playhead = root.querySelector(".edit-playhead")!;
    this.time = root.querySelector(".edit-time")!;
    this.badge = root.querySelector(".mark-badge")!;
    this.title = root.querySelector(".selection-title")!;
    this.detail = root.querySelector(".selection-detail")!;
    this.clearButton = root.querySelector('[data-edit="clear"]')!;
    this.removeButton = root.querySelector('[data-edit="remove"]')!;
    this.mergeBox = root.querySelector(".edit-merge input")!;
    this.mergeBox.checked = localStorage.getItem(MERGE_KEY) === "1";
    this.mergeBox.addEventListener("change", () => {
      localStorage.setItem(MERGE_KEY, this.mergeBox.checked ? "1" : "0");
      this.render();
      this.returnFocus();
    });
    this.clipButton = root.querySelector('[data-edit="clips"]')!;
    this.slowButton = root.querySelector('[data-edit="slowmo"]')!;
    this.backButton = root.querySelector('[data-edit="back"]')!;
    this.forwardButton = root.querySelector('[data-edit="forward"]')!;
    this.syncSkip();
    this.playButton = root.querySelector(".edit-play")!;
    this.muteButton = root.querySelector(".edit-mute")!;
    this.syncMute();
    this.speed = root.querySelector(".edit-speed select")!;

    root.addEventListener("click", (e) => {
      const button = (e.target as HTMLElement).closest<HTMLElement>("[data-edit]");
      const action = button?.dataset.edit;
      if (!action) return;
      if (action === "clear") this.clear();
      else if (action === "play") this.toggle();
      else if (action === "back") this.jump(-1);
      else if (action === "forward") this.jump(1);
      else if (action === "mute") this.toggleMute();
      else this.run(action as EditMode);
      this.returnFocus();
    });
    this.speed.addEventListener("change", () => {
      this.setRate(Number(this.speed.value));
      this.returnFocus();
    });
    this.track.addEventListener("pointerdown", (e) => this.onPointerDown(e));
    this.track.addEventListener("keydown", (e) => {
      const step = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1 }[e.key];
      if (!step || e.metaKey || e.ctrlKey || e.altKey) return;
      e.preventDefault();
      e.stopPropagation();
      this.skip(step);
    });
  }

  attach(item: MediaItem, video: HTMLVideoElement) {
    this.stopLoop();
    this.item = item;
    this.video = video;
    this.root.hidden = false;
    video.muted = this.muted;
    this.setRate(1);
    const on = (event: string, handler: () => void) =>
      video.addEventListener(event, () => {
        if (video === this.video) handler();
      });
    on("durationchange", () => this.render());
    on("play", () => {
      this.syncPlay();
      this.startLoop();
    });
    on("pause", () => {
      this.syncPlay();
      this.stopLoop();
      this.paint();
    });
    on("ended", () => this.paint());
    on("seeked", () => this.paint());
    on("timeupdate", () => this.paint());
    on("volumechange", () => {
      this.muted = video.muted;
      this.syncMute();
    });
    this.syncPlay();
    this.render();
  }

  detach() {
    this.stopLoop();
    this.item = null;
    this.video = null;
    this.root.hidden = true;
  }

  toggleMute() {
    this.muted = !this.muted;
    if (this.video) this.video.muted = this.muted;
    this.syncMute();
  }

  toggle() {
    const video = this.video;
    if (!video) return;
    if (video.paused || video.ended) video.play().catch(() => {});
    else video.pause();
  }

  stepSpeed(step: 1 | -1) {
    const video = this.video;
    if (!video) return;
    const index = Math.min(SPEEDS.length - 1, Math.max(0, SPEEDS.indexOf(this.rate) + step));
    this.setRate(SPEEDS[index]);
    if (video.paused || video.ended) video.play().catch(() => {});
  }

  skip(seconds: number) {
    const video = this.video;
    if (!video) return;
    const end = this.duration || video.currentTime;
    video.currentTime = Math.min(end, Math.max(0, video.currentTime + seconds));
  }

  jump(direction: 1 | -1) {
    this.skip(direction * skipSeconds(this.duration));
  }

  stepFrame(step: 1 | -1) {
    const video = this.video;
    if (!video || !this.item) return;
    video.pause();
    const fps = this.item.fps || DEFAULT_FPS;
    const frame = Math.max(0, frameAt(video.currentTime, fps) + step);
    video.currentTime = Math.min(this.duration || video.currentTime, (frame + FRAME_PHASE) / fps);
  }

  markIn() {
    if (!this.video || !this.item) return;
    this.current.pendingIn = this.shownAt;
    this.render();
  }

  markOut() {
    if (!this.video || !this.item) return;
    const marks = this.current;
    const end = this.shownAt;
    if (marks.pendingIn === null) {
      const last = marks.sections.filter((s) => s.start < end).pop();
      if (!last) return this.opts.onHint("No in point");
      last.end = end;
    } else {
      if (end <= marks.pendingIn) return this.opts.onHint("Out must follow in");
      marks.sections = normalize([...marks.sections, { start: marks.pendingIn, end }]);
      marks.pendingIn = null;
    }
    this.render();
  }

  dropMark() {
    if (!this.video || !this.item) return;
    const marks = this.current;
    const at = this.shownAt;
    if (marks.pendingIn !== null) marks.pendingIn = null;
    else {
      const index = marks.sections.filter((s) => s.start <= at).length - 1;
      if (index < 0) return this.opts.onHint("No section here");
      marks.sections.splice(index, 1);
    }
    this.render();
  }

  private setRate(rate: number) {
    this.rate = rate;
    this.speed.value = String(rate);
    if (this.video) this.video.playbackRate = this.video.defaultPlaybackRate = rate;
  }

  private syncMute() {
    const label = this.muted ? "Unmute" : "Mute";
    this.muteButton.innerHTML = this.muted ? icons.volumeOff : icons.volume;
    this.muteButton.setAttribute("aria-label", label);
    this.muteButton.dataset.tip = label;
  }

  private returnFocus() {
    (document.activeElement as HTMLElement | null)?.blur?.();
    this.root.closest<HTMLElement>(".viewer")?.focus({ preventScroll: true });
  }

  private syncPlay() {
    const playing = Boolean(this.video && !this.video.paused && !this.video.ended);
    const label = playing ? "Pause" : "Play";
    this.playButton.innerHTML = playing ? icons.pause : icons.play;
    this.playButton.setAttribute("aria-label", label);
    this.playButton.dataset.tip = label;
  }

  private get current(): Marks {
    const path = this.item!.path;
    let marks = this.marks.get(path);
    if (!marks) {
      marks = { sections: [], pendingIn: null };
      this.marks.set(path, marks);
    }
    return marks;
  }

  private syncSkip() {
    const seconds = skipSeconds(this.duration);
    for (const [button, label] of [
      [this.backButton, "Back"],
      [this.forwardButton, "Forward"],
    ] as const) {
      button.setAttribute("aria-label", `${label} ${seconds} second${seconds === 1 ? "" : "s"}`);
      button.dataset.tip = `${label} ${seconds} s`;
    }
  }

  private get shownAt() {
    const time = this.video!.currentTime;
    const fps = this.item!.fps;
    return fps && time < this.duration ? frameAt(time, fps) / fps : time;
  }

  private get duration() {
    const d = this.video?.duration ?? 0;
    return Number.isFinite(d) && d > 0 ? d : 0;
  }

  clear() {
    if (!this.item) return;
    this.marks.delete(this.item.path);
    this.render();
  }

  toggleMerge() {
    if (this.mergeBox.disabled) return;
    this.mergeBox.click();
  }

  run(mode: EditMode) {
    if (!this.item) return;
    const { sections } = this.current;
    if (!sections.length && mode === "remove") return this.opts.onHint("No sections");
    this.opts.onRun(this.item, sections.map((s) => ({ ...s })), mode, mode !== "remove" && sections.length > 1 && this.mergeBox.checked);
  }

  private render() {
    if (!this.item) return;
    const { sections, pendingIn } = this.current;
    const duration = this.duration;
    const percent = (t: number) => (duration ? (t / duration) * 100 : 0);

    this.ranges.replaceChildren(
      ...sections.map((s, i) => {
        const el = document.createElement("div");
        el.className = "edit-range";
        el.dataset.index = String(i);
        el.style.left = `${percent(s.start)}%`;
        el.style.width = `${percent(s.end - s.start)}%`;
        el.dataset.tip = `${formatTime(s.start)} – ${formatTime(s.end)} · ⌥-click to remove`;
        return el;
      }),
    );
    this.pending.hidden = pendingIn === null || !duration;
    if (pendingIn !== null) this.pending.style.left = `${percent(pendingIn)}%`;

    const total = sections.reduce((sum, s) => sum + s.end - s.start, 0);
    const summary = sections.length ? [`${sections.length} section${sections.length === 1 ? "" : "s"}`, formatTime(total)] : [];
    if (pendingIn !== null) summary.push(`In ${formatTime(pendingIn)}`);
    const [title = "", ...detail] = summary;
    this.badge.hidden = !sections.length;
    this.badge.textContent = String(sections.length);
    this.title.textContent = title;
    this.detail.textContent = detail.join(" · ");
    this.clearButton.disabled = !summary.length;
    this.removeButton.disabled = !sections.length;
    this.mergeBox.disabled = sections.length < 2;
    const joined = sections.length > 1 && this.mergeBox.checked;
    const scope = !sections.length ? "the whole video" : sections.length === 1 ? "the section" : joined ? "the sections as one video" : "each section on its own";
    this.clipButton.dataset.tip = sections.length ? `Clip ${scope}` : "Move the whole video to the output as a clip";
    this.slowButton.dataset.tip = slowmoTip(this.item, scope, !sections.length);
    this.syncSkip();
    this.lastTime = "";
    this.paint();
  }

  private paint() {
    const video = this.video;
    if (!video) return;
    const duration = this.duration;
    this.playhead.style.left = `${duration ? (video.currentTime / duration) * 100 : 0}%`;
    const time = `${formatTime(video.currentTime)} / ${formatTime(duration)}`;
    if (time !== this.lastTime) {
      this.time.textContent = time;
      this.track.setAttribute("aria-valuemax", String(duration));
      this.track.setAttribute("aria-valuenow", String(video.currentTime));
      this.track.setAttribute("aria-valuetext", time);
      this.lastTime = time;
    }
  }

  private startLoop() {
    if (this.frame) return;
    const step = () => {
      this.paint();
      this.frame = requestAnimationFrame(step);
    };
    this.frame = requestAnimationFrame(step);
  }

  private stopLoop() {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
  }

  private onPointerDown(e: PointerEvent) {
    const video = this.video;
    if (!video || e.button !== 0) return;
    const range = (e.target as HTMLElement).closest<HTMLElement>(".edit-range");
    if (range && e.altKey) {
      this.current.sections.splice(Number(range.dataset.index), 1);
      this.render();
      return;
    }
    e.preventDefault();
    const seek = (ev: PointerEvent) => {
      const rect = this.track.getBoundingClientRect();
      const fraction = Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width));
      if (this.duration) video.currentTime = fraction * this.duration;
      this.paint();
    };
    seek(e);
    this.track.setPointerCapture(e.pointerId);
    const up = () => {
      this.track.removeEventListener("pointermove", seek);
      this.track.removeEventListener("pointerup", up);
      this.track.removeEventListener("pointercancel", up);
    };
    this.track.addEventListener("pointermove", seek);
    this.track.addEventListener("pointerup", up);
    this.track.addEventListener("pointercancel", up);
  }
}

export function skipSeconds(duration: number) {
  return SKIP_STEPS.find((step) => step <= duration / SKIP_FRACTION) ?? 1;
}

function frameAt(time: number, fps: number) {
  return Math.floor(time * fps + FRAME_SLACK);
}

function slowmoTip(item: MediaItem, what: string, whole: boolean) {
  const scope = `Slow ${what} to half speed`;
  const fps = Math.round(item.fps);
  if (!fps) return `${scope}, without sound`;
  if (item.fps >= LOSSLESS_SLOW_FPS) {
    return `${scope} at ${Math.round(item.fps / 2)} fps, keeping every frame${whole ? " as a lossless copy" : ""}, without sound`;
  }
  return `${scope} at ${fps} fps, without sound. Each frame shows twice, so motion looks choppy`;
}

function normalize(sections: Section[]) {
  const sorted = [...sections].sort((a, b) => a.start - b.start);
  const merged: Section[] = [];
  for (const s of sorted) {
    const last = merged[merged.length - 1];
    if (last && s.start < last.end) last.end = Math.max(last.end, s.end);
    else merged.push({ ...s });
  }
  return merged;
}
