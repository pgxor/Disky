# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Disky is a Windows-only disk space analyzer written in pure Rust with a Slint UI, licensed GPL-3.0-or-later. The project's main goals are speed and a very small memory footprint: about 14 MB in Task Manager after scanning a million files. Treat any change that adds resident memory as a regression.

## Commands

`cargo` may not be on PATH in a fresh shell. In PowerShell, run `$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"` first.

```powershell
cargo build --release -p disky-app            # the app: target\release\disky-app.exe
cargo test --release                          # all tests (only disky-core has any)
cargo test -p disky-core tree::tests::aggregates_sizes_and_paths   # a single test
cargo fmt --all
cargo clippy --release --all-targets          # expected to be warning-free
cargo run --release -p disky-core --example scan -- C   # CLI scan, prints timings, memory and treemap tiles
cargo run --release -p disky-core --example live -- C   # scan, then print change-journal updates for 60 s (elevated)
cargo run --release -p disky-app --example ui_memory -- [collapsed] [nocards] [full] [dark] [settings|junk|files|...] [shot=x.bmp]   # UI with sample data; shot= renders off screen
```

- The app embeds a `requireAdministrator` manifest (`crates/disky-app/build.rs`) and also checks elevation at runtime (`src/admin.rs`). It only starts from an elevated context.
  - `cargo run -p disky-app` fails from a normal terminal.
  - The binary target has `test = false` for the same reason: Windows refuses to start its test build.
- Examples are not given the manifest, so they run unelevated. Without admin rights, the `scan` example can't read the MFT and falls back to the folder walk. Use `ui_memory` to check layout and UI memory without real data.
- If `disky-app.exe` is running, a release build fails with "Access is denied". The user must close it first.
- Before adding or bumping a crate, check its latest version on crates.io. The user wants current releases, not versions remembered from training data. The project uses the 2024 edition, which is the newest edition that exists.

## Architecture

The workspace has two crates.

### `disky-core`: the engine, with no UI code

**Scanners.** Both produce a `Tree`.
- `mft.rs` handles NTFS. It opens `\\.\C:` and streams the Master File Table in 8 MB chunks. A reader thread feeds the parser over `sync_channel`, and the parser carries records split across chunks over to the next one.
  - `parse_block` parses a chunk on all cores: `parse_one` turns each record into a `Found` (names into a per-task buffer), then `merge` applies them in record order, so the result equals sequential parsing (`parallel_parse_matches_sequential`). The name choice (`better`) must stay order-independent per record for this to hold.
  - Free records are skipped on the in-use flag before fixups (a cheap stand-in for reading the `$MFT` bitmap).
  - Each record gets its fixups applied before parsing. The parser reads attributes 0x10, 0x30 and 0x80, avoids DOS-namespace names, and resolves extension records through the base reference.
  - Size on disk is the sum of non-sparse data-run clusters × cluster size. Never use the allocated-size header: it reports `$BadClus` as the size of the whole disk.
- `walk.rs` is the fallback for non-NTFS drives, and for NTFS when the MFT read fails. It is a rayon parallel walk that skips symlinks and junctions.

**`tree.rs`** is a flat tree.
- Each item is a 48-byte `#[repr(C)]` `Node`. A const assert keeps that size, and the padding is explicit so the bytes can be written to a file.
- All names live in one shared string. Children are linked through `first_child`/`next_sibling`.
- A parent's index is always lower than its children's, so `finish()` adds up folder sizes in a single reverse pass.

**`mapped.rs` and `Tree::spill_to_disk()`.** After a scan, the node array, the names and the MFT record index are written to a temp file and memory-mapped copy-on-write (`PAGE_WRITECOPY`).
- The file is opened with `FILE_FLAG_DELETE_ON_CLOSE`, so it disappears when Disky exits.
- This is what keeps Task Manager's number small: mapped file pages don't count as private working set. Only pages that live updates write to become private (4 KB each).
- The nodes and names parts have spare room after the data (zero-filled, not resident until used) for files created after the scan. `Tree` tracks the used lengths in `mapped_len`.
- Once the tree is mapped, `add()` panics. After a scan, only the `live_*` methods and `remove_node` change it. A removed node's descendants keep their parent links; use `is_alive()` (walks to the root), not `is_gone()`, to ask whether a node is still in the tree.

**Live updates.** `mft.rs` gives the tree a record → node table (`set_records`). `usn.rs` reads the NTFS USN journal (`FSCTL_READ_USN_JOURNAL`, close records only), dedupes per file, and stats each changed file by ID (`OpenFileById`). `Tree::live_upsert`/`live_remove` apply changes in place: sizes, file counts and newest times are adjusted up the parent chain. The journal position is taken *before* the MFT read, so changes during the scan are replayed; both operations are idempotent.
- Removed nodes keep their slot with `parent = NONE` (`is_gone`). Forward passes skip them because their parent is never "seen".
- A move under a folder with a higher index clears `is_ordered()`. Code that walks `all()` relying on parent order must use `Tree::below(view, f)` and index its scratch arrays from 0 when unordered (see `insights.rs`).
- `src/live.rs` in the app runs the reader thread (every 2 s), applies batches on the UI thread, redraws the map page, and stops on a rescan, a drive change, a lost journal or `Full` (spare room used up).

**`treemap.rs`** builds a squarified layout for one zoom level only.
- It is limited by `Options`: `max_depth`, `min_area`, and `max_tiles` (1500).
- Tiles too small to show are merged into "small items" tiles (`Tile::other`).

**`insights.rs`** powers the Size heat, Age and Kind pages. One forward pass via `Tree::below()` (relying on parents having lower indexes, or a folder walk after live moves) produces per-group bytes and file counts, the largest files (optionally in one group), and per-group bytes for each folder tile, which colours and fades the tiles. It takes about 10 ms per million files, or about 35 ms for Kind, which reads every name. The classification (`kind_of`, `age_group`, `size_class`) lives here; group colours are in the app's `colors.rs`.

**Saved scans.** `cache.rs` writes a scan to `%LOCALAPPDATA%\Disky\cache\<L>.tree` (4 KB header with the journal id and next USN, then nodes, names, records and extra records, with spare room) and maps it back as the tree, so a cached scan costs the same memory as a fresh one. The file is user-writable, so `Tree::from_mapped` validates everything (UTF-8 names, link bounds, each node listed once under its own parent, no parent loops) and `load` returns `InvalidData` on damage; the app then deletes it and scans. `usn::Journal::resume` reopens the journal at the saved position and fails if the journal was recreated or no longer reaches back that far. `Tree::edits()` counts changes after the scan, for caches.

**Other engine modules.**
- `search.rs`: the search box's `Query` (words, `"phrases"`, `*`/`?` globs, `>1GB`, `ext:`, `older:`/`newer:`, `type:`, `kind:`), run over all nodes with rayon.
- `compress.rs`: NTFS/WOF compression of files (`FSCTL_SET_EXTERNAL_BACKING`). Open with read/attribute access only and without `FILE_FLAG_OPEN_REPARSE_POINT`: that flag bypasses the WOF filter (files look uncompressed), and `FILE_WRITE_DATA` makes Windows decompress them. `is_wof` uses `FSCTL_GET_EXTERNAL_BACKING`; attributes don't show WOF. `disk_size` is the real size of compressed and sparse files (also used by live updates).
- `dupes.rs` also has `link_copy` (replace a copy with a hard link, after comparing bytes, via `FileLinkInformationEx` relative to the verified folder handle), `similar_folders` (structural match from the tree) and `identical_folders` (confirms by content, reusing file hashes).
- `volumes.rs` lists the drives, and `units.rs` formats sizes, counts and ages.

### `disky-app`: the Slint UI

**`ui/app.slint`** contains the whole interface: structs, an `Icons` global of SVG path strings, components, and `AppWindow`.
- Rust and the UI communicate through `in` properties (models of `RowItem`, `TileItem` and so on) and callbacks.
- `map-area` must stay outside any `if` block, because the root's `map-width`/`map-height` out-properties bind to it.
- Layout toggles: `sidebar-collapsed`, `cards-hidden`, and `map-full`. `table-width` is the table's preferred width (the map stretches into the rest), set by dragging the handle between them and saved as the `table_width` setting. Don't bind a size to `panes.width`: that makes a layout binding loop; the drag handler reads widths only inside the callback. The F, F11 and Esc keys are handled in the `keys` FocusScope.

**`src/main.rs`** keeps all state in a `thread_local! APP: RefCell<App>`, accessed through `with_app`, plus startup and callback wiring. A path on the command line (`Disky.exe D:\Games`, also how the Explorer menu opens it) picks the drive and opens that folder after the scan.
- `src/scan.rs`: `open_drive` (tries the saved scan, then catches up from the journal) and `start_scan` (always fresh) both go through `scan`, on a worker thread choosing MFT or walk. A fresh NTFS scan is saved with `cache::save` and mapped back with `cache::load`; otherwise it spills as before. `a.scan_gen` increases with every scan; background jobs compare it before touching the tree. The cache is saved again on exit and on a drive switch when the journal moved (`save_cache`).
- `src/view.rs`: the `refresh_*` functions rebuild the UI models from the tree (re-exported from `main`, so `crate::refresh_rows` works):
  - The table is capped at 2000 rows.
  - Lists that react to clicks (map table, file pages, Duplicates, Junk Sweeper) are refreshed with `update_rows`, which edits the current `VecModel` in place when the row count is unchanged. Never `set_*_rows(model(..))` on a click: replacing the model rebuilds every row between the two clicks, so `double-clicked` never fires. `ui_memory dbl shot=x.bmp` checks this.
- The map is re-laid out whenever the window size changes. A 120 ms timer polls `map-width`/`map-height`, so the UI doesn't need a resize callback.
- Search (`run_search`) parses a `disky_core::search::Query` and is debounced with a generation counter. It runs on all cores but on the UI thread: the tree can't be shared with a worker.
- `refresh_tiles` keeps the last layout and its per-folder analysis in `MAP_CACHE`, keyed by scan, `Tree::edits()`, view, size, depth and tile options, so colour-mode, filter and selection changes don't lay out again.
- `src/owner.rs`: the optional Owner column, looked up on a worker for the shown rows only.

**Disk Map table and menu (page 0).** `src/map_page.rs` owns `App::nav`: Back/Forward stacks, the multi-selection (`marked`; `App::selected` is the keyboard focus), the table's sort, the right-click menu, keys (`map-key` from the `keys` FocusScope, page 0 only) and deleting files *and folders* from the map. Every folder change goes through `map_page::go` so Back works. `main::table_ids` is the single source of the table's row order (the ".." row is extra, see `has_up_row`); selection, Shift ranges and keyboard moves all use it. The menu is a themed overlay in `app.slint`, filled from Rust as `MenuEntry` rows (icons by name via `Icons.named`). `map_page::blocked` refuses the drive root, Windows/program top-level items, `Users` and profile folders, and protected folders. After a delete, `Tree::remove_node` takes the item out of the tree at once (it works for any scan; the file pages use it too), so the map and totals update without a rescan. `src/shell.rs` opens items through `explorer.exe` (so programs don't start elevated), shows the Properties dialog, and writes the clipboard.

`refresh_selection` only updates highlight flags of rows and tiles already shown (no re-sort, re-layout or re-analysis); call `refresh_rows`/`refresh_view` when the rows themselves change.

**`src/files.rs`** runs the Largest Files and Forgotten Files pages (sidebar pages 1 and 2) using `insights::find_files`. Top-level Windows and program folders, and `$` NTFS items, are skipped, or listed but locked, so they can never be selected. **`src/trash.rs`** is the only code that changes the disk. It moves files to the Recycle Bin with `SHFileOperationW` (`FOF_ALLOWUNDO | FOF_WANTNUKEWARNING`), after the in-app confirmation dialog. It only passes paths that still exist, because one missing path makes Windows cancel the whole batch. Moved files are removed from the tree with `Tree::remove_node` (and noted in `App::removed`), so the map updates at once. The file pages are drawn over the Disk Map in `app.slint`, which keeps `map-area` outside any `if`.

**Duplicates and History.** `disky-core/src/dupes.rs` matches files by length, then by start and end fingerprint, then by full BLAKE3 hash. It uses a 4-thread rayon pool and recognises hard links by NTFS file ID. The app side is `src/dupes_page.rs`: a background thread with a cancel flag, and `deletable()` guarantees one copy of each group survives. `disky-core/src/history.rs` saves and compares per-drive text snapshots of folders three levels deep and 10 MB or larger, in `%LOCALAPPDATA%\Disky\history\<letter>.txt`. `src/history_page.rs` records one after every scan and reloads the file each time the page is shown, so no history stays in memory. Duplicate folders are found when a search starts (`similar_folders` on the UI thread, contents confirmed on the worker) and listed before file sets; file sets that lie wholly inside duplicate folders are dropped. "Replace with links" sets `dupes.link_pending` and goes through the shared confirm dialog (`files.rs` routes page 3 to `dupes_page::link_confirmed` while it's set). Sidebar page numbers are: 0 map, 1 largest, 2 forgotten, 3 duplicates, 4 history, 5 junk sweeper, 6 hidden space, 7 recycle bin, 8 settings.

**Hidden Space (page 6).** `src/space_page.rs` lists system space (hiberfil, pagefile/swapfile, restore points, WinSxS, Windows.old, Delivery Optimization, update downloads, dumps, installer cache, reserved storage) with sizes from the tree when the system drive is scanned. Actions are `Do::Run` (a System32 program by full path, after the confirm dialog), `Do::Open` or `Do::Page`.

**Background jobs.** `src/jobs.rs` runs compression from the map menu (one job at a time, progress in the banner, `set_disk_size` on success if `scan_gen` still matches) and CSV/HTML export to `Documents\Disky`. `src/crash.rs` installs a panic hook (first thing in `main`) that writes `%LOCALAPPDATA%\Disky\crash.log` and shows an error box. `src/explorer_menu.rs` adds or removes "Analyze with Disky" under HKCU for the portable exe; the installer writes the same keys itself.

**Recycle Bin (page 7).** `disky-core/src/recycle.rs` reads `X:\$Recycle.Bin\<SID>\$I*` records directly. It handles both the v1 and v2 formats, restores by renaming the matching `$R*` item back to its original path, and purges by deleting it. `src/recycle_page.rs` lists only the current user's SID (from `admin::current_user_sid()`; never other users' bins), and empties the bin with `SHEmptyRecycleBinW`. The shared confirm dialog dispatches on `a.page`, and `confirm-button` sets its button text. Selections on this page are positions in the list, so they're cleared whenever it reloads.

**Settings (page 8).** `disky-core/src/settings.rs` holds `Settings` (every option, with defaults) and reads and writes `%LOCALAPPDATA%\Disky\settings.ini` as `key = value` lines; list settings repeat their key. Values are snapped to the allowed steps (`steps(key)`) on load. The app keeps it in `App::cfg`; code that used to read a constant (rows, hits, tiles, files listed, groups, history limits) reads `a.cfg` instead.
- `src/settings.rs` applies what must happen before the window exists: size units (`units::set_size_style`), `SLINT_SCALE_FACTOR` for the interface size, and the global rayon thread count. Those last two need a restart.
- `src/settings_page.rs` builds the page as data: `all_rows` returns `SettingRow`s (kind 0 switch, 1 choice, 2 number, 3 text, 4 button, 5 heading, 6 value) tagged with a section, and one generic `SettingRowItem` in `app.slint` draws them. Adding a setting means a field in core `Settings` (plus its key in `flag`/`int`/`list`/`string` and the key arrays), a row in `all_rows`, and, if it takes effect live, a case in `apply`.
- Text rows save on every keystroke without rebuilding the model, so the box being typed in isn't reset.
- Protected folders lock files on pages 1–2, drop candidates in Duplicates, and become `Env::with_keep` in the Junk Sweeper. Any junk setting change calls `junk_page::invalidate`, because rule numbers depend on which rule sets are on; a scan cancelled that way restarts itself if the page is open.
- Dangerous tools (reset, clear history) go through the shared confirm dialog, which dispatches page 8 to `settings_page::confirmed`.

**Junk Sweeper (page 5).** `disky-core/src/junk.rs` reads cleaning rules in winapp2.ini format, embedded with `include_str!` from `disky-core/rules/`, in this order: `windows.ini` (Disky's own), `bleachbit.ini` (generated by `tools/import_bleachbit.py` from BleachBit's CleanerML; don't edit it by hand), then `winapp2.ini` (the Winapp2 community list, CC BY-SA 4.0, kept unchanged so it can be swapped for a newer copy).
- Only `FileKey`/`ExcludeKey` and the Detect keys are used; `RegKey` is ignored. Disky's own files add `Group=`, `Default=True` and an `AGE=<days>` FileKey flag.
- Detection follows BleachBit's `Winapp.py` logic. `%ProgramFiles%` and `%CommonProgramFiles%` expand to both the 64-bit and x86 folders.
- Safety rules: reparse points are never followed or deleted; a key that recurses or matches everything inside a protected top-level folder (`Env::is_protected`) is skipped; paths are canonicalised, so a file reached through a junction counts once. Winapp2 entries whose names contain a `PERSONAL` word, or that carry a `Warning=`, are never ticked by default.
- `scan` only measures: per-rule hashes are merged in rule order, so a file matched by several rules counts once. `clean` walks the rules again and deletes. Neither keeps the rules: `src/junk_page.rs` parses them on the worker thread and keeps only the found items. Deletion is permanent, not to the Recycle Bin, after the shared confirm dialog.
- `cargo run --release -p disky-core --example junk` prints what would be cleaned. It never deletes.
- The user's `%LOCALAPPDATA%\Disky\rules.ini` (winapp2 format, `junk::user_rules_file`) is parsed after the built-in sets, as `Source::Custom`. "Show files" (`junk::files_of`) lists one rule's matches in the shared list dialog (`list-open` in `app.slint`). With `junk_to_bin`, cleaning collects each rule's files and sends them through `trash::remove` instead of `junk::clean`.

**Window placement.** `src/window.rs` shrinks the window to at most 92% of its monitor's work area and centres it, right after the native window first exists (a 15 ms timer in `main` retries until it does). Without it, 1440 x 900 at 150% scaling runs off a 1080p screen.

**Theme.** Every UI colour in `app.slint` is a token of the `Theme` global, with a light and a dark value (`dark ? … : …`). Never write a hex colour in a component; add a token. `AppWindow.dark` sets `Theme.dark` and the std-widgets `Palette.color-scheme`. `src/theme.rs` reads Windows' app mode from the registry (Settings: Light / Dark / Like Windows, re-checked every 3 s) and darkens the title bar with `DwmSetWindowAttribute`. White ink on violet buttons, the switch knob and the selected tile border stay `#FFFFFF` in both themes.

**`src/colors.rs`** holds the colour families, one per top-level folder, plus the heat, age and kind palettes. Every leaf colour must keep WCAG AA contrast (4.5:1) with white text.

### Security rules (Disky runs as administrator)
Programs without admin rights can write to the places Disky reads and cleans (`%TEMP%`, caches, the user's Recycle Bin folder). Never let them steer an elevated write or delete:
- **Deleting by path after a scan** goes through `disky_core::safedel`: `delete_exact` opens the item without following a link in its own place, checks `GetFinalPathNameByHandleW` against the expected path, and deletes through that handle (the Junk Sweeper). `trash::remove` (Recycle Bin via `SHFileOperationW`, path-based) first checks `safedel::same_place`, so a folder swapped for a junction since the scan is refused.
- **Recycle Bin restore** writes to the path stored in a user-writable `$I` file, so `recycle::restore_target` allows only plain paths on the bin's drive, never into Windows/program/system folders, other profiles, the drive root or an alternate data stream, checked after resolving existing links. `clear_readonly` never follows links.
- **Parsing disk data** (`mft.rs`, `usn.rs`, `recycle::parse_info`) must bounds-check every read: with `panic = "abort"` a damaged record would kill the app. `mft::tests::damaged_records_dont_panic` covers attribute headers.
- **DLLs** load from System32 only: `/DEPENDENTLOADFLAG:0x800` (build.rs) and `SetDefaultDllDirectories` at the start of `main`, because the portable exe usually runs from Downloads.
- **Duplicates** never read cloud placeholders (OneDrive online-only files would be downloaded), and `dupes_page::deletable` keeps a group's files only if a copy that's still in the tree, and on the disk, isn't ticked.
- **Opening** files and folders goes through `explorer.exe` (`shell::open`), so programs start with the user's normal rights. Launch programs by full path (`shell::explorer()`, System32 tools in `space_page`): a bare name searches the exe's folder first, and the portable exe often sits in Downloads.
- **Writing files** in user-writable places (settings, history, the scan cache, exports, crash log) goes through `safedel::write_file`/`write_with`: the folder is opened without following links and checked, the data goes to a new temp file, which is renamed over the target relative to the folder handle (`NtSetInformationFile`; kernel32 refuses a root directory). A plain `fs::write` there could be redirected by a planted link to overwrite any file as admin.
- **Saved scans** are untrusted input; see `cache.rs` above.
- Node numbers coming from the UI are checked with `Tree::is_alive` before use.

### Memory decisions not to undo
- Slint is built with `renderer-software` and default features off. The OpenGL/femtovg renderer loads the GPU driver into the process: 210 MB versus 29 MB, measured.
- `[profile.release]` uses fat LTO, `codegen-units = 1`, `panic = "abort"` and `strip`.

## Releases
- `.cargo/config.toml` links the C runtime statically (`+crt-static`), so `disky-app.exe` needs no Visual C++ Redistributable. `tools/package.ps1` fails if the exe imports `VCRUNTIME140.dll`.
- `build.rs` embeds the icon (`assets/disky.ico`) and VERSIONINFO via `embed-resource`, from a .rc generated in `OUT_DIR` with the crate version. The window icon is `assets/icon/disky-64.png`, embedded by slint-build (`EmbedFiles`).
- `tools/package.ps1` writes `dist/` (git-ignored): a portable zip with `Disky.exe`, the installer from `installer/disky.iss` if Inno Setup is installed, and `SHA256SUMS.txt`. `.github/workflows/release.yml` runs it on `v*` tags. Never change the installer's `AppId`.
- Signing is optional: `DISKY_SIGN_CERT`/`DISKY_SIGN_PASSWORD` for `package.ps1`; the release workflow gets them from the secrets `SIGN_CERT_BASE64`/`SIGN_CERT_PASSWORD`. `.github/workflows/ci.yml` runs fmt, Clippy with `-D warnings`, the core tests and a build on every push.
- `packaging/` holds winget, Scoop and Chocolatey templates; `tools/update_manifests.ps1` fills them from `dist/SHA256SUMS.txt` into `dist/packaging/`.
- Regenerate the icon with `tools/make_icon.ps1`, then `python tools/make_ico.py`.

## Repository notes
- `docs/design/disk-map-design.html` is the reference design mock-up. `data/images/` holds the README screenshots.
- The root files `ss.png`, `disk-map.webp` and `disk-map-design.html` are git-ignored working copies. `disk-map.webp` shows another product and must not be published.
- The repository is `https://github.com/pgxor/Disky`. The URL appears in the root `Cargo.toml` (shown in About), `installer/disky.iss` and `README.md`.
