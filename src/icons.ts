import { convertFileSrc } from "@tauri-apps/api/core";

customElements.define(
  "sf-symbol",
  class extends HTMLElement {
    connectedCallback() {
      this.ariaHidden = "true";
      this.style.maskImage = `url("${convertFileSrc(this.getAttribute("name")!, "symbol")}")`;
    }
  },
);

const symbol = (name: string) => `<sf-symbol name="${name}"></sf-symbol>`;

export const icons = {
  play: symbol("play.fill"),
  pause: symbol("pause.fill"),
  clip: symbol("scissors"),
  slowmo: symbol("slowmo"),
  remove: symbol("minus.rectangle"),
  video: symbol("video"),
  volume: symbol("speaker.wave.2.fill"),
  volumeOff: symbol("speaker.slash.fill"),
  extract: symbol("photo.badge.arrow.down"),
  skipBack: symbol("gobackward.5"),
  skipForward: symbol("goforward.5"),
  folder: symbol("folder"),
  sidebar: symbol("sidebar.left"),
  sortFolders: symbol("sidebar.right"),
  sort: symbol("line.3.horizontal.decrease"),
  up: symbol("arrow.up.folder"),
  all: symbol("square.grid.2x2"),
  photo: symbol("photo"),
  check: symbol("checkmark"),
  close: symbol("xmark"),
  prev: symbol("chevron.left"),
  next: symbol("chevron.right"),
  info: symbol("info.circle"),
  trash: symbol("trash"),
  slideshow: symbol("play.rectangle"),
  slideshowPause: symbol("pause.rectangle"),
  stitch: symbol("rectangle.split.2x1"),
  search: symbol("magnifyingglass"),
  smaller: symbol("minus"),
  larger: symbol("plus"),
};
