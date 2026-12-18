<div align="center">

# Disky

**See where your disk space went, in seconds.**

A fast, beautiful disk space analyzer for Windows, written in pure Rust.
Disky reads your drive's NTFS file table directly, scans a whole disk in a few
seconds and draws it as a colourful map you can click into, while using less
memory than a browser tab.

[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0-6D4AFF.svg)](LICENSE)
![Platform: Windows 10 | 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-2563EB.svg)
![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-B45309.svg)
![UI: Slint](https://img.shields.io/badge/UI-Slint-0F766E.svg)

![Disky's Disk Map: a folder table next to a nested, colour-coded treemap of drive C:](docs/screenshots/disk-map.png)

</div>

## Highlights

| | |
|---|---|
| ⚡ **Seconds, not minutes** | 892,247 files and 158,668 folders (113 GB) scanned in **4.9 s** on a laptop SSD. |
| 🪶 **Tiny footprint** | About **14 MB** in Task Manager after a full scan of a million files. The whole app is one ~11 MB `.exe`. |
| 🗺️ **A map you can explore** | A squarified treemap nested three levels deep. Click any folder to zoom in, Backspace to come back out. |
| 🎨 **Four ways to colour it** | By top-level folder, by size, by age, or by file kind. |
| 🔍 **Instant search** | Type two letters to search every file and folder name on the drive. |
| ♻️ **Safe clean-up** | Files you choose go to the Recycle Bin, never straight to deletion, and Windows and program files are locked. |

## Features

### Disk Map
- **Treemap and table side by side.** Folders are drawn as boxes with their contents inside, and the table lists the current folder's items by size, share and file count. Click a row to highlight it on the map, double-click a folder to open it.
- **Zoom anywhere.** Click a folder box to zoom in, use the breadcrumb path to jump back to any level, or press Backspace to go up one.
- **Depth control.** Choose how many folder levels are nested inside each other (1–6).
- **Four pages, one map:**
  - **Folder**: every top-level folder gets its own colour family, so you can follow it as you zoom.
  - **Size heat**: files grouped into size classes (over 1 GB, 100 MB – 1 GB, …) with the 500 largest files listed; the map runs from cool to hot by size.
  - **Age**: files grouped by when they last changed, from "this week" to "older than three years". Folder tiles take the colour of the age that holds most of their bytes.
  - **Kind**: video, images, audio, documents, archives, apps, disk images and data, with folder tiles coloured by what they mostly contain.
  - **Click any group to filter**: the list shows only those files, and every tile without them fades away, so you can see where they live. Double-click a file to jump to its folder.
- **Small items stay readable.** Thousands of tiny files are merged into one grey "N small items" tile instead of becoming an unreadable mosaic.
- **Show in Explorer** opens the selected file or folder in File Explorer.
- **Browse in the table like in File Explorer.** Double-click a folder to open it, use the ".." row, Back and Forward (buttons, <kbd>Alt</kbd>+arrows or the mouse's side buttons) or Up. Click a column title to sort by name, size or file count.
- **Resize the table and the map** by dragging the handle between them; double-click it for the usual split. The width is remembered.
- **Right-click anything**, a row or a tile on the map: Open, Open in File Explorer, Show in File Explorer, Copy path or name, Properties, Protect this folder, Move to the Recycle Bin or Delete permanently.
- **Search with filters.** Type words, wildcards and filters in the search box, all combined: `*.iso`, `>1GB`, `<=10MB`, `ext:mp4,mkv`, `older:1y`, `newer:7d`, `type:folder`, `kind:video`, `"exact phrase"`. The search runs on every core.
- **Compress to save space.** Right-click files or folders for *Compress to save space*: Windows' own transparent compression (XPRESS or LZX, chosen in Settings), so files open as before. Files that don't shrink, already-compressed formats and system files are skipped, and *Uncompress* undoes it.
- **Export** a folder as a CSV list or a self-contained HTML report (right-click a folder) into `Documents\Disky`.
- **Owner column** (Settings › Disk Map) shows who owns each item, looked up only for the rows shown.
- **Select several items** with <kbd>Ctrl</kbd>+click, <kbd>Shift</kbd>+click, <kbd>Shift</kbd>+arrows or <kbd>Ctrl</kbd>+<kbd>A</kbd>, then delete them together. Folders can be deleted with everything in them; the drive root, Windows and program folders, user profile folders and your protected folders are always refused. The map and all totals update right away, without a rescan.

### Largest Files and Forgotten Files
- **Largest Files** lists the 1,000 biggest files on the drive.
- **Forgotten Files** finds big files nobody has changed in 6 months, 1, 2 or 3 years, at least 1, 10 or 100 MB each, with the total they take up.
- Tick files (or all of them) and **Move to Recycle Bin**. Disky shows what will be moved and how much space it frees before anything happens, and you can restore files from the Recycle Bin. If a file is too big for the Recycle Bin, Windows asks before deleting it for good.
- **Windows and program files are hidden** by default. Shown, they're locked and can't be selected.
- Double-click a file to show it in File Explorer.

### Duplicates
- Finds files with identical contents: same length first, then a fingerprint of each file's start and end, then a full BLAKE3 hash, so only real candidates are read in full.
- Hard links (one file with two names) aren't reported, since removing one frees nothing.
- Shows how much space each set wastes, and can tick every extra copy (keeping the oldest) in one click.
- **Duplicate folders:** whole folders whose files are all identical are listed as one set, ahead of the files inside them.
- **Replace with links:** instead of deleting extra copies, turn them into NTFS hard links to the copy you keep. Every path keeps working and the space is freed; they become one file, so changing it through one path changes it everywhere.
- **You can never select every copy of a file.** One always stays.

### History
- After every scan Disky saves a small snapshot of folder sizes (three levels deep, 10 MB and up) in `%LOCALAPPDATA%\Disky\history`. The last 100 scans per drive are kept, and nothing leaves your PC.
- A chart shows how much used space changed at each scan. Click any scan to compare it with the latest.
- The list shows the folders that grew or shrank, pointing at the folder that actually changed rather than all its parents. Double-click one to open it on the Disk Map.

### Junk Sweeper
- Finds caches, temporary files, logs, crash dumps and update leftovers from Windows and **thousands of programs** (more than 3,900 cleaning rules), using the community [Winapp2](https://github.com/MoscaDotTo/Winapp2) list, [BleachBit](https://github.com/bleachbit/bleachbit)'s Windows cleaners and Disky's own Windows rules.
- Only programs that are actually installed are checked, and the list shows the size, file count and folder for each item, grouped into Windows, web browsers, applications, games and so on.
- **Safe by default:** caches, temp files and logs are ticked. Items that remove things you might want (cookies, history, saved sessions, settings, event logs, installer caches) are listed but never ticked for you, and rules that come with a warning show it.
- Disky never follows junctions or symbolic links, never touches cloud placeholder files, skips files that programs have open, and refuses any rule that would sweep a whole top-level folder such as a drive, Windows, Program Files or your Documents.
- **Show files** on any item lists exactly what it would clean, largest first.
- Pure clean-up: no registry "cleaning", no shredding and no free-space wiping. Junk is deleted normally, so the space comes back straight away, or moved to the Recycle Bin if you prefer (Settings › Junk Sweeper).
- **Your own rules:** a `rules.ini` in `%LOCALAPPDATA%\Disky` in Winapp2's format (Settings › Junk Sweeper › Open file, which starts it with examples), or one-line rules typed into Settings.

### Hidden Space
- Shows the space Windows uses where you don't normally look: the hibernation file, the page and swap files, System Restore and shadow copies, the component store (WinSxS), `Windows.old`, Delivery Optimization and Windows Update downloads, crash dumps, the installer cache and reserved storage.
- Each comes with what it is and the safe, built-in way to shrink it (for example turning off hibernation, cleaning the component store with DISM, or opening the right Windows settings page), always after a confirmation.

### Recycle Bin
- Everything you've deleted, on every drive, largest first, with where it came from and when. The sidebar shows how much space it takes.
- **Restore** puts items back where they came from, recreating the folder if needed. If something else now has that name, the item comes back as "name (restored)".
- **Delete permanently** and **Empty Recycle Bin** free the space for good, after a confirmation that says so.
- Disky runs as administrator, but it only ever shows and touches **your own** deleted files, never other users'.

### Settings
Everything Disky does can be tuned, in eleven sections with a search box that finds any setting. Changes are saved as you make them to `%LOCALAPPDATA%\Disky\settings.ini`, a plain text file you can also edit by hand.
- **General:** which drive and page to open at start, whether to scan straight away, and whether to remember the sidebar and cards layout.
- **Scanning:** read NTFS drives directly or always walk folders; keep scan results in a memory-mapped file or in RAM, and in which folder; the number of worker threads.
- **Disk Map:** colour mode and depth at start, the most tiles, the smallest tile, tile gap and padding, table rows, search length and results.
- **Files & deleting:** how many files to list, Windows files shown or hidden, Forgotten Files defaults, **protected folders** that nothing in Disky will ever delete from, delete to the Recycle Bin or permanently, and whether to ask first.
- **Duplicates:** minimum size, which copy "Select extra copies" keeps (oldest, newest, shortest or longest path), files read at once, sets listed.
- **Junk Sweeper:** turn each rule set on or off, tick recommended, everything or nothing after a scan, skip recently changed files, hide items, and **write your own rules** in Winapp2's `folder|files|flags` form.
- **History:** record or not, scans kept, folder depth and minimum size recorded, chart length, smallest change listed, and clearing it per drive or entirely.
- **Appearance:** light or dark theme (or follow Windows), size units (Windows KB, IEC KiB, or SI kB like drive makers use) and interface size.
- **Advanced & tools:** open or reload the settings file, save a copy to the desktop, open Disky's data and scan folders, free unused memory, restart, reset everything, and live diagnostics (memory, scan data, threads).

### Opens instantly
- When Disky closes, each NTFS drive's scan is kept in `%LOCALAPPDATA%\Disky\cache`. The next start loads it at once and catches up from the change journal, instead of scanning again. If the journal no longer covers the gap, or the file is damaged, Disky simply scans. Turn it off, or forget saved scans, in Settings › Scanning.

### File Explorer and the command line
- The installer can add **Analyze with Disky** to the right-click menu of folders, drives and folder backgrounds. The portable version can add the same for your account (Settings › Advanced & tools).
- `Disky.exe D:\Games` opens Disky on that folder.

### Room for the map
- **Collapsible sidebar** that shrinks to a slim strip of icons.
- **Hideable summary cards** for used space, free space, file count and scan time.
- **Full map mode** (button or <kbd>F</kbd>) hides everything except the map.

### Drives
- Every fixed and removable drive is listed with its used and free space.
- NTFS drives use the fast file table scan. exFAT, FAT32 and ReFS drives are scanned with a parallel folder walk on every CPU core.

### Live updates
After scanning an NTFS drive, Disky follows its **change journal**, the log NTFS keeps of every file created, changed, renamed or deleted. Every two seconds it applies what changed to the scan: the map, folder sizes and free space stay current without rescanning, and the status bar shows a **Live** dot and how many changes came in. It costs almost nothing: the journal is read in one call, and only the bits of the scan that changed take memory. Turn it off in Settings › Scanning.

### Dark theme
Light, dark, or the same as Windows (Settings › Appearance), including the title bar.

### If something goes wrong
If Disky ever stops on an error, it says so and writes the details to
`%LOCALAPPDATA%\Disky\crash.log`. Attaching that file to an issue helps fix it.

## Keyboard shortcuts

| Key | Action |
|---|---|
| <kbd>Backspace</kbd> or <kbd>Alt</kbd>+<kbd>↑</kbd> | Go up one folder |
| <kbd>Alt</kbd>+<kbd>←</kbd> / <kbd>Alt</kbd>+<kbd>→</kbd> | Back / Forward |
| <kbd>↑</kbd> <kbd>↓</kbd> <kbd>Home</kbd> <kbd>End</kbd> <kbd>Page Up</kbd> <kbd>Page Down</kbd> | Move through the table (add <kbd>Shift</kbd> to select a range) |
| <kbd>Enter</kbd> | Open the folder or file |
| <kbd>Alt</kbd>+<kbd>Enter</kbd> | Properties |
| <kbd>Delete</kbd> / <kbd>Shift</kbd>+<kbd>Delete</kbd> | Move to the Recycle Bin / delete permanently (asks first) |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> / <kbd>Ctrl</kbd>+<kbd>C</kbd> | Select all rows / copy their paths |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search |
| <kbd>Menu</kbd> or <kbd>Shift</kbd>+<kbd>F10</kbd> | Open the right-click menu |
| <kbd>F</kbd> or <kbd>F11</kbd> | Toggle full map mode |
| <kbd>Esc</kbd> | Close a menu, clear the selection, or leave full map mode |
| Click | Zoom into a folder, or select a file (<kbd>Ctrl</kbd>+click adds to the selection) |
| Double-click a table row | Open that folder or file |
| Right-click | Options for that item |

## Download

From the [Releases](../../releases) page, get either:

- **`Disky-<version>-setup-x64.exe`**, the installer. It adds Disky to the Start menu (and, if you like, the desktop) and to *Apps > Installed apps*, so you can uninstall it.
- **`Disky-<version>-windows-x64-portable.zip`**, the portable version. Unzip it anywhere and run `Disky.exe`. Nothing is installed; delete the folder to remove it.

Both contain the same single `Disky.exe`, with no other files or runtimes needed, for 64-bit Windows 10 and 11. `SHA256SUMS.txt` lists their checksums.

Unless a release says it's signed, Windows SmartScreen may say it "protected your PC" the first time. Click **More info**, then **Run anyway**.

Package manager manifests for winget, Scoop and Chocolatey are in `packaging\` (see `packaging\README.md`).

Windows asks for administrator permission every time Disky starts (see
[why](#why-does-disky-need-administrator-rights)).

## Building from source

**You need:** Windows 10 or 11, [Rust](https://rustup.rs) stable with the MSVC
toolchain (1.85 or newer, for the 2024 edition), and the Visual Studio Build
Tools with the "Desktop development with C++" workload.

```powershell
git clone https://github.com/your-name/disky.git
cd disky
cargo build --release
```

The app is `target\release\disky-app.exe`. It links the C runtime statically
(`.cargo\config.toml`), so the one file runs on any 64-bit Windows 10 or 11 PC.
Because it requires administrator
rights, `cargo run` only works from a terminal opened with **Run as
administrator**. Otherwise, start the `.exe` directly and accept the prompt.

Tests and a command-line scan of the engine on its own:

```powershell
cargo test -p disky-core
cargo run --release -p disky-core --example scan -- C    # administrator terminal
cargo run --release -p disky-core --example live -- C    # administrator terminal: watch live updates
```

### Making a release

```powershell
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

This builds Disky and writes the portable zip, `SHA256SUMS.txt` and, if
[Inno Setup](https://jrsoftware.org/isdl.php) is installed, the installer
(`installer\disky.iss`) to `dist\`. On GitHub, pushing a tag such as `v0.1.0`
runs `.github/workflows/release.yml`, which does the same and publishes a release.
Every push runs `.github/workflows/ci.yml`: formatting, Clippy, tests and a build.

**Code signing:** set `DISKY_SIGN_CERT` (a `.pfx` file) and
`DISKY_SIGN_PASSWORD` before running `package.ps1`, and `Disky.exe` and the
installer are signed and timestamped with `signtool`. On GitHub, add the
secrets `SIGN_CERT_BASE64` (the `.pfx`, base64-encoded) and `SIGN_CERT_PASSWORD`.

`tools\update_manifests.ps1` fills in the package manager manifests from a
finished release.

The icon is drawn by `tools\make_icon.ps1` and packed into
`crates\disky-app\assets\disky.ico` by `tools\make_ico.py`.

## How it works

### Reading the file table directly
Most disk analyzers ask Windows for the contents of each folder, one at a time:
hundreds of thousands of system calls. On NTFS, Disky opens the volume itself
and reads its **Master File Table** (the index of every file on the drive) in
large sequential blocks. A reader thread streams the table while every CPU
core decodes records' names, parent folders, timestamps and data runs. The
fastest Windows disk tools use the same technique, and it's why Disky needs
administrator rights.

Size on disk is measured by adding up the clusters each file really occupies,
so compressed files, sparse files and cloud placeholders are counted correctly.
NTFS's own bookkeeping files (`$MFT`, `$LogFile`…) are shown at the root,
because they really do use space.

### A memory model built for millions of files
- Every file and folder is one fixed **48-byte record** in a single flat array,
  with all names in one shared buffer. There are no per-file heap
  allocations, pointers or objects.
- After the scan, both arrays are moved into a **memory-mapped temporary file**.
  Windows keeps them in its file cache, where they stay fast to read but don't
  count as Disky's private memory. Windows can drop them under memory pressure
  without writing to the page file. The file is opened with
  `FILE_FLAG_DELETE_ON_CLOSE`, so it disappears when Disky exits, even after a
  crash.
- The UI uses Slint's **CPU software renderer**. The OpenGL renderer loads the
  graphics driver into the process, which cost about 180 MB on its own.

| Measured on the same machine | Task Manager memory |
|---|---|
| First build (GPU renderer, data in memory) | ~240 MB |
| Software renderer | ~88 MB |
| Software renderer + mapped file data | **~14 MB** |

### Only draw what you can see
The treemap (a squarified layout) is computed only for the current zoom level
and depth. Items too small to see are merged, and a view never holds more than
1,500 tiles, however many million files the drive has.

## Project layout

```
disky/
├─ crates/
│  ├─ disky-core/        The engine. No UI code.
│  │  ├─ src/mft.rs      NTFS Master File Table reader
│  │  ├─ src/walk.rs     Parallel folder walker (non-NTFS drives)
│  │  ├─ src/tree.rs     Flat 48-byte-per-file tree
│  │  ├─ src/mapped.rs   Memory-mapped, self-deleting temp file
│  │  ├─ src/treemap.rs  Squarified treemap layout
│  │  ├─ src/volumes.rs  Drive list, sizes and file systems
│  │  ├─ src/junk.rs     Junk Sweeper rules engine (winapp2.ini format)
│  │  ├─ rules/          windows.ini, bleachbit.ini and winapp2.ini
│  │  ├─ examples/scan.rs  Command-line scan and memory report
│  │  └─ examples/junk.rs  What the Junk Sweeper would clean (deletes nothing)
│  └─ disky-app/         The Windows app
│     ├─ ui/app.slint    The whole interface, in Slint
│     ├─ src/main.rs     Connects the UI to the engine
│     ├─ src/colors.rs   Colour families and colour modes
│     └─ build.rs        Compiles the UI and embeds the admin manifest
├─ tools/import_bleachbit.py   Converts BleachBit's cleaners to rules/bleachbit.ini
└─ docs/
   ├─ screenshots/
   └─ design/disk-map-design.html   The original HTML design mock-up
```

## Design

Disky's look started as an HTML mock-up:
[`docs/design/disk-map-design.html`](docs/design/disk-map-design.html). Open it
in any browser. The app recreates it in Slint, with a few principles:

- **Light and calm around the edges, vivid in the middle.** White panels on a soft
  grey-violet background, so the map's colours carry the screen.
- **One colour family per top-level folder**, with pale tints for folder boxes
  and strong shades for their contents, so you can follow a folder as you zoom.
- **Readable on every tile.** Text colour is picked from each tile's brightness,
  and all folder, age and kind colours pass WCAG AA contrast (4.5 : 1 or better)
  with white text.
- **Compact by default**, with the sidebar, cards and table all able to step
  aside for the map.

## Roadmap

- [x] Disk Map: treemap, table, colour modes, depth, search
- [x] NTFS Master File Table scanner, parallel walker for other file systems
- [x] Collapsible sidebar, hideable cards, full map mode
- [x] **Largest Files** and **Forgotten Files**, with Recycle Bin clean-up
- [x] **Duplicates**: identical files found by content, with safe clean-up
- [x] **Junk Sweeper**: caches, temp files, logs and crash dumps from Windows and thousands of programs
- [x] **History**: what grew, and when
- [x] **Recycle Bin**: see, restore or permanently delete what you've deleted
- [x] **Settings**: every limit, default and safety option, with protected folders and your own junk rules
- [x] Dark theme
- [x] Live updates from the NTFS change journal, without rescanning

## FAQ

### Why does Disky need administrator rights?
Reading the Master File Table means opening the volume directly, which Windows
only allows administrators to do. That's what makes the scan take seconds
instead of minutes. Disky opens volumes **read-only**. The only change it ever
makes is moving files you've chosen to the Recycle Bin, after asking.

### What are `$MFT`, `$LogFile`, `$Secure` and the other `$` items?
They're NTFS's own system files, normally hidden in Explorer. They genuinely
use disk space (the file table itself, the journal, security descriptors), so
Disky shows them. You can't and shouldn't delete them.

### What's the grey "N small items" tile?
Items too small to draw individually, merged into one tile. Click it to zoom
into the folder they belong to and see them properly. `C:\Windows\WinSxS`, for
example, holds tens of thousands of small folders.

### Does Disky upload or collect anything?
No. Disky makes no network connections at all.

## Contributing

Issues and pull requests are welcome. Before you open a pull request, please run:

```powershell
cargo fmt --all
cargo clippy --all-targets
cargo test
```

## License

Disky is free software, released under the
[GNU General Public License v3.0 or later](LICENSE).

Built with [Slint](https://slint.dev) (used under the GPLv3),
[rayon](https://github.com/rayon-rs/rayon), [BLAKE3](https://github.com/BLAKE3-team/BLAKE3) and
[windows-sys](https://github.com/microsoft/windows-rs).

The Junk Sweeper's rules come from two community projects:

- `crates/disky-core/rules/winapp2.ini` is [Winapp2.ini](https://github.com/MoscaDotTo/Winapp2) by the Winapp2 project and its contributors, used unchanged under the [Creative Commons Attribution-ShareAlike 4.0](crates/disky-core/rules/WINAPP2-LICENSE.md) licence.
- `crates/disky-core/rules/bleachbit.ini` is converted from [BleachBit](https://github.com/bleachbit/bleachbit)'s cleaner definitions, Copyright (c) 2008-2026 Andrew Ziem, under the GNU GPL v3 or later.

To update them, replace `winapp2.ini` with the latest `Non-CCleaner/Winapp2.ini` from the Winapp2 repository, or run `python tools/import_bleachbit.py <bleachbit>/cleaners crates/disky-core/rules/bleachbit.ini`.
