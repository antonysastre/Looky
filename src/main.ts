import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import {
  baseName,
  collator,
  isDir,
  isWithin,
  keyOf,
  moveKeyOf,
  moveAsClip,
  moveBack,
  moveToFolder,
  moveToTrash,
  normalizePath,
  parentDir,
  rebase,
  removeEmptyFolder,
  scanFolder,
  JOB_CANCELLED,
  cancelJob,
  editVideo,
  extractJpegs,
  isRaw,
  stitchVideos,
  takeOpenPath,
  videoFormat,
  type Edited,
  type EditMode,
  type Kind,
  type MediaItem,
  type Section as EditSection,
} from "./api";
import { homeOf, pileFolder, pileOf, PILES, SLOTS, SortFolders, type Pile } from "./cull";
import { Grid, type Section } from "./grid";
import { Help } from "./help";
import { icons } from "./icons";
import { Jobs, type Job } from "./jobs";
import { ContextMenu } from "./menu";
import { commands, MenuBar, orInText, outsideText } from "./menubar";
import { installTooltips } from "./tooltip";
import { FolderTree } from "./tree";
import { BACKGROUNDS, Viewer } from "./viewer";

type Filter = "all" | Kind;
type Sort = "name" | "newest" | "oldest" | "largest";

const FFMPEG_CREDIT = "Uses FFmpeg under the LGPL 2.1.\nSource: github.com/antonysastre/Looky/releases";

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
      key: group.folder,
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
const sizeInput = $<HTMLInputElement>("size");
const help = new Help();
const backButton = $<HTMLButtonElement>("back");
const history: { folder: string; selected?: string }[] = [];

installTooltips();
backButton.innerHTML = icons.prev;
backButton.addEventListener("click", goBack);
$("search-icon").innerHTML = icons.search;
$("size-small").innerHTML = icons.smaller;
$("size-large").innerHTML = icons.larger;
$("sort").innerHTML = icons.sort;
const FILTER_ICONS: Record<Filter, string> = { all: icons.all, image: icons.photo, video: icons.video };
document.querySelectorAll<HTMLButtonElement>("[data-filter]").forEach((b) => {
  b.innerHTML = FILTER_ICONS[b.dataset.filter as Filter];
});
sizeInput.value = String(state.rowHeight);

const itemMenu = new ContextMenu<string[]>([
  ["Show in Finder", (paths) => revealItemInDir(paths)],
  null,
  [(paths) => pileLabel(paths, "keep"), (paths) => queue(() => moveToPile(paths, "keep"))],
  [(paths) => pileLabel(paths, "delete"), (paths) => queue(() => moveToPile(paths, "delete"))],
  ["Move to Trash", (paths) => queue(() => trash(paths))],
]);

const menuBar = new MenuBar({
  folders: () => prefs.get<string[]>("recent", []),
  open: (folder) => openRoot(folder),
  clear: () => {
    prefs.set("recent", []);
    renderRecent();
    menuBar.sync();
  },
});

const grid = new Grid(scroller, {
  onOpen: (index) => viewer.open(state.visible, index),
  onMenu: (e, paths) => itemMenu.popup(e, paths),
  onFolder: (folder) => loadFolder(folder),
  onMarks: renderSelection,
  onSelect: () => menuBar.sync(),
  onDrag: (paths) =>
    paths.length
      ? {
          label: named(itemsAt(paths)),
          move: (x, y) => tree.aim(x, y) !== null,
          drop: (x, y) => {
            const folder = tree.aim(x, y);
            tree.aim();
            if (folder) queue(() => moveInto(paths, folder));
          },
          cancel: () => tree.aim(),
        }
      : null,
});
grid.setRowHeight(state.rowHeight);

const viewer = new Viewer(app, $("toolbar"), {
  onIndexChange: (index) => grid.select(index, false),
  onClose: (index) => {
    const path = state.visible[index]?.path;
    if (path && grid.marked.length && !grid.marked.includes(path)) grid.clearMarks();
    grid.select(index, false);
    grid.reveal(index);
    if (rescanPending) rescan();
  },
  onTrash: (item) => queue(() => trash([item.path])),
  onMenu: (e, item) => itemMenu.popup(e, [item.path]),
  folderLabel,
  gridLabel: () => baseName(state.folder),
  onFolder: (item) => loadFolder(parentDir(item.path), item.path, false),
  onChange: () => syncPanels(),
  onEdit: startEdit,
  onHint: (text) => toast(text),
});

const tree = new FolderTree($("tree"), {
  onOpen: (folder) => loadFolder(folder),
  onFocus: focusFolder,
  onMoved: folderMoved,
  onTrash: (folder) => queue(() => trashFolder(folder)),
  onHint: (text) => toast(text),
});
const sidebar = $("sidebar");
const sidebarButton = $<HTMLButtonElement>("sidebar-toggle");
sidebarButton.innerHTML = icons.sidebar;
sidebarButton.addEventListener("click", () => setSidebar(sidebar.hidden === true));
setSidebar(prefs.get("sidebar", true));
$("folder-up").innerHTML = icons.up;
$("folder-up").addEventListener("click", goUp);

const subfoldersButton = $<HTMLButtonElement>("subfolders");
subfoldersButton.setAttribute("aria-checked", String(state.recursive));
subfoldersButton.addEventListener("click", () => setRecursive(!state.recursive));

const extractButton = $<HTMLButtonElement>("extract");
extractButton.addEventListener("click", startExtract);

const sortFoldersButton = $<HTMLButtonElement>("sort-folders-open");
sortFoldersButton.innerHTML = icons.sortFolders;
sortFoldersButton.addEventListener("click", toggleSortFolders);
const sortFolders = new SortFolders($("sort-folders"), () => renderSelection(), () => syncPanels());
syncPanels();

const jobs = new Jobs(
  $<HTMLButtonElement>("jobs"),
  $("jobs-count"),
  $("jobs-panel"),
  $("jobs-list"),
  $<HTMLButtonElement>("jobs-clear"),
  showJobOutput,
  (job) => {
    jobs.cancelling(job);
    cancelJob(job.id);
  },
);
$("jobs-ring").insertAdjacentHTML("afterbegin", icons.check);
const stitchRun = $<HTMLButtonElement>("stitch-run");
stitchRun.addEventListener("click", startStitch);
$("selection-clear").addEventListener("click", () => grid.clearMarks());
const selectionTrash = $<HTMLButtonElement>("selection-trash");
selectionTrash.innerHTML = `${icons.trash}<span>Trash</span><kbd>⌘⌫</kbd>`;
selectionTrash.addEventListener("click", () => trashTargets());
listen<{ id: number; progress: number }>("job-progress", (e) => jobs.progress(e.payload.id, e.payload.progress));
listen<{ id: number; queued: boolean }>("job-queued", (e) => jobs.queued(e.payload.id, e.payload.queued));

let reading = "";
listen<{ path: string; done: number; total: number }>("scan-progress", ({ payload }) => {
  if (payload.path !== reading) return;
  $("folder-count").textContent = `Reading ${payload.done.toLocaleString()} of ${payload.total.toLocaleString()}…`;
  setLoading(payload.done / Math.max(1, payload.total));
});

function setSidebar(open: boolean) {
  sidebar.hidden = !open;
  prefs.set("sidebar", open);
  sidebarButton.setAttribute("aria-pressed", String(open));
  sidebarButton.dataset.tip = open ? "Hide folders" : "Show folders";
  sidebarButton.dataset.key = "⌥⌘S";
  menuBar.sync();
}

function sortFoldersShown() {
  return sortFolders.isOpen && !viewer.infoOpen;
}

function toggleSortFolders() {
  const open = !sortFoldersShown();
  if (viewer.infoOpen) viewer.toggleInfo();
  sortFolders.toggle(open);
}

function syncPanels() {
  const open = sortFoldersShown();
  sortFoldersButton.dataset.tip = open ? "Hide sort folders" : "Show sort folders";
  sortFoldersButton.setAttribute("aria-pressed", String(open));
  menuBar.sync();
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

function showCount() {
  $("folder-count").textContent = countLabel(state.all);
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
  const raws = items.filter((i) => isRaw(i.path)).length;
  extractButton.hidden = !raws;
  const extractLabel = `Extract ${raws.toLocaleString()} JPEG${raws === 1 ? "" : "s"}`;
  if (extractButton.getAttribute("aria-label") !== extractLabel) {
    extractButton.innerHTML = `${icons.extract}<span>Extract</span>`;
    extractButton.setAttribute("aria-label", extractLabel);
  }
  state.sections = sections;
  menuBar.sync();

  const selected = selectedPath ? state.visible.findIndex((i) => i.path === selectedPath) : -1;
  grid.setItems(state.visible, selected, sections, keepScroll);

  if (!state.folder) return;
  if (reading) {
    showMessage(null);
  } else if (!state.all.length) {
    showMessage("This folder has no photos or videos.", state.recursive
      ? { label: "Open", run: chooseFolder }
      : { label: "Include subfolders", run: () => setRecursive(true) });
  } else if (!state.visible.length) {
    showMessage(query ? `Nothing named “${state.query.trim()}”.` : "Nothing of this type here.", {
      label: "Show all",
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
  const selected = state.visible[grid.selected]?.path;
  if (state.folder && folder !== state.folder && !fromHistory) {
    history.push({ folder: state.folder, selected });
  }
  const keep = focusPath ?? (folder === state.folder ? selected : undefined);
  backButton.hidden = false;
  backButton.disabled = !history.length;
  backButton.dataset.tip = history.length ? `Back to ${baseName(history[history.length - 1].folder)}` : "";
  if (viewer.isOpen) viewer.close();
  const loadId = ++state.loadId;
  state.folder = folder;
  app.classList.add("has-folder");
  $("empty").hidden = true;
  $("controls").hidden = false;
  sidebarButton.hidden = false;
  sortFoldersButton.hidden = false;
  $("folder-name").textContent = baseName(folder);
  $("folder-name").dataset.tip = folder;
  $("folder-count").textContent = "Reading folder…";
  getCurrentWindow().setTitle(baseName(folder));
  tree.show(folder);
  rememberRecent(tree.root);

  reading = folder;
  state.all = [];
  refresh();
  const loading = startLoading();
  try {
    const items = await scanFolder(folder, state.recursive);
    if (loadId !== state.loadId) return;
    reading = "";
    state.all = items;
    showCount();
    refresh(keep);
    if (focusPath && openFocused && grid.selected >= 0) viewer.open(state.visible, grid.selected);
    else if (focusIsFree(folder)) scroller.focus({ preventScroll: true });
  } catch (error) {
    if (loadId !== state.loadId) return;
    reading = "";
    state.all = [];
    refresh();
    $("folder-count").textContent = "";
    showMessage(`Couldn’t open this folder: ${error}`, { label: "Open", run: chooseFolder });
  } finally {
    endLoading(loading);
  }
}

function focusIsFree(folder: string) {
  const active = document.activeElement;
  return !active || active === document.body || scroller.contains(active) || tree.isFocusedOn(folder);
}

function openRoot(target: string) {
  tree.show(normalizePath(target), true);
  return loadFolder(target);
}

function focusFolder(folder: string) {
  if (folder !== state.folder) return void openRoot(folder);
  tree.show(folder, true);
  rememberRecent(tree.root);
}

async function openPath(target: string) {
  const path = normalizePath(target);
  if (await isDir(path)) return openRoot(path);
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
  if (typeof picked === "string") openRoot(picked);
}

interface Moved {
  item: MediaItem;
  from: string;
  created: string | null;
}

interface Undo {
  moves: Moved[];
  message: string;
  folder?: { from: string; to: string };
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

function queueHere(op: () => Promise<unknown>) {
  const loadId = state.loadId;
  return queue(async () => {
    if (loadId === state.loadId) await op();
  });
}

function remember(entry: Undo) {
  undoStack.push(entry);
  if (undoStack.length > UNDO_LIMIT) undoStack.shift();
}

function targets() {
  if (!viewer.isOpen && grid.marked.length) return [...grid.marked];
  const path = state.visible[grid.selected]?.path;
  return path ? [path] : [];
}

function itemsAt(paths: string[]) {
  const byPath = new Map(state.visible.map((i) => [i.path, i]));
  return paths.map((p) => byPath.get(p)).filter((i): i is MediaItem => Boolean(i));
}

function named(items: MediaItem[]) {
  return items.length === 1 ? `“${items[0].name}”` : countLabel(items);
}

function report(done: string, failed: string[], verb: string) {
  if (!failed.length) return toast(done);
  const reason = failed.length === 1 ? failed[0] : `${failed.length} files failed, first: ${failed[0]}`;
  toast(done ? `${done} · ${reason}` : `Couldn’t ${verb}: ${reason}`);
}

function trashTargets() {
  if (targets().length) queueHere(() => trash(targets()));
}

async function trash(paths: string[]) {
  const items = itemsAt(paths);
  if (!items.length) return;
  const finish = startWork(items.map((i) => i.path));
  const progress = trackProgress(items.length, (done) => `Moving ${named(items)} to the Trash…${counted(done, items.length)}`);
  const removed: MediaItem[] = [];
  const moves: Moved[] = [];
  const failed: string[] = [];
  for (const item of items) {
    try {
      const trashed = await moveToTrash(item.path);
      removed.push(item);
      if (trashed) moves.push({ item, from: trashed, created: null });
    } catch (error) {
      failed.push(`“${item.name}”: ${error}`);
    }
    progress.step();
  }
  progress.end();
  finish();
  settle(new Map(removed.map((i) => [i.path, null])));
  if (moves.length) remember({ moves, message: `Put back ${named(moves.map((m) => m.item))}` });
  const done = removed.length ? `Moved ${named(removed)} to the Trash${moves.length ? " · ⌘Z to undo" : ""}` : "";
  report(done, failed, "move to the Trash");
  await tidyPiles(removed.map((i) => parentDir(i.path)));
}

function sortInto(slot: number) {
  if (!targets().length) return;
  sortFolders.flash(slot);
  queueHere(() => sortPaths(targets(), slot));
}

async function sortPaths(paths: string[], slot: number) {
  const name = sortFolders.name(slot);
  if (name) await moveInto(paths, `${state.folder}/${name}`, name);
}

const PILE_KEYS: Record<string, Pile | undefined> = { g: "keep", r: "delete" };

function pileTargets(pile: Pile) {
  if (targets().length) queueHere(() => moveToPile(targets(), pile));
}

function inPile(paths: string[], pile: Pile) {
  const items = itemsAt(paths);
  return items.length > 0 && items.every((i) => pileOf(parentDir(i.path)) === pile);
}

function pileLabel(paths: string[], pile: Pile) {
  return `${inPile(paths, pile) ? "Move Out of" : "Move to"} ${PILES[pile]}`;
}

async function moveToPile(paths: string[], pile: Pile) {
  const back = inPile(paths, pile);
  const homes = new Set(itemsAt(paths).map((i) => baseName(homeOf(i.path))));
  const name = !back ? PILES[pile] : homes.size === 1 ? [...homes][0] : "their folders";
  await tidyPiles(await moveEach(paths, (item) => (back ? homeOf(item.path) : pileFolder(item.path, pile)), name));
}

async function tidyPiles(folders: string[]) {
  const piles = [...new Set(folders.filter((folder) => pileOf(folder)))];
  const emptied = await Promise.all(
    piles.map(async (folder) => ((await removeEmptyFolder(folder).catch(() => false)) ? folder : "")),
  );
  const removed = emptied.filter(Boolean);
  if (!removed.length) return;
  for (let i = history.length - 1; i >= 0; i--) {
    if (removed.some((folder) => isWithin(history[i].folder, folder))) history.splice(i, 1);
  }
  backButton.disabled = !history.length;
  backButton.dataset.tip = history.length ? `Back to ${baseName(history[history.length - 1].folder)}` : "";
  const gone = removed.find((folder) => isWithin(state.folder, folder));
  if (gone) loadFolder(parentDir(gone), undefined, true, true);
}

function moveInto(paths: string[], folder: string, name = baseName(folder)) {
  return moveEach(paths, () => folder, name);
}

async function moveEach(paths: string[], folderOf: (item: MediaItem) => string, name: string) {
  const picked = itemsAt(paths);
  const items = picked.filter((i) => parentDir(i.path) !== folderOf(i));
  if (!items.length) {
    if (picked.length) toast(`${picked.length === 1 ? `“${picked[0].name}” is` : "They’re"} already in ${name}`);
    return [];
  }
  const finish = startWork(items.map((i) => i.path));
  const progress = trackProgress(items.length, (done) => `Moving ${named(items)} to ${name}…${counted(done, items.length)}`);
  const moves: Moved[] = [];
  const failed: string[] = [];
  for (const item of items) {
    try {
      const moved = await moveToFolder(item.path, folderOf(item));
      moves.push({ item, from: moved.path, created: moved.created });
    } catch (error) {
      failed.push(`“${item.name}”: ${error}`);
    }
    progress.step();
  }
  progress.end();
  finish();
  settle(
    new Map(
      moves.map(({ item, from }) => [item.path, inView(from) ? { ...item, path: from, name: baseName(from) } : null]),
    ),
  );
  const movedItems = moves.map((m) => m.item);
  if (moves.length) remember({ moves, message: `Moved ${named(movedItems)} back` });
  report(moves.length ? `Moved ${named(movedItems)} to ${name} · ⌘Z to undo` : "", failed, `move to ${name}`);
  return moves.map((m) => parentDir(m.item.path));
}

function undo() {
  queue(async () => {
    const entry = undoStack.pop();
    if (!entry) return toast("Nothing to undo");
    if (entry.folder) return putFolderBack(entry.folder, entry.message);
    const restored: Moved[] = [];
    const failed: string[] = [];
    const total = entry.moves.length;
    const progress = trackProgress(total, (done) => `Putting back ${named(entry.moves.map((m) => m.item))}…${counted(done, total)}`);
    for (const move of [...entry.moves].reverse()) {
      try {
        await moveBack(move.from, move.item.path, move.created);
        restored.unshift(move);
      } catch (error) {
        failed.push(String(error));
      }
      progress.step();
    }
    progress.end();
    if (restored.length) putBack(restored);
    const done = !failed.length
      ? entry.message
      : restored.length
        ? `Put back ${named(restored.map((m) => m.item))}`
        : "";
    report(done, failed, "undo");
  });
}

async function trashFolder(folder: string) {
  const name = baseName(folder);
  let trashed: string | null;
  try {
    trashed = await moveToTrash(folder);
  } catch (error) {
    return toast(`Couldn’t move “${name}” to the Trash: ${error}`);
  }
  if (trashed) remember({ moves: [], message: `Put back “${name}”`, folder: { from: trashed, to: folder } });
  toast(`Moved “${name}” to the Trash${trashed ? " · ⌘Z to undo" : ""}`);
  if (isWithin(state.folder, folder)) loadFolder(parentDir(folder), undefined, true, true);
  else if (state.recursive && isWithin(folder, state.folder)) rescan();
}

async function putFolderBack(folder: { from: string; to: string }, message: string) {
  try {
    await moveBack(folder.from, folder.to, null);
  } catch (error) {
    return toast(`Couldn’t undo: ${error}`);
  }
  toast(message);
  if (state.recursive && isWithin(folder.to, state.folder)) rescan();
}

function folderMoved(from: string, to: string) {
  const moved = (path: string) => rebase(path, from, to);
  for (const entry of history) {
    entry.folder = moved(entry.folder);
    entry.selected &&= moved(entry.selected);
  }
  for (const entry of undoStack) {
    entry.moves = entry.moves.map((move) => ({
      item: { ...move.item, path: moved(move.item.path) },
      from: moved(move.from),
      created: move.created && moved(move.created),
    }));
    if (entry.folder) entry.folder.to = moved(entry.folder.to);
  }
  prefs.set("recent", prefs.get<string[]>("recent", []).map(moved));
  const selected = state.visible[grid.selected]?.path;
  if (moved(state.folder) !== state.folder) loadFolder(moved(state.folder), selected && moved(selected), false, true);
  else if (state.recursive && from.startsWith(`${state.folder}/`)) rescan();
}

function putBack(moves: Moved[]) {
  for (const { item, from } of moves) grid.rename(from, item.path);
  const gone = new Set(moves.flatMap(({ item, from }) => [from, item.path]));
  const shown = moves.map((m) => m.item).filter((i) => inView(i.path));
  state.all = [...state.all.filter((i) => !gone.has(i.path)), ...shown];
  showCount();
  refresh(shown[0]?.path, true);
  if (shown.length > 1 && !viewer.isOpen) grid.setMarks(shown.map((i) => i.path));
  if (viewer.isOpen) {
    if (state.visible.length) viewer.update(state.visible, Math.max(0, grid.selected));
    else viewer.close();
  }
}

const formats = new Map<string, Promise<string>>();
let stitchToken = 0;

function markedItems() {
  return itemsAt(grid.marked);
}

function sortHint() {
  return Array.from({ length: SLOTS }, (_, i) => sortFolders.name(i + 1))
    .map((name, i) => (name ? `${i + 1} ${name}` : ""))
    .filter(Boolean);
}

function renderSelection() {
  const items = markedItems();
  menuBar.sync();
  const bar = $("selection-bar");
  bar.hidden = !items.length;
  document.body.classList.toggle("selecting", items.length > 0);
  const token = ++stitchToken;
  if (!items.length) return;
  const videos = items.every((i) => i.kind === "video");
  $("selection-count").textContent = items.length.toLocaleString();
  $("selection-title").textContent = `${countLabel(items)} selected`;
  stitchRun.hidden = !videos;
  const detail = $("selection-detail");
  if (!videos) return void (detail.textContent = sortHint().join(" · "));
  const key = items[0];
  stitchRun.disabled = items.length < 2;
  stitchRun.innerHTML = `${icons.stitch}<span>Stitch</span><kbd>⌘J</kbd>`;
  stitchRun.dataset.tip = "Stitch in the key video’s format, in selection order";
  if (items.length < 2) return void (detail.textContent = ["⌘-click more videos to stitch", ...sortHint()].join(" · "));
  detail.textContent = `Key: ${key.name} · reading format…`;
  if (!formats.has(key.path)) formats.set(key.path, videoFormat(key.path).catch((e) => String(e)));
  formats.get(key.path)!.then((text) => {
    if (token === stitchToken) detail.textContent = `Key: ${key.name} · ${text}`;
  });
}

function startStitch() {
  const items = markedItems();
  if (items.length < 2 || items.some((i) => i.kind !== "video")) return;
  const key = items[0];
  const folder = tree.output || null;
  const job = jobs.add(`${stemOf(key.name)} stitched`, `${items.length} videos · ${baseName(folder ?? parentDir(key.path))}`);
  grid.clearMarks();
  toast(`Stitching ${items.length} videos…`);
  track(job, stitchVideos(job.id, items.map((i) => i.path), folder).then((output) => ({ outputs: [output], failures: [] })), "stitch");
}

const EDIT_LABELS: Record<EditMode, { title: string; detail: string; doing: string }> = {
  keep: { title: "edit", detail: "merged", doing: "Merging" },
  remove: { title: "cut", detail: "removed", doing: "Cutting" },
  clips: { title: "clips", detail: "as clips", doing: "Saving" },
  slowmo: { title: "slowmo", detail: "slowed", doing: "Slowing" },
};

const activeJobs = new Set<string>();

async function clipWhole(item: MediaItem) {
  const finish = startWork([item.path]);
  let moved;
  try {
    moved = await moveAsClip(item.path, tree.output || null);
  } catch (error) {
    return toast(`Couldn’t clip: ${error}`);
  } finally {
    finish();
  }
  if (moved.path === item.path) return toast(`“${item.name}” is already a clip`);
  const name = baseName(moved.path);
  const folder = parentDir(moved.path);
  settle(new Map([[item.path, inView(moved.path) ? { ...item, path: moved.path, name } : null]]));
  remember({ moves: [{ item, from: moved.path, created: moved.created }], message: `Moved “${item.name}” back` });
  toast(`${folder === parentDir(item.path) ? `Renamed to “${name}”` : `Moved “${name}” to ${baseName(folder)}`} · ⌘Z to undo`);
}

function startEdit(item: MediaItem, sections: EditSection[], mode: EditMode) {
  if (mode === "clips" && !sections.length) return void queueHere(() => clipWhole(item));
  const folder = tree.output || null;
  const signature = JSON.stringify([item.path, mode, sections, folder]);
  if (activeJobs.has(signature)) return toast("That export is already running");
  activeJobs.add(signature);
  const label = EDIT_LABELS[mode];
  const count = sections.length ? `${sections.length} section${sections.length === 1 ? "" : "s"}` : "whole video";
  const job = jobs.add(`${stemOf(item.name)} ${label.title}`, `${count} ${label.detail} · ${baseName(folder ?? parentDir(item.path))}`);
  toast(`${label.doing} ${count}…`);
  track(job, editVideo(job.id, item.path, sections, mode, folder).finally(() => activeJobs.delete(signature)), "export");
}

function track(job: Job, work: Promise<Edited>, verb: string) {
  work.then(
    ({ outputs, failures }) => {
      jobs.finish(job, outputs[0]);
      const done = outputs.length === 1 ? `Created “${baseName(outputs[0])}”` : `Saved ${outputs.length} clips`;
      report(inView(outputs[0]) ? done : `${done} in ${baseName(parentDir(outputs[0]))}`, failures, verb);
      if (outputs.some(inView)) rescan();
    },
    (error) => failJob(job, error, verb),
  );
}

function failJob(job: Job, error: unknown, verb: string) {
  if (String(error) === JOB_CANCELLED) return jobs.cancelled(job);
  jobs.fail(job, String(error));
  toast(`Couldn’t ${verb}: ${error}`);
}

function startExtract() {
  const raws = state.visible.filter((i) => isRaw(i.path));
  if (!raws.length) return;
  const signature = `extract:${state.folder}:${state.recursive}`;
  if (activeJobs.has(signature)) return toast("Already extracting JPEGs from this folder");
  activeJobs.add(signature);
  const count = `${raws.length} RAW photo${raws.length === 1 ? "" : "s"}`;
  const job = jobs.add("Extract JPEGs", `${count} · ${baseName(state.folder)}`);
  toast(`Extracting JPEGs from ${count}…`);
  extractJpegs(job.id, raws.map((i) => i.path))
    .finally(() => activeJobs.delete(signature))
    .then(
      (result) => {
        jobs.finish(job, result.folder);
        const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
        const notes = [
          result.skipped ? `${result.skipped} already there` : "",
          result.failed ? `${result.failed} failed` : "",
        ].filter(Boolean);
        toast(`Saved ${plural(result.written, "JPEG")} to “${baseName(result.folder)}”${notes.length ? ` · ${notes.join(" · ")}` : ""}`);
        if (state.recursive) rescan();
      },
      (error) => failJob(job, error, "extract JPEGs"),
    );
}

function stemOf(name: string) {
  return name.replace(/\.[^.]+$/, "");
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
    const loading = startLoading();
    const items = await scanFolder(state.folder, state.recursive)
      .catch(() => null)
      .finally(() => endLoading(loading));
    if (!items || loadId !== state.loadId) return;
    if (viewer.isOpen) return void (rescanPending = true);
    state.all = items;
    showCount();
    refresh(undefined, true);
  });
}

async function showJobOutput(job: Job) {
  if (!job.output) return;
  if (await isDir(job.output)) return loadFolder(job.output);
  if (!inView(job.output)) return loadFolder(parentDir(job.output), job.output, false);
  jobs.toggle(false);
  if (viewer.isOpen) viewer.close();
  await fileOps;
  const index = state.visible.findIndex((i) => i.path === job.output);
  if (index >= 0) grid.select(index);
  else toast("It’s hidden by the current filter");
}

function settle(changes: Map<string, MediaItem | null>) {
  if (!changes.size) return;
  const index = grid.selected;
  const stays = (i: MediaItem) => !changes.has(i.path);
  let next: MediaItem | undefined = state.visible[index];
  if (next && !stays(next)) {
    next = state.visible.slice(index + 1).find(stays) ?? state.visible.slice(0, index).reverse().find(stays);
  }
  for (const [path, replacement] of changes) if (replacement) grid.rename(path, replacement.path);
  state.all = state.all.flatMap((i) => {
    if (!changes.has(i.path)) return [i];
    const replacement = changes.get(i.path);
    return replacement ? [replacement] : [];
  });
  showCount();
  refresh(next?.path, true);
  if (viewer.isOpen) viewer.update(state.visible, Math.max(0, grid.selected));
}

function setFilter(filter: Filter) {
  state.filter = filter;
  document.querySelectorAll<HTMLButtonElement>("[data-filter]").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.filter === filter));
  });
  refresh();
}

function setRecursive(recursive: boolean) {
  state.recursive = recursive;
  prefs.set("recursive", recursive);
  subfoldersButton.setAttribute("aria-checked", String(recursive));
  menuBar.sync();
  if (state.folder) loadFolder(state.folder);
}

function setGroup(group: boolean) {
  state.group = group;
  prefs.set("group", group);
  refresh();
}

function setSort(sort: Sort) {
  state.sort = sort;
  prefs.set("sort", sort);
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
  menuBar.sync();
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
      button.onclick = () => openRoot(folder);
      li.append(button);
      return li;
    }),
  );
}

const INDICATOR_DELAY = 300;
const toastEl = $("toast");
const toastText = $("toast-text");
const toastBar = $("toast-bar");
let toastTimer = 0;

function toast(text: string) {
  setToast(text);
  toastTimer = window.setTimeout(() => toastEl.classList.remove("visible"), 2800);
}

function setToast(text: string, progress?: number | null) {
  clearTimeout(toastTimer);
  toastText.textContent = text;
  toastBar.hidden = progress === undefined;
  toastBar.classList.toggle("indeterminate", progress === null);
  if (typeof progress === "number") toastBar.style.setProperty("--progress", String(progress));
  toastEl.classList.add("visible");
}

function trackProgress(total: number, label: (done: number) => string) {
  let done = 0;
  let shown = false;
  const render = () => setToast(label(done), total > 1 ? done / total : null);
  const timer = window.setTimeout(() => {
    shown = true;
    render();
  }, INDICATOR_DELAY);
  return {
    step() {
      done++;
      if (shown) render();
    },
    end() {
      clearTimeout(timer);
      if (shown) toastEl.classList.remove("visible");
    },
  };
}

function counted(done: number, total: number) {
  return total > 1 ? ` ${done.toLocaleString()} of ${total.toLocaleString()}` : "";
}

const loadingLine = $("loading-line");
let loadingToken = 0;
let loadingTimer = 0;

function startLoading() {
  const token = ++loadingToken;
  clearTimeout(loadingTimer);
  loadingLine.classList.add("indeterminate");
  loadingLine.style.setProperty("--progress", "0");
  loadingTimer = window.setTimeout(() => (loadingLine.hidden = false), INDICATOR_DELAY);
  return token;
}

function setLoading(fraction: number) {
  loadingLine.classList.remove("indeterminate");
  loadingLine.style.setProperty("--progress", String(fraction));
}

function endLoading(token: number) {
  if (token !== loadingToken) return;
  clearTimeout(loadingTimer);
  loadingLine.hidden = true;
}

function startWork(paths: string[]) {
  const working = new Set(paths);
  if (grid.marked.some((p) => working.has(p))) grid.setMarks(grid.marked.filter((p) => !working.has(p)));
  grid.setPending(paths, true);
  return () => grid.setPending(paths, false);
}

$("open-empty").addEventListener("click", chooseFolder);
$("sort").addEventListener("click", () => menuBar.popup($("sort")));
sizeInput.addEventListener("input", () => setRowHeight(Number(sizeInput.value)));
sizeInput.addEventListener("pointerup", () => scroller.focus({ preventScroll: true }));
document.querySelectorAll<HTMLButtonElement>("[data-filter]").forEach((b) => {
  b.addEventListener("click", () => setFilter(b.dataset.filter as Filter));
});

function focusSearch() {
  searchInput.focus();
  searchInput.select();
}

let searchTimer = 0;
searchInput.addEventListener("input", () => {
  clearTimeout(searchTimer);
  searchTimer = window.setTimeout(() => {
    state.query = searchInput.value;
    refresh();
  }, 90);
});

window.addEventListener("keydown", (e) => {
  const mod = e.metaKey || e.ctrlKey;
  const target = e.target as HTMLElement;
  const typing = target instanceof HTMLInputElement || target instanceof HTMLSelectElement;
  if (help.handleKey(e, typing)) return;
  if (mod && (e.key === "[" || (e.key === "ArrowLeft" && !typing))) {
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
  if ((e.key === "Enter" || e.key === " ") && target instanceof HTMLButtonElement) return;
  if (target instanceof HTMLInputElement && target.type === "range") return;
  if (mod && !e.shiftKey && keyOf(e) === "z" && !typing) {
    e.preventDefault();
    if (!e.repeat) undo();
    return;
  }
  const slot = Number(e.key);
  if (!typing && !mod && !e.altKey && slot >= 1 && slot <= SLOTS && sortFolders.name(slot)) {
    e.preventDefault();
    if (!e.repeat && !sidebar.contains(target)) sortInto(slot);
    return;
  }
  const pile = e.key.length === 1 ? PILE_KEYS[keyOf(e)] : undefined;
  if (pile && !typing && !mod && !e.altKey && !e.shiftKey) {
    e.preventDefault();
    if (!e.repeat && !sidebar.contains(target)) pileTargets(pile);
    return;
  }
  if (e.key === "Escape" && jobs.isOpen && !typing) {
    e.preventDefault();
    return jobs.toggle(false);
  }
  if (viewer.isOpen) return viewer.handleKey(e);

  if (mod && keyOf(e) === "f") {
    e.preventDefault();
    return focusSearch();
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
  const move = moves[moveKeyOf(e)];
  if (move) grid.move(move, e.shiftKey);
  else if ((e.key === "Enter" || e.key === " ") && grid.selected >= 0) viewer.open(state.visible, grid.selected);
  else if (e.key === "PageDown") grid.page(1);
  else if (e.key === "PageUp") grid.page(-1);
  else if (e.key === "Home" && state.visible.length) grid.jump(0, e.shiftKey);
  else if (e.key === "End" && state.visible.length) grid.jump(state.visible.length - 1, e.shiftKey);
  else if (mod && keyOf(e) === "a") grid.selectAll();
  else if (mod && (e.key === "=" || e.key === "+")) setRowHeight(state.rowHeight + 40);
  else if (mod && e.key === "-") setRowHeight(state.rowHeight - 40);
  else if (mod && e.key === "Backspace") {
    if (!e.repeat) trashTargets();
  } else if (e.key === "Escape" && grid.marked.length) grid.clearMarks();
  else if (e.key === "Escape" && state.query) {
    searchInput.value = state.query = "";
    refresh();
  } else return;
  e.preventDefault();
});

window.addEventListener("contextmenu", (e) => {
  const editable = e.target instanceof HTMLInputElement && e.target.type !== "range";
  if (!editable) e.preventDefault();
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

function zoom(direction: 1 | -1) {
  if (viewer.isOpen) viewer.zoomBy(direction > 0 ? 1.25 : 0.8);
  else setRowHeight(state.rowHeight + direction * 40);
}

function stitchable() {
  const items = markedItems();
  return !viewer.isOpen && items.length > 1 && items.every((i) => i.kind === "video");
}

async function installMenus() {
  const hasFolder = () => Boolean(state.folder);
  const hasTargets = () => targets().length > 0;
  const inGrid = () => hasFolder() && !viewer.isOpen;
  const inViewer = () => viewer.isOpen;
  const sortBy = (text: string, sort: Sort) => ({
    text,
    run: () => setSort(sort),
    enabled: inGrid,
    checked: () => state.sort === sort,
  });
  const show = (text: string, filter: Filter) => ({
    text,
    run: () => setFilter(filter),
    enabled: inGrid,
    checked: () => state.filter === filter,
  });
  const c = commands({
    open: { text: "Open…", keys: "Cmd+O", run: chooseFolder },
    newFolder: {
      text: "New Folder",
      keys: "Shift+Cmd+N",
      run: () => {
        setSidebar(true);
        tree.create(state.folder);
      },
      enabled: inGrid,
    },
    reveal: { text: "Show in Finder", keys: "Alt+Cmd+R", run: () => revealItemInDir(targets()), enabled: hasTargets },
    extract: { text: "Extract JPEGs", run: startExtract, enabled: () => inGrid() && !extractButton.hidden },
    stitch: { text: "Stitch Videos", keys: "Cmd+J", run: startStitch, enabled: stitchable },
    keep: { text: "Move to Keep", label: () => pileLabel(targets(), "keep"), run: outsideText(() => pileTargets("keep")), enabled: hasTargets },
    discard: { text: "Move to Delete", label: () => pileLabel(targets(), "delete"), run: outsideText(() => pileTargets("delete")), enabled: hasTargets },
    trash: { text: "Move to Trash", keys: "Cmd+Backspace", run: outsideText(trashTargets), enabled: hasTargets },
    undo: { text: "Undo", keys: "Cmd+Z", run: orInText("undo", undo) },
    selectAll: { text: "Select All", keys: "Cmd+A", run: orInText("selectAll", () => inGrid() && grid.selectAll()) },
    filter: { text: "Filter", keys: "Cmd+F", run: focusSearch, enabled: inGrid },
    byName: sortBy("Name", "name"),
    byNewest: sortBy("Newest First", "newest"),
    byOldest: sortBy("Oldest First", "oldest"),
    byLargest: sortBy("Largest First", "largest"),
    recursive: {
      text: "Include Subfolders",
      run: () => setRecursive(!state.recursive),
      enabled: inGrid,
      checked: () => state.recursive,
    },
    group: {
      text: "Group by Folder",
      run: () => setGroup(!state.group),
      enabled: () => inGrid() && state.recursive,
      checked: () => state.group,
    },
    zoomIn: { text: "Zoom In", keys: "Cmd+NumpadAdd", run: () => zoom(1), enabled: hasFolder },
    zoomOut: { text: "Zoom Out", keys: "Cmd+-", run: () => zoom(-1), enabled: hasFolder },
    folders: {
      text: "Folders",
      keys: "Alt+Cmd+S",
      run: () => setSidebar(sidebar.hidden === true),
      enabled: hasFolder,
      checked: () => !sidebar.hidden,
    },
    sortFolders: { text: "Sort Folders", run: toggleSortFolders, enabled: hasFolder, checked: sortFoldersShown },
    info: {
      text: "Info",
      keys: "Cmd+I",
      run: () => viewer.toggleInfo(),
      enabled: inViewer,
      checked: () => viewer.infoOpen,
    },
    slideshow: {
      text: "Slideshow",
      run: () => viewer.toggleSlideshow(),
      enabled: inViewer,
      checked: () => viewer.playing,
    },
    back: { text: "Back", keys: "Cmd+Left", run: outsideText(goBack), enabled: () => history.length > 0 },
    parent: { text: "Enclosing Folder", keys: "Cmd+Up", run: outsideText(goUp), enabled: hasFolder },
    shortcuts: { text: "Shortcuts", run: () => help.open() },
  });
  const backdrops = BACKGROUNDS.map((name, i) => ({
    text: name[0].toUpperCase() + name.slice(1),
    run: () => viewer.setBackdrop(i),
    checked: () => viewer.backdrop === i,
  }));
  const sorts = [c.byName, c.byNewest, c.byOldest, c.byLargest];

  const windowMenu = await menuBar.submenu("Window", [
    { item: "Minimize" },
    { item: "Maximize", text: "Zoom" },
    null,
    { item: "BringAllToFront" },
  ]);
  const helpMenu = await menuBar.submenu("Help", [c.shortcuts]);
  const menus = [
    await menuBar.submenu("Looky", [
      { item: { About: { name: "Looky", credits: FFMPEG_CREDIT } }, text: "About Looky" },
      null,
      { item: "Services" },
      null,
      { item: "Hide", text: "Hide Looky" },
      { item: "HideOthers" },
      { item: "ShowAll" },
      null,
      { item: "Quit", text: "Quit Looky" },
    ]),
    await menuBar.submenu("File", [
      c.open,
      await menuBar.recentSubmenu(),
      c.newFolder,
      null,
      c.reveal,
      c.extract,
      c.stitch,
      null,
      c.keep,
      c.discard,
      c.trash,
      null,
      { item: "CloseWindow" },
    ]),
    await menuBar.submenu("Edit", [
      c.undo,
      { item: "Redo" },
      null,
      { item: "Cut" },
      { item: "Copy" },
      { item: "Paste" },
      c.selectAll,
      null,
      c.filter,
    ]),
    await menuBar.submenu("View", [
      await menuBar.submenu("Show", [show("All", "all"), show("Photos", "image"), show("Videos", "video")]),
      await menuBar.submenu("Sort By", sorts),
      c.recursive,
      c.group,
      null,
      c.zoomIn,
      c.zoomOut,
      null,
      c.folders,
      c.sortFolders,
      c.info,
      null,
      await menuBar.submenu("Backdrop", backdrops),
      c.slideshow,
      null,
      { item: "Fullscreen" },
    ]),
    await menuBar.submenu("Go", [c.back, c.parent]),
    windowMenu,
    helpMenu,
  ];
  await menuBar.install(menus, [...sorts, null, c.group]);
  await windowMenu.setAsWindowsMenuForNSApp();
  await helpMenu.setAsHelpMenuForNSApp();
}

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
installMenus();
renderRecent();
syncFullscreen();
consumeOpenPath();
