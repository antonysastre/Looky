# Looky

A fast photo and video viewer built with Tauri 2.

## Run

```sh
bun install
bun run tauri dev
bun run tauri build
```

`tauri dev` and `tauri build` first run `scripts/fetch-ffmpeg.sh`, which downloads pinned static ffmpeg and ffprobe builds (from ffmpeg.martin-riedl.de), checks their SHA-256 and places them in `src-tauri/binaries/` as Tauri sidecars. It runs once per target; `bun run ffmpeg` fetches them by hand, which plain `cargo` commands need first. Builds for `universal-apple-darwin` get a lipo'd binary.

Pass a folder or file to open it directly: `looky ~/Pictures/Trip`.

## Keys

| Where  | Key                     | Action                          |
| ------ | ----------------------- | ------------------------------- |
| Any    | ⌘O                      | Open folder                     |
| Any    | ⌘[                      | Back to previous folder         |
| Any    | ⌘↑                      | Open parent folder              |
| Any    | ⌘Z                      | Undo last move or Trash         |
| Grid   | Arrows, Home, End       | Move selection                  |
| Grid   | Enter, Space, dbl-click | Open in viewer                  |
| Grid   | ⌘+ / ⌘− / pinch         | Thumbnail size                  |
| Grid   | ⌘F                      | Filter by name                  |
| Grid   | ⌘⌫                      | Move to Trash                   |
| Grid   | 1–4                     | Move to sort folder             |
| Grid   | ⌘-click                 | Mark videos to stitch, in order |
| Grid   | ⌘J                      | Stitch marked videos            |
| Grid   | Esc                     | Clear marks                     |
| Viewer | ← → / Space / swipe     | Previous / next                 |
| Viewer | Scroll with ⌘ or pinch  | Zoom at cursor                  |
| Viewer | Double-click, 0, 1      | Toggle zoom, fit, actual pixels |
| Viewer | I                       | Info and camera details         |
| Viewer | B                       | Cycle backdrop (black, graphite, grey) |
| Viewer | S                       | Slideshow                       |
| Viewer | F                       | Full screen                     |
| Viewer | ⌘⌫ / Delete             | Move to Trash                   |
| Viewer | 1–4                     | Move to sort folder             |
| Viewer | Esc                     | Back to grid                    |

## Culling

Click the sort folders button in the toolbar and name up to four folders. Pressing 1–4 on a selected photo or video moves it into that folder inside the open folder, creating the folder if needed, and selects the next item. A name clash gets a numbered suffix. ⌘Z undoes sort moves and moves to the Trash, newest first, putting each file back where it was and removing any sort folder the move created if it is now empty. When slot 1 is set, it replaces the viewer's actual-pixels shortcut.

## Stitching

⌘-click videos in the grid to mark them. Each mark shows its order, and the first is the key: the stitched video takes the key's resolution, frame rate, codec, colour tags and audio layout. Clips with a different shape are letterboxed, and clips without sound get silence. If every clip already matches, the stitch is a fast lossless copy. The result is saved next to the key as “<name> stitched”.

Stitches run as background jobs, side by side. The Jobs button in the toolbar shows how many are running and opens their progress, where each job can be cancelled. Cancelling stops ffmpeg and deletes the partial file; quitting the app cancels everything still running. ffmpeg and ffprobe ship inside the app, so users install nothing.

## How it stays fast

- Folder scans run in parallel and read only image headers for dimensions and EXIF orientation.
- Thumbnails come from a `thumb://` protocol backed by a worker pool. The newest request is served first, so what's on screen wins while you scroll.
- JPEGs are decoded at reduced scale (DCT scaling), and results are cached on disk, keyed by path, size and mtime; past 1 GB the oldest entries are pruned at launch.
- Video frames come from the bundled `ffmpeg`. On macOS, QuickLook covers video and HEIC.
- Videos play through a `media://` protocol that serves range requests in chunks of up to 16 MB. Tauri's built-in asset protocol caps responses at 1 MB, which starves the decoder on high-bitrate files: the picture freezes while the clock keeps running.
- The grid is a virtualized justified layout. Only rows near the viewport exist in the DOM.
- The viewer shows the cached thumbnail at once, swaps in the full image when it's decoded, and preloads the next and previous images.

