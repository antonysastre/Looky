import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  baseName,
  isDir,
  keyOf,
  moveBack,
  moveToFolder,
  moveToTrash,
  normalizePath,
  parentDir,
  scanFolder,
  STITCH_CANCELLED,
  cancelStitch,
  stitchVideos,
  takeOpenPath,
  videoFormat,
  type Kind,
  type MediaItem,
} from "./api";
import { SLOTS, SortFolders } from "./cull";
import { Grid, type Section } from "./grid";
import { icons } from "./icons";
import { Jobs, type Job } from "./jobs";
import { installTooltips } from "./tooltip";
import { Viewer } from "./viewer";

type Filter = "all" | Kind;
type Sort = "name" | "newest" | "oldest" | "largest";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

const prefs = {
  get<T>(key: string, fallback: T): T {
    const raw = localStorage.getItem(`looky.${key}`);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  },
  set(key: string, value: unknown) {
    localStorage.setItem(`looky.${key}`, JSON.stringify(value));
  },
};

const state = {
  folder: "",
  all: [] as MediaItem[],
  visible: [] as MediaItem[],
  filter: "all" as Filter,
  sort: prefs.get<Sort>("sort", "name"),
  query: "",
  recursive: prefs.get("recursive", false),
  group: prefs.get("group", true),
  sections: [] as Section[],
  rowHeight: prefs.get("rowHeight", 220),
  loadId: 0,
};

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
const comparators: Record<Sort, (a: MediaItem, b: MediaItem) => number> = {
  name: (a, b) => collator.compare(a.name, b.name) || collator.compare(a.path, b.path),
  newest: (a, b) => b.modified - a.modified,
  oldest: (a, b) => a.modified - b.modified,
  largest: (a, b) => b.size - a.size,
};

interface Group {
  folder: string;
  items: MediaItem[];
}

const groupComparators: Record<Sort, (a: Group, b: Group) => number> = {
  name: (a, b) =>
    Number(b.folder === state.folder) - Number(a.folder === state.folder) || collator.compare(a.folder, b.folder),
  newest: (a, b) => comparators.newest(a.items[0], b.items[0]),
  oldest: (a, b) => comparators.oldest(a.items[0], b.items[0]),
  largest: (a, b) => comparators.largest(a.items[0], b.items[0]),
};

function folderLinks(folder: string) {
  if (folder === state.folder) return [null];
  const segments = folderSegments(folder);
  return segments.map((_, i) => `${state.folder}/${segments.slice(0, i + 1).join("/")}`);
}

function folderSegments(folder: string) {
  if (folder === state.folder) return [baseName(folder)];
  return folder.slice(state.folder.length + 1).split(/[\\/]/);
}

function arrange(items: MediaItem[]): { items: MediaItem[]; sections: Section[] } {
  const sorted = items.sort(comparators[state.sort]);
  if (!state.recursive || !state.group) return { items: sorted, sections: [] };

  const byFolder = new Map<string, MediaItem[]>();
  for (const item of sorted) {
    const folder = parentDir(item.path);
    const list = byFolder.get(folder);
    if (list) list.push(item);
    else byFolder.set(folder, [item]);
  }
  if (byFolder.size < 2) return { items: sorted, sections: [] };

  const groups = [...byFolder].map(([folder, list]) => ({ folder, items: list }));
  groups.sort(groupComparators[state.sort]);

  const sections: Section[] = [];
  const ordered: MediaItem[] = [];
  for (const group of groups) {
    sections.push({
      start: ordered.length,
      end: ordered.length + group.items.length,
      path: folderSegments(group.folder),
      folders: folderLinks(group.folder),
      detail: countLabel(group.items),
    });
    ordered.push(...group.items);
  }
  return { items: ordered, sections };
}

function folderLabel(item: MediaItem) {
  const folder = parentDir(item.path);
  return state.recursive && folder !== state.folder ? folderSegments(folder).join("/") : "";
}

const app = $("app");
const scroller = $("scroller");
const searchInput = $<HTMLInputElement>("search");
const sortSelect = $<HTMLSelectElement>("sort");
const sizeInput = $<HTMLInputElement>("size");
const recursiveButton = $<HTMLButtonElement>("recursive");
const backButton = $<HTMLButtonElement>("back");
const history: { folder: string; selected?: string }[] = [];

installTooltips();
$("open").innerHTML = icons.folder;
recursiveButton.innerHTML = icons.subfolders;
$("group").innerHTML = icons.group;
backButton.innerHTML = icons.prev;
backButton.addEventListener("click", goBack);
$("search-icon").innerHTML = icons.search;
$("size-small").innerHTML = icons.small;
$("size-large").innerHTML = icons.large;
sortSelect.value = state.sort;
sizeInput.value = String(state.rowHeight);
const groupButton = $<HTMLButtonElement>("group");
recursiveButton.setAttribute("aria-pressed", String(state.recursive));
groupButton.setAttribute("aria-pressed", String(state.group));
groupButton.hidden = !state.recursive;

const grid = new Grid(scroller, {
  onOpen: (index) => viewer.open(state.visible, index),
  onFolder: (folder) => loadFolder(folder),
  onMarks: renderStitchBar,
});
grid.setRowHeight(state.rowHeight);

const viewer = new Viewer(app, $("toolbar"), {
  onIndexChange: (index) => grid.select(index, false),
  onClose: (index) => {
    grid.select(index, false);
    grid.reveal(index);
    if (rescanPending) rescan();
  },
  onTrash: trashAt,
  folderLabel,
  gridLabel: () => baseName(state.folder),
  onFolder: (item) => loadFolder(parentDir(item.path), item.path, false),
  onSortFolders: () => sortFolders.edit(),
});

const sortFoldersButton = $<HTMLButtonElement>("sort-folders-open");
const viewerSortFoldersButton = document.querySelector<HTMLElement>('.viewer-bar [data-action="sortFolders"]')!;
sortFoldersButton.innerHTML = icons.sortFolders;
sortFoldersButton.addEventListener("click", () => sortFolders.edit());
const sortFolders = new SortFolders($<HTMLDialogElement>("sort-folders"), syncSortFolderTips);
syncSortFolderTips();

const jobs = new Jobs(
  $<HTMLButtonElement>("jobs"),
  $("jobs-count"),
  $("jobs-panel"),
  $("jobs-list"),
  $<HTMLButtonElement>("jobs-clear"),
  showJobOutput,
  (job) => {
    jobs.cancelling(job);
    cancelStitch(job.id);
  },
);
$("jobs").insertAdjacentHTML("afterbegin", icons.jobs);
const stitchRun = $<HTMLButtonElement>("stitch-run");
stitchRun.addEventListener("click", startStitch);
$("stitch-clear").addEventListener("click", () => grid.clearMarks());
listen<{ id: number; progress: number }>("stitch-progress", (e) => jobs.progress(e.payload.id, e.payload.progress));

function syncSortFolderTips() {
  sortFoldersButton.dataset.tip = viewerSortFoldersButton.dataset.tip = sortFolders.summary();
}

function countLabel(items: MediaItem[]) {
  const photos = items.filter((i) => i.kind === "image").length;
  const videos = items.length - photos;
  const plural = (n: number, word: string) => `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;
  if (!items.length) return "No photos or videos";
  if (!videos) return plural(photos, "photo");
  if (!photos) return plural(videos, "video");
  return `${plural(photos, "photo")}, ${plural(videos, "video")}`;
}

function showMessage(text: string | null, action?: { label: string; run: () => void }) {
  const message = $("message");
  message.hidden = text === null;
  if (text === null) return;
  $("message-text").textContent = text;
  const button = $<HTMLButtonElement>("message-action");
  button.hidden = !action;
  if (action) {
    button.textContent = action.label;
    button.onclick = action.run;
  }
}

function refresh(keepPath?: string, keepScroll = false) {
  const selectedPath = keepPath ?? state.visible[grid.selected]?.path;
  const query = state.query.trim().toLowerCase();
  const { items, sections } = arrange(
    state.all
      .filter((i) => state.filter === "all" || i.kind === state.filter)
      .filter((i) => !query || i.name.toLowerCase().includes(query)),
  );
  state.visible = items;
  state.sections = sections;

  const selected = selectedPath ? state.visible.findIndex((i) => i.path === selectedPath) : -1;
  grid.setItems(state.visible, selected, sections, keepScroll);

  if (!state.folder) return;
  if (!state.all.length) {
    showMessage("This folder has no photos or videos.", state.recursive
      ? { label: "Open another folder", run: chooseFolder }
      : { label: "Include subfolders", run: () => setRecursive(true) });
  } else if (!state.visible.length) {
    showMessage(query ? `Nothing named “${state.query.trim()}”.` : "Nothing of this type here.", {
      label: "Show everything",
      run: () => {
        searchInput.value = state.query = "";
        setFilter("all");
      },
    });
  } else {
    showMessage(null);
  }
}

async function loadFolder(target: string, focusPath?: string, openFocused = true, fromHistory = false) {
  const folder = normalizePath(target);
  if (state.folder && folder !== state.folder && !fromHistory) {
    history.push({ folder: state.folder, selected: state.visible[grid.selected]?.path });
  }
  backButton.hidden = !history.length;
  backButton.dataset.tip = history.length ? `Back to ${baseName(history[history.length - 1].folder)}` : "";
  if (viewer.isOpen) viewer.close();
  const loadId = ++state.loadId;
  state.folder = folder;
  app.classList.add("has-folder");
  $("empty").hidden = true;
  $("controls").hidden = false;
  $("folder-name").textContent = baseName(folder);
  $("folder-name").dataset.tip = folder;
  $("folder-count").textContent = "Reading folder…";
  getCurrentWindow().setTitle(baseName(folder));
  rememberRecent(folder);

  try {
    const items = await scanFolder(folder, state.recursive);
    if (loadId !== state.loadId) return;
    state.all = items;
    $("folder-count").textContent = countLabel(items);
    refresh(focusPath);
    if (focusPath && openFocused && grid.selected >= 0) viewer.open(state.visible, grid.selected);
    else scroller.focus({ preventScroll: true });
  } catch (error) {
    if (loadId !== state.loadId) return;
    state.all = [];
    refresh();
    $("folder-count").textContent = "";
    showMessage(`Couldn’t open this folder: ${error}`, { label: "Open another folder", run: chooseFolder });
  }
}

async function openPath(target: string) {
  const path = normalizePath(target);
  if (await isDir(path)) return loadFolder(path);
  const folder = parentDir(path);
  if (viewer.isOpen) viewer.close();
  if (folder === state.folder) {
    const index = state.visible.findIndex((i) => i.path === path);
    if (index >= 0) return viewer.open(state.visible, index);
  }
  return loadFolder(folder, path);
}

function goBack() {
  const previous = history.pop();
  if (previous) loadFolder(previous.folder, previous.selected, false, true);
}

function goUp() {
  const parent = parentDir(state.folder);
  if (state.folder && parent !== state.folder) loadFolder(parent);
}

async function chooseFolder() {
  const picked = await openDialog({ directory: true, defaultPath: state.folder || undefined });
  if (typeof picked === "string") loadFolder(picked);
}

interface Undo {
  item: MediaItem;
  from: string;
  created: string | null;
  message: string;
}

const UNDO_LIMIT = 100;
const undoStack: Undo[] = [];
let fileOps = Promise.resolve();

function queue(op: () => Promise<unknown>) {
  fileOps = fileOps.then(op).then(
    () => undefined,
    (error) => void toast(`Something went wrong: ${error}`),
  );
  return fileOps;
}

function remember(entry: Undo) {
  undoStack.push(entry);
  if (undoStack.length > UNDO_LIMIT) undoStack.shift();
}

function trashAt(index: number) {
  const path = state.visible[index]?.path;
  return path ? queue(() => trash(path)) : Promise.resolve();
}

async function trash(path: string) {
  const index = state.visible.findIndex((i) => i.path === path);
  const item = state.visible[index];
  if (!item) return;
  let trashed: string | null;
  try {
    trashed = await moveToTrash(item.path);
  } catch (error) {
    toast(`Couldn’t move “${item.name}” to the Trash: ${error}`);
    return;
  }
  settle(item.path, null);
  if (trashed) remember({ item, from: trashed, created: null, message: `Put back “${item.name}”` });
  toast(`Moved “${item.name}” to the Trash${trashed ? " · ⌘Z to undo" : ""}`);
}

function sortInto(slot: number) {
  queue(() => sortSelectedInto(slot));
}

function undo() {
  queue(async () => {
    const entry = undoStack.pop();
    if (!entry) return toast("Nothing to undo");
    try {
      await moveBack(entry.from, entry.item.path, entry.created);
    } catch (error) {
      toast(`Couldn’t undo: ${error}`);
      return;
    }
    putBack(entry);
    toast(entry.message);
  });
}

function putBack({ item, from }: Undo) {
  const shown = inView(item.path);
  state.all = state.all.filter((i) => i.path !== from && i.path !== item.path);
  if (shown) state.all.push(item);
  $("folder-count").textContent = countLabel(state.all);
  refresh(shown ? item.path : undefined, true);
  if (viewer.isOpen) {
    if (state.visible.length) viewer.update(state.visible, Math.max(0, grid.selected));
    else viewer.close();
  }
}

async function sortSelectedInto(slot: number) {
  const index = grid.selected;
  const item = state.visible[index];
  const name = sortFolders.name(slot);
  if (!item || !name) return;
  const folder = `${state.folder}/${name}`;
  if (parentDir(item.path) === folder) return toast(`“${item.name}” is already in ${name}`);
  let moved: { path: string; created: string | null };
  try {
    moved = await moveToFolder(item.path, folder);
  } catch (error) {
    toast(`Couldn’t move “${item.name}” to ${name}: ${error}`);
    return;
  }
  settle(item.path, state.recursive ? { ...item, path: moved.path, name: baseName(moved.path) } : null);
  remember({ item, from: moved.path, created: moved.created, message: `Moved “${item.name}” back` });
  toast(`Moved “${item.name}” to ${name} · ⌘Z to undo`);
}

const formats = new Map<string, Promise<string>>();
let stitchToken = 0;

function markedItems() {
  const byPath = new Map(state.visible.map((i) => [i.path, i]));
  return grid.marked.map((p) => byPath.get(p)).filter((i): i is MediaItem => Boolean(i));
}

function renderStitchBar() {
  const items = markedItems();
  const bar = $("stitch-bar");
  bar.hidden = !items.length;
  document.body.classList.toggle("stitching", items.length > 0);
  if (!items.length) return;
  const key = items[0];
  const videos = items.every((i) => i.kind === "video");
  $("stitch-key").textContent = `Key: ${key.name}`;
  stitchRun.disabled = !videos || items.length < 2;
  stitchRun.innerHTML = `${icons.stitch}<span>${items.length > 1 ? `Stitch ${items.length} videos` : "Stitch"}</span>`;
  stitchRun.dataset.tip = "Stitch in the key video’s format";
  const format = $("stitch-format");
  if (!videos) return void (format.textContent = "Only videos can be stitched");
  const hint = items.length < 2 ? " · ⌘-click more videos" : "";
  format.textContent = `Reading format…${hint}`;
  const token = ++stitchToken;
  if (!formats.has(key.path)) formats.set(key.path, videoFormat(key.path).catch((e) => String(e)));
  formats.get(key.path)!.then((text) => {
    if (token === stitchToken) format.textContent = `${text}${hint}`;
  });
}

function startStitch() {
  const items = markedItems();
  if (items.length < 2 || items.some((i) => i.kind !== "video")) return;
  const key = items[0];
  const job = jobs.add(`${key.name.replace(/\.[^.]+$/, "")} stitched`, `${items.length} videos · ${baseName(parentDir(key.path))}`);
  grid.clearMarks();
  toast(`Stitching ${items.length} videos…`);
  stitchVideos(job.id, items.map((i) => i.path)).then(
    (output) => {
      jobs.finish(job, output);
      toast(`Created “${baseName(output)}”`);
      if (inView(output)) rescan();
    },
    (error) => {
      if (String(error) === STITCH_CANCELLED) return jobs.cancelled(job);
      jobs.fail(job, String(error));
      toast(`Couldn’t stitch: ${error}`);
    },
  );
}

function inView(path: string) {
  const folder = parentDir(path);
  return folder === state.folder || (state.recursive && folder.startsWith(`${state.folder}/`));
}

let rescanPending = false;
function rescan() {
  if (viewer.isOpen) return void (rescanPending = true);
  rescanPending = false;
  queue(async () => {
    const loadId = state.loadId;
    const items = await scanFolder(state.folder, state.recursive).catch(() => null);
    if (!items || loadId !== state.loadId) return;
    if (viewer.isOpen) return void (rescanPending = true);
    state.all = items;
    $("folder-count").textContent = countLabel(items);
    refresh(undefined, true);
  });
}

function showJobOutput(job: Job) {
  if (!job.output) return;
  if (!inView(job.output)) return loadFolder(parentDir(job.output), job.output, false);
  const index = state.visible.findIndex((i) => i.path === job.output);
  if (index >= 0) grid.select(index);
  else toast("It’s hidden by the current filter");
}

function settle(path: string, replacement: MediaItem | null) {
  const index = state.visible.findIndex((i) => i.path === path);
  const next = index >= 0 ? (state.visible[index + 1] ?? state.visible[index - 1]) : undefined;
  state.all = replacement
    ? state.all.map((i) => (i.path === path ? replacement : i))
    : state.all.filter((i) => i.path !== path);
  $("folder-count").textContent = countLabel(state.all);
  refresh(next?.path, true);
  if (viewer.isOpen) viewer.update(state.visible, Math.max(0, grid.selected));
}

function setFilter(filter: Filter) {
  state.filter = filter;
  document.querySelectorAll<HTMLButtonElement>("[data-filter]").forEach((b) => {
    b.setAttribute("aria-checked", String(b.dataset.filter === filter));
  });
  refresh();
}

function setRecursive(recursive: boolean) {
  state.recursive = recursive;
  prefs.set("recursive", recursive);
  recursiveButton.setAttribute("aria-pressed", String(recursive));
  groupButton.hidden = !recursive;
  if (state.folder) loadFolder(state.folder);
}

function setGroup(group: boolean) {
  state.group = group;
  prefs.set("group", group);
  groupButton.setAttribute("aria-pressed", String(group));
  refresh();
}

let rowHeightFrame = 0;
let rowHeightSave = 0;
function setRowHeight(height: number) {
  state.rowHeight = Math.max(100, Math.min(420, height));
  sizeInput.value = String(state.rowHeight);
  if (!rowHeightFrame) {
    rowHeightFrame = requestAnimationFrame(() => {
      rowHeightFrame = 0;
      grid.setRowHeight(state.rowHeight);
    });
  }
  clearTimeout(rowHeightSave);
  rowHeightSave = window.setTimeout(() => prefs.set("rowHeight", state.rowHeight), 400);
}

function rememberRecent(folder: string) {
  const recent = [folder, ...prefs.get<string[]>("recent", []).filter((f) => f !== folder)].slice(0, 6);
  prefs.set("recent", recent);
}

function renderRecent() {
  const recent = prefs.get<string[]>("recent", []);
  $("recent").hidden = !recent.length;
  const list = $("recent-list");
  list.replaceChildren(
    ...recent.map((folder) => {
      const li = document.createElement("li");
      const button = document.createElement("button");
      button.innerHTML = `${icons.folder}<span class="recent-name"></span><span class="recent-path"></span>`;
      button.querySelector(".recent-name")!.textContent = baseName(folder);
      button.querySelector(".recent-path")!.textContent = parentDir(folder);
      button.onclick = () => loadFolder(folder);
      li.append(button);
      return li;
    }),
  );
}

let toastTimer = 0;
function toast(text: string) {
  const el = $("toast");
  el.textContent = text;
  el.classList.add("visible");
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => el.classList.remove("visible"), 2800);
}

$("open").addEventListener("click", chooseFolder);
$("open-empty").addEventListener("click", chooseFolder);
recursiveButton.addEventListener("click", () => setRecursive(!state.recursive));
groupButton.addEventListener("click", () => setGroup(!state.group));
sortSelect.addEventListener("change", () => {
  state.sort = sortSelect.value as Sort;
  prefs.set("sort", state.sort);
  refresh();
});
sizeInput.addEventListener("input", () => setRowHeight(Number(sizeInput.value)));
document.querySelectorAll<HTMLButtonElement>("[data-filter]").forEach((b) => {
  b.addEventListener("click", () => setFilter(b.dataset.filter as Filter));
});

let searchTimer = 0;
searchInput.addEventListener("input", () => {
  clearTimeout(searchTimer);
  searchTimer = window.setTimeout(() => {
    state.query = searchInput.value;
    refresh();
  }, 90);
});

window.addEventListener("keydown", (e) => {
  if (sortFolders.isOpen) return;
  const mod = e.metaKey || e.ctrlKey;
  if (mod && e.key === "[") {
    e.preventDefault();
    return goBack();
  }
  if (mod && e.key === "ArrowUp") {
    e.preventDefault();
    return goUp();
  }
  if (mod && keyOf(e) === "j") {
    e.preventDefault();
    return startStitch();
  }
  if (mod && keyOf(e) === "o") {
    e.preventDefault();
    return chooseFolder();
  }
  const target = e.target as HTMLElement;
  if ((e.key === "Enter" || e.key === " ") && target instanceof HTMLButtonElement) return;
  if (target instanceof HTMLInputElement && target.type === "range") return;
  const typing = target instanceof HTMLInputElement || target instanceof HTMLSelectElement;
  if (mod && !e.shiftKey && keyOf(e) === "z" && !typing) {
    e.preventDefault();
    return undo();
  }
  const slot = Number(e.key);
  if (!typing && !mod && !e.altKey && slot >= 1 && slot <= SLOTS && sortFolders.name(slot)) {
    e.preventDefault();
    return sortInto(slot);
  }
  if (viewer.isOpen) return viewer.handleKey(e);

  if (mod && keyOf(e) === "f") {
    e.preventDefault();
    searchInput.focus();
    searchInput.select();
    return;
  }
  if (typing) {
    if (e.key === "Escape" || e.key === "Enter" || e.key === "ArrowDown") {
      (e.target as HTMLElement).blur();
      scroller.focus({ preventScroll: true });
      if (e.key !== "Escape" && grid.selected < 0) grid.move("right");
      e.preventDefault();
    }
    return;
  }

  const moves: Record<string, "left" | "right" | "up" | "down"> = {
    ArrowLeft: "left",
    ArrowRight: "right",
    ArrowUp: "up",
    ArrowDown: "down",
  };
  if (moves[e.key]) grid.move(moves[e.key]);
  else if ((e.key === "Enter" || e.key === " ") && grid.selected >= 0) viewer.open(state.visible, grid.selected);
  else if (e.key === "PageDown") grid.page(1);
  else if (e.key === "PageUp") grid.page(-1);
  else if (e.key === "Home" && state.visible.length) grid.select(0);
  else if (e.key === "End" && state.visible.length) grid.select(state.visible.length - 1);
  else if (mod && (e.key === "=" || e.key === "+")) setRowHeight(state.rowHeight + 40);
  else if (mod && e.key === "-") setRowHeight(state.rowHeight - 40);
  else if (mod && e.key === "Backspace" && grid.selected >= 0) trashAt(grid.selected);
  else if (e.key === "Escape" && grid.marked.length) grid.clearMarks();
  else if (e.key === "Escape" && jobs.isOpen) jobs.toggle(false);
  else if (e.key === "Escape" && state.query) {
    searchInput.value = state.query = "";
    refresh();
  } else return;
  e.preventDefault();
});

scroller.addEventListener(
  "wheel",
  (e) => {
    if (!e.ctrlKey) return;
    e.preventDefault();
    setRowHeight(state.rowHeight * Math.exp(-e.deltaY * 0.01));
  },
  { passive: false },
);

getCurrentWebview().onDragDropEvent((event) => {
  const overlay = $("drop-overlay");
  const { type } = event.payload;
  if (type === "enter" || type === "over") overlay.hidden = false;
  else overlay.hidden = true;
  if (type === "drop" && event.payload.paths.length) openPath(event.payload.paths[0]);
});

async function syncFullscreen() {
  document.body.classList.toggle("fullscreen", await getCurrentWindow().isFullscreen());
}

window.addEventListener("resize", syncFullscreen);

function consumeOpenPath() {
  takeOpenPath().then((path) => {
    if (path) openPath(path);
  });
}

listen("open-path", consumeOpenPath);
renderRecent();
syncFullscreen();
consumeOpenPath();
