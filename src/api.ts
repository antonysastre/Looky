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
  approx?: boolean;
}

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

export const stitchVideos = (id: number, paths: string[]) =>
  invoke<string>("stitch_videos", { id, paths });

export const cancelStitch = (id: number) => invoke<void>("cancel_stitch", { id });

export const STITCH_CANCELLED = "Cancelled";

export const videoFormat = (path: string) => invoke<string>("video_format", { path });

export const isDir = (path: string) => invoke<boolean>("is_dir", { path });

export const takeOpenPath = () => invoke<string | null>("take_open_path");

export const thumbUrl = (item: MediaItem) => `${convertFileSrc(item.path, "thumb")}?v=${item.modified}`;

export const fileUrl = (path: string) => convertFileSrc(path);

export const mediaUrl = (path: string) => convertFileSrc(path, "media");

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

export function keyOf(e: KeyboardEvent) {
  if (/^[a-zA-Z]$/.test(e.key)) return e.key.toLowerCase();
  if (e.key.length === 1 && /^Key[A-Z]$/.test(e.code)) return e.code.slice(3).toLowerCase();
  return e.key;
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

export function baseName(path: string) {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}
