import { formatTime, type EditMode, type MediaItem, type Section } from "./api";
import { icons } from "./icons";

const MIN_SECTION = 0.04;
const SKIP_SECONDS = 5;
const SPEEDS = [0.25, 0.5, 1, 1.5, 2];

interface Marks {
  sections: Section[];
  pendingIn: number | null;
}

interface Options {
  onRun: (item: MediaItem, sections: Section[], mode: EditMode) => void;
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
  private playButton: HTMLButtonElement;
  private muteButton: HTMLButtonElement;
  private speed: HTMLSelectElement;
  private track: HTMLElement;
  private ranges: HTMLElement;
  private pending: HTMLElement;
  private playhead: HTMLElement;
  private time: HTMLElement;
  private hint: HTMLElement;
  private actions: HTMLButtonElement[];

  constructor(
    private root: HTMLElement,
    private opts: Options,
  ) {
    root.innerHTML = `
      <div class="edit-row">
        <button class="icon-button" data-edit="back" aria-label="Back ${SKIP_SECONDS} seconds" data-tip="Back ${SKIP_SECONDS} s" data-key="J">${icons.skipBack}</button>
        <button class="icon-button edit-play" data-edit="play" aria-label="Play" data-tip="Play" data-key="Space">${icons.playFill}</button>
        <button class="icon-button" data-edit="forward" aria-label="Forward ${SKIP_SECONDS} seconds" data-tip="Forward ${SKIP_SECONDS} s" data-key="L">${icons.skipForward}</button>
        <button class="icon-button edit-mute" data-edit="mute" data-key="M"></button>
        <span class="edit-time"></span>
        <div class="edit-track" aria-label="Timeline">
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
        <p class="edit-hint" aria-live="polite"></p>
        <button class="icon-button" data-edit="clear" aria-label="Clear sections" data-tip="Clear sections">${icons.close}</button>
        <button class="secondary" data-edit="keep" data-tip="Join the selected sections into one new video">Merge selected</button>
        <button class="secondary" data-edit="remove" data-tip="Leave the selected sections out and join the rest into one new video">Remove selected</button>
        <button class="secondary" data-edit="clips" data-tip="Save each selected section as its own clip">Save as clips</button>
      </div>`;
    this.track = root.querySelector(".edit-track")!;
    this.ranges = root.querySelector(".edit-ranges")!;
    this.pending = root.querySelector(".edit-pending")!;
    this.playhead = root.querySelector(".edit-playhead")!;
    this.time = root.querySelector(".edit-time")!;
    this.hint = root.querySelector(".edit-hint")!;
    this.actions = [...root.querySelectorAll<HTMLButtonElement>('[data-edit="keep"], [data-edit="remove"], [data-edit="clips"]')];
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
      else if (action === "back") this.skip(-SKIP_SECONDS);
      else if (action === "forward") this.skip(SKIP_SECONDS);
      else if (action === "mute") this.toggleMute();
      else this.run(action as EditMode);
      this.returnFocus();
    });
    this.speed.addEventListener("change", () => {
      this.rate = Number(this.speed.value);
      if (this.video) this.video.playbackRate = this.video.defaultPlaybackRate = this.rate;
      this.returnFocus();
    });
    this.track.addEventListener("pointerdown", (e) => this.onPointerDown(e));
  }

  attach(item: MediaItem, video: HTMLVideoElement) {
    this.stopLoop();
    this.item = item;
    this.video = video;
    this.root.hidden = false;
    video.muted = this.muted;
    video.defaultPlaybackRate = video.playbackRate = this.rate;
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

  skip(seconds: number) {
    const video = this.video;
    if (!video) return;
    const end = this.duration || video.currentTime;
    video.currentTime = Math.min(end, Math.max(0, video.currentTime + seconds));
  }

  markIn() {
    if (!this.video || !this.item) return;
    this.current.pendingIn = this.video.currentTime;
    this.render();
  }

  markOut() {
    if (!this.video || !this.item) return;
    const marks = this.current;
    const end = this.video.currentTime;
    if (marks.pendingIn === null) return this.opts.onHint("Press I first to mark where the section starts");
    if (end - marks.pendingIn < MIN_SECTION) return this.opts.onHint("The out point has to come after the in point");
    marks.sections = normalize([...marks.sections, { start: marks.pendingIn, end }]);
    marks.pendingIn = null;
    this.render();
  }

  private syncMute() {
    const label = this.muted ? "Unmute" : "Mute";
    this.muteButton.innerHTML = this.muted ? icons.volumeOff : icons.volume;
    this.muteButton.setAttribute("aria-label", label);
    this.muteButton.setAttribute("aria-pressed", String(this.muted));
    this.muteButton.dataset.tip = label;
  }

  private returnFocus() {
    (document.activeElement as HTMLElement | null)?.blur?.();
    this.root.closest<HTMLElement>(".viewer")?.focus({ preventScroll: true });
  }

  private syncPlay() {
    const playing = Boolean(this.video && !this.video.paused && !this.video.ended);
    const label = playing ? "Pause" : "Play";
    this.playButton.innerHTML = playing ? icons.pauseFill : icons.playFill;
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

  private get duration() {
    const d = this.video?.duration ?? 0;
    return Number.isFinite(d) && d > 0 ? d : 0;
  }

  private clear() {
    if (!this.item) return;
    this.marks.delete(this.item.path);
    this.render();
  }

  private run(mode: EditMode) {
    if (!this.item) return;
    const sections = this.current.sections;
    if (sections.length) this.opts.onRun(this.item, sections.map((s) => ({ ...s })), mode);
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
    this.hint.textContent =
      pendingIn !== null
        ? `In at ${formatTime(pendingIn)} · press O to set the out point`
        : sections.length
          ? `${sections.length} section${sections.length === 1 ? "" : "s"} · ${formatTime(total)} selected`
          : "Press I to mark an in point and O to mark an out point";
    for (const button of this.actions) button.disabled = !sections.length;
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

function normalize(sections: Section[]) {
  const sorted = [...sections].sort((a, b) => a.start - b.start);
  const merged: Section[] = [];
  for (const s of sorted) {
    const last = merged[merged.length - 1];
    if (last && s.start <= last.end) last.end = Math.max(last.end, s.end);
    else merged.push({ ...s });
  }
  return merged;
}
