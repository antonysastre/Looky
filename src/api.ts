import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export type Kind = "image" | "video";

export interface MediaItem {
  path: string;
  name: string;
  kind: Kind;
  size: number;
  modified: number;
  width: number;
  height: number;
  fps: number;
  approx?: boolean;
}

export const LOSSLESS_SLOW_FPS = 47;

export function fpsLabel(item: MediaItem) {
  return item.fps > 0 ? `${Math.round(item.fps)} fps` : "";
}

export function nameTags(item: MediaItem) {
  const tags = new Set<string>();
  let name = item.name;
  for (let match = /^(clip|slowmo)_/.exec(name); match; match = /^(clip|slowmo)_/.exec(name)) {
    tags.add(match[1]);
    name = name.slice(match[0].length);
  }
  return [...tags];
}

export const TAG_RING = `<span class="tag-ring" aria-hidden="true"></span>`;

export interface ExifField {
  label: string;
  value: string;
}

export const scanFolder = (path: string, recursive: boolean) =>
  invoke<MediaItem[]>("scan_folder", { path, recursive });

export const readExif = (path: string) => invoke<ExifField[]>("exif", { path });

export const moveToTrash = (path: string) => invoke<string | null>("move_to_trash", { path });

export const moveBack = (from: string, to: string, created: string | null) =>
  invoke<void>("move_back", { from, to, created });

export const moveToFolder = (path: string, folder: string) =>
  invoke<{ path: string; created: string | null }>("move_to_folder", { path, folder });

export const moveAsClip = (path: string, folder: string | null) =>
  invoke<{ path: string; created: string | null }>("move_as_clip", { path, folder });

export const stitchVideos = (id: number, paths: string[], folder: string | null) =>
  invoke<string>("stitch_videos", { id, paths, folder });

export const cancelJob = (id: number) => invoke<void>("cancel_job", { id });

export type EditMode = "remove" | "clips" | "slowmo";

export interface Section {
  start: number;
  end: number;
}

export interface Edited {
  outputs: string[];
  failures: string[];
}

export const editVideo = (id: number, path: string, sections: Section[], mode: EditMode, merge: boolean, folder: string | null) =>
  invoke<Edited>("edit_video", { id, path, sections, mode, merge, folder });

export const JOB_CANCELLED = "Cancelled";

export const videoFormat = (path: string) => invoke<string>("video_format", { path });

export const isDir = (path: string) => invoke<boolean>("is_dir", { path });

export interface Folder {
  path: string;
  name: string;
  count: number;
  hasFolders: boolean;
}

export interface Listing {
  count: number;
  folders: Folder[];
}

export const listFolders = (path: string) => invoke<Listing>("list_folders", { path });

export const watchFolders = (path: string) => invoke<void>("watch_folders", { path });

export const createFolder = (parent: string) => invoke<string>("create_folder", { parent });

export const removeEmptyFolder = (path: string) => invoke<boolean>("remove_empty_folder", { path });

export const renameFolder = (path: string, name: string) => invoke<string>("rename_folder", { path, name });

export const takeOpenPath = () => invoke<string | null>("take_open_path");

export const thumbUrl = (item: MediaItem) => `${convertFileSrc(item.path, "thumb")}?v=${item.modified}`;

export const isRaw = (path: string) => /\.(nef|dng)$/i.test(path);

export interface Extracted {
  folder: string;
  written: number;
  skipped: number;
  failed: number;
}

export const extractJpegs = (id: number, paths: string[]) =>
  invoke<Extracted>("extract_jpegs", { id, paths });

export const mediaUrl = (path: string) => convertFileSrc(path, "media");

export const imageUrl = (item: MediaItem) =>
  `${isRaw(item.path) ? convertFileSrc(item.path, "preview") : mediaUrl(item.path)}?v=${item.modified}`;

export const aspectOf = (item: MediaItem) =>
  item.width > 0 && item.height > 0 ? item.width / item.height : item.kind === "video" ? 16 / 9 : 1;

export function formatBytes(bytes: number) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return `${value.toFixed(unit === 0 || value >= 100 ? 0 : 1)} ${units[unit]}`;
}

const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

export const formatDate = (ms: number) => dateFormat.format(new Date(ms));

export function formatTime(seconds: number) {
  const tenths = Math.max(0, Math.round(seconds * 10));
  const minutes = Math.floor(tenths / 600);
  const rest = ((tenths % 600) / 10).toFixed(1).padStart(4, "0");
  return `${minutes}:${rest}`;
}

export const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

export function keyOf(e: KeyboardEvent) {
  if (/^[a-zA-Z]$/.test(e.key)) return e.key.toLowerCase();
  if (e.key.length === 1 && /^Key[A-Z]$/.test(e.code)) return e.code.slice(3).toLowerCase();
  if (e.code === "Quote") return e.code;
  return e.key;
}

const HOME_ARROWS: Record<string, string> = {
  e: "ArrowUp",
  a: "ArrowLeft",
  d: "ArrowDown",
  f: "ArrowRight",
};

export function moveKeyOf(e: KeyboardEvent) {
  const key = keyOf(e);
  if (e.metaKey || e.ctrlKey || e.altKey) return key;
  return HOME_ARROWS[key] ?? key;
}

export function normalizePath(path: string) {
  const trimmed = path.replace(/[\\/]+$/, "");
  return trimmed || path.slice(0, 1);
}

export function parentDir(path: string) {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (i > 0) return path.slice(0, i);
  return i === 0 ? path.slice(0, 1) : path;
}

export function isWithin(path: string, folder: string) {
  return path === folder || path.startsWith(`${folder}/`);
}

export function rebase(path: string, from: string, to: string) {
  return isWithin(path, from) ? to + path.slice(from.length) : path;
}

export function baseName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}
