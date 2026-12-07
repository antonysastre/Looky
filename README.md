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
| Grid   | ⇧-click, ⇧ + arrows     | Select a range                  |
| Grid   | ⌘-click                 | Add to or remove from selection |
| Grid   | ⌘A                      | Select all                      |
| Grid   | Enter, Space, dbl-click | Open in viewer                  |
| Grid   | ⌘+ / ⌘− / pinch         | Thumbnail size                  |
| Grid   | ⌘F                      | Filter by name                  |
| Grid   | ⌘⌫                      | Move selection to Trash         |
| Grid   | 1–9                     | Move selection to sort folder   |
| Grid   | ⌘J                      | Stitch selected videos          |
| Grid   | Esc                     | Clear selection                 |
| Viewer | ← → / Space / swipe     | Previous / next                 |
| Viewer | Scroll with ⌘ or pinch  | Zoom at cursor                  |
| Viewer | Double-click, 0, 1      | Toggle zoom, fit, actual pixels |
| Viewer | I                       | Info and camera details         |
| Video  | Space / K, click video  | Play / pause                    |
| Video  | J / L                   | Back / forward 5 seconds        |
| Video  | M                       | Mute / unmute                   |
| Video  | E                       | Toggle browse / edit mode       |
| Edit   | ← →                     | Slower / faster                 |
| Edit   | I / O                   | Mark in / out point             |
| Edit   | S                       | Save sections as clips          |
| Video  | ⌥-click a section       | Remove that section             |
| Viewer | B                       | Cycle backdrop (black, graphite, grey) |
| Viewer | S                       | Slideshow                       |
| Viewer | F                       | Full screen                     |
| Viewer | ⌘⌫ / Delete             | Move to Trash                   |
| Viewer | 1–9                     | Move to sort folder             |
| Viewer | Esc                     | Back to grid                    |

## Culling

Click the sort folders button in the toolbar to open a drawer on the right and name up to nine folders. The drawer stays open beside the grid and the viewer while you cull, a name is saved as soon as you leave its field, and a key flashes when you use it. Pressing 1–9 on a selected photo or video moves it into that folder inside the open folder, creating the folder if needed, and selects the next item. A name clash gets a numbered suffix. ⌘Z undoes sort moves and moves to the Trash, newest first, putting each file back where it was and removing any sort folder the move created if it is now empty. When slot 1 is set, it replaces the viewer's actual-pixels shortcut.

Select several items with ⇧-click or ⇧ + arrows for a range, ⌘-click to add or remove one, or ⌘A for everything shown. A bar at the bottom shows what is selected, and 1–9, ⌘⌫ and the bar's buttons act on the whole selection at once. One ⌘Z puts the whole batch back and selects it again. A plain click or arrow key goes back to a single item. While a batch runs, its tiles dim and a progress bar counts the files, so long moves on a slow card never look frozen.

## RAW photos

NEF and DNG files open like any other photo. When the current view contains RAW photos, an Extract JPEGs button appears next to the folder name and saves a JPEG of each into a `JPEG` folder beside it, as a background job you can follow or cancel in Jobs. It copies the camera's full-size preview without re-compressing, adds the RAW's EXIF (camera, lens, capture date, orientation) and keeps the file date. When a RAW only carries a small preview, macOS renders it with `sips` instead; if that fails too, the file is counted as failed rather than saved at preview size. Files already extracted are skipped, so it is safe to run again. It works on memory cards formatted as exFAT or FAT32 too.

## Editing

The footer holds the only playback controls: play, skip 5 seconds back or forward, mute, playback speed (0.5× to 2×), and a timeline that doubles as the scrubber. Videos start muted each time Looky launches; unmuting lasts for the rest of that session.

The viewer opens in browse mode, where ← → move between items and I shows info. Press E (or the footer's Edit button) to switch to edit mode, which lasts until you press E again or leave the viewer. In edit mode ← → step the speed through 0.5×, 1×, 1.5× and 2× and start playback if paused. Press I to mark an in point and O to mark an out point; repeat for as many sections as you like. Overlapping sections merge while sections that only touch stay apart, clicking or dragging the timeline seeks, and ⌥-clicking a section removes it. Marks are kept per video until you clear them.

The footer offers four exports, each a background job saved next to the original, which is never touched:

- **Merge selected** joins the selected sections into one video, “<name> edit”.
- **Remove selected** leaves the selected sections out and joins the rest, “<name> cut”.
- **Save as clips** (S in edit mode) saves each section as its own file, “clip_<name> 1”, “clip_<name> 2” and so on, one after another so memory stays at what a single export needs. If one clip fails, the others are kept and the message says how many failed and why; when the disk fills up, the clips not yet started are skipped. In the grid and filmstrip, a file whose name starts with “clip_” gets a thin blue-green outline, and one starting with “slowmo_” gets a thin dashed lilac ring. A slowed clip carries both prefixes, in either order, and shows both, with the dashed ring just inside the outline.
- **Slow-mo 50%** plays the selected sections, joined, or the whole video when nothing is selected, at half speed, without sound, as “slowmo_<name>”. Footage at 48 fps or more keeps every frame at half the frame rate (120 fps becomes 60 fps); a whole video in MP4, MOV, M4V or WebM is retimed without re-encoding, so it is lossless and takes seconds. Slower footage keeps its frame rate and shows each frame twice, so motion looks choppy. While an MP4, MOV or M4V video plays in the viewer, a pill at its top right shows its frame rate, so you can tell which kind of slow-mo you'll get.

Cuts are re-encoded so they land on the exact frame, keeping the source's resolution, frame rate, colour tags and audio layout. HEVC stays HEVC (10-bit stays 10-bit), WebM becomes VP9 with Opus, and everything else becomes H.264 with AAC. An HEVC `.m4v` is saved as `.mp4`, because the `.m4v` format can't hold HEVC. Variable frame rate video is evened out before cutting, so a section inside a held frame still shows that frame, and each section's sound is trimmed to exactly its frames. A section shorter than a frame grows to one frame; when removing, leftover pieces shorter than a frame are dropped. The end of the video is where its picture ends, including any delay before the picture starts, so a cut never asks for a stretch with no frames in it. Sections close together share one pass, while far-apart ones are seeked to directly, so trimming the end of an hour-long clip doesn't decode the hour before it, and memory stays level however many sections there are.

## Stitching

Select videos in the grid with ⌘-click, in the order to stitch them, or ⇧-click for a range. When only videos are selected, each shows its order, and the first is the key: the stitched video takes the key's resolution, frame rate, codec, colour tags and audio layout. Clips with a different shape are letterboxed, and clips without sound get silence. If every clip already matches, the stitch is a fast lossless copy (an HEVC `.m4v` key is copied into an `.mp4`). The result is saved next to the key as “<name> stitched”.

Stitches run as background jobs, side by side. The Jobs button in the toolbar shows how many are running and opens their progress, where each job can be cancelled. Cancelling stops ffmpeg and deletes the partial file; quitting the app cancels everything still running. ffmpeg and ffprobe ship inside the app, so users install nothing.

## How it stays fast

- Folder scans run in parallel and read only image headers for dimensions and EXIF orientation. While a folder is read, its subtitle counts up ("Reading 640 of 1,418…").
- Memory cards and other external drives are read one request at a time. Some card readers, such as Lexar's CFexpress reader, stall for about 40 seconds when several files are read at once; one at a time, a card of 1,400 NEFs scans in about 5 seconds. Only the reading waits in line: decoding runs in parallel, RAW renders and Quick Look thumbnails work from a local copy, and video edits and stitches read the card through a local stream that takes one turn per chunk, so browsing the card carries on meanwhile. Results saved to a card are rendered on the internal disk first and copied over in 16 MB turns. The viewer, video playback and the info panel go ahead of queued thumbnails. The internal disk is read in parallel as before.
- Thumbnails come from a `thumb://` protocol backed by a worker pool. The newest request is served first, so what's on screen wins while you scroll.
- JPEGs are decoded at reduced scale (DCT scaling), and results are cached on disk, keyed by path, size and mtime; past 1 GB the oldest entries are pruned at launch.
- RAW photos (NEF, DNG) use the JPEG previews cameras embed in the file: a lightweight TIFF reader finds them without loading the whole file, thumbnails decode the smallest preview that is big enough, and the viewer shows the full-size one. When a file only carries a small preview, macOS renders the RAW once with `sips` and the viewer caches the result. The viewer asks for the photo on screen before its neighbours, and EXIF is read from the first megabyte of the file rather than the whole RAW. Orientation is written into the served JPEG, so nothing is re-encoded.
- Video frames come from the bundled `ffmpeg`. On macOS, QuickLook covers video and HEIC.
- Videos play through a `media://` protocol that serves range requests in chunks of up to 16 MB. Tauri's built-in asset protocol caps responses at 1 MB, which starves the decoder on high-bitrate files: the picture freezes while the clock keeps running.
- The grid is a virtualized justified layout. Only rows near the viewport exist in the DOM.
- The viewer shows the cached thumbnail at once, swaps in the full image when it's decoded, and preloads the next and previous images.

