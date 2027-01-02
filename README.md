# Looky

A fast photo and video viewer for macOS, built with Tauri 2.

## Run

```sh
bun install
bun run tauri dev
bun run tauri build
```

The first run builds ffmpeg, which takes a few minutes and needs Xcode’s command line tools and an Apple silicon Mac. Before plain `cargo` commands, run `bun run ffmpeg`.

Open a folder or file directly: `looky ~/Pictures/Trip`.

## Keys

E A D F work as ↑ ← ↓ → everywhere. Everything else is in the menu bar; sorting and grouping are also under the Sort button, and Subfolders in the toolbar shows everything below the folder.

| Anywhere  |                         |
| --------- | ----------------------- |
| ⌘O        | Open folder             |
| ⌘← / ⌘↑   | Previous / parent folder |
| ⌘Z        | Undo move or Trash      |
| ⌘⌫        | Move to Trash           |
| 1–9       | Move to sort folder     |
| G / R     | Move to Keep / Delete   |
| ⌥⌘R       | Show in Finder          |
| ⌥⌘S       | Show folders            |
| ⇧⌘N       | New folder              |
| ⌃⌘F       | Full screen             |
| ?         | Shortcuts               |

| Grid            |                      |
| --------------- | -------------------- |
| Enter, Space    | Open                 |
| ⇧ + arrows      | Select a range       |
| ⌘-click, ⌘A     | Select more, all     |
| ⌘F              | Filter by name       |
| ⌘+ / ⌘−         | Thumbnail size       |
| ⌘J              | Stitch videos        |

| Viewer    |                         |
| --------- | ----------------------- |
| ← →       | Previous / next         |
| 0 / 1     | Fit / actual pixels     |
| ⌘I        | Info                    |
| P         | Slideshow               |
| B         | Backdrop                |
| Esc       | Back to grid            |

| Video     |                         |
| --------- | ----------------------- |
| J K L     | Back, play, forward (1–60 s by clip length) |
| , / .     | One frame back / forward |
| H / Ä (') | Slower / faster         |
| M         | Mute                    |
| I / O     | In / out point          |
| U / ⇧U    | Drop last mark / clear all |
| V         | Merge sections          |
| C         | Save sections as clips, or move the whole video as a clip |
| Z         | Slowmo 50%              |
| X         | Remove sections         |

## Folders

Click a folder in the sidebar to browse it, or double-click to make it the top. Right-click to create, rename or trash. Drag photos and videos onto a folder to move them.

Right-click a folder and choose Output Folder to save new videos there. It gets a yellow dot, and is pinned at the bottom of the sidebar while you browse elsewhere. Choose it again to stop.

## Sort

Open the right sidebar and name up to nine folders. Press 1–9 to move the selection into one. While slot 1 has a name, 1 sorts instead of showing actual pixels.

## Keep and Delete

Press G to move the selection into a `Keep` folder beside it, or R for `Delete`. Press the same key on a file already there to move it back.

## Edit

1. Press I and O to mark a section. Press O again to move its end. Repeat for more.
2. Press V, C, Z or X to export.

Exports are saved next to the original, or in the output folder. The original is never changed. Slowmo has no sound, uses the whole video if nothing is marked, and is smoothest from 48 fps or more.

## Stitch

⌘-click videos in order, then press ⌘J. The first one sets the size, frame rate and format.

## RAW

NEF and DNG open like any photo. Extract saves a JPEG of each into a `JPEG` folder.
