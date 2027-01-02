import { icons } from "./icons";

type Row = [label: string, ...keys: string[]];

const GROUPS: [title: string, rows: Row[]][] = [
  [
    "Anywhere",
    [
      ["Move", "E", "A", "D", "F"],
      ["Open folder", "⌘O"],
      ["Previous folder", "⌘←"],
      ["Parent folder", "⌘↑"],
      ["Sort folder", "1–9"],
      ["Keep", "G"],
      ["Delete", "R"],
      ["Trash", "⌘⌫"],
      ["Undo", "⌘Z"],
      ["Show in Finder", "⌥⌘R"],
      ["Show folders", "⌥⌘S"],
      ["New folder", "⇧⌘N"],
      ["Full screen", "⌃⌘F"],
      ["Shortcuts", "?"],
    ],
  ],
  [
    "Grid",
    [
      ["Open", "Enter", "Space"],
      ["First / last", "Home", "End"],
      ["Select range", "⇧ + arrows"],
      ["Select all", "⌘A"],
      ["Clear", "Esc"],
      ["Filter", "⌘F"],
      ["Thumbnail size", "⌘−", "⌘+"],
      ["Stitch", "⌘J"],
    ],
  ],
  [
    "Viewer",
    [
      ["Zoom", "−", "+"],
      ["Fit / actual pixels", "0", "1"],
      ["Info", "⌘I"],
      ["Slideshow", "P"],
      ["Backdrop", "B"],
      ["Back to grid", "Esc"],
    ],
  ],
  [
    "Video",
    [
      ["Play", "K", "Space"],
      ["Back / forward", "J", "L"],
      ["Frame back / forward", ",", "."],
      ["Slower / faster", "H", "Ä"],
      ["Mute", "M"],
      ["In / out", "I", "O"],
      ["Drop mark", "U"],
      ["Clear marks", "⇧U"],
      ["Merge on / off", "V"],
      ["Clip", "C"],
      ["Slowmo 50%", "Z"],
      ["Remove", "X"],
    ],
  ],
];

const row = ([label, ...keys]: Row) =>
  `<div><dt>${label}</dt><dd>${keys.map((key) => `<kbd>${key}</kbd>`).join("")}</dd></div>`;

export class Help {
  private dialog = document.createElement("dialog");

  constructor() {
    this.dialog.className = "help";
    this.dialog.tabIndex = -1;
    this.dialog.setAttribute("aria-labelledby", "help-title");
    this.dialog.innerHTML = `
      <header class="drawer-header">
        <h2 id="help-title">Shortcuts</h2>
        <button class="icon-button" aria-label="Close">${icons.close}</button>
      </header>
      <div class="help-groups">
        ${GROUPS.map(([title, rows]) => `<section><h3>${title}</h3><dl>${rows.map(row).join("")}</dl></section>`).join("")}
      </div>`;
    this.dialog.addEventListener("click", (e) => {
      if (e.target === this.dialog || (e.target as HTMLElement).closest("button")) this.dialog.close();
    });
    document.body.append(this.dialog);
  }

  handleKey(e: KeyboardEvent, typing: boolean) {
    const asked = e.key === "?" && !e.metaKey && !e.ctrlKey;
    if (this.dialog.open) {
      if (!asked && e.key !== "Escape") return true;
      e.preventDefault();
      if (!e.repeat) this.dialog.close();
      return true;
    }
    if (!asked || typing) return false;
    e.preventDefault();
    if (!e.repeat) this.open();
    return true;
  }

  open() {
    if (this.dialog.open) return;
    this.dialog.showModal();
    this.dialog.focus();
    this.dialog.scrollTop = 0;
  }
}
