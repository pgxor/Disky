# Disky

A fast, beautiful disk space analyzer and cleaner for Windows, written in pure Rust.

Disky reads your drive's NTFS file table directly, so it scans a whole disk in
seconds, then draws it as a colourful map you can click into.

## Features

- **Disk Map**: a squarified treemap of the whole drive next to a sortable folder
  table. Colour by folder, size, age or file kind. Click a folder to zoom in,
  Backspace to go back up.
- **Fast NTFS scanning**: reads the Master File Table in large sequential blocks
  instead of asking Windows about one folder at a time. Other file systems (exFAT,
  FAT32, ReFS) are scanned with a parallel folder walk.
- **Low memory**: every file is one fixed 48-byte record in a flat array, with all
  names in one shared buffer. About 70 MB holds a million files.
- **Search** across every file and folder name on the drive.
- **Show in Explorer** for anything you select.

On the roadmap: Largest Files, Forgotten Files, Duplicates, History, Junk Sweeper,
Move to Another Disk.

## Administrator rights

Disky always runs as administrator. Reading the file table directly needs it, and
Windows asks for permission (UAC) each time Disky starts. Disky only reads your
drives; it doesn't change anything.

## Building

You need Windows 10 or 11, [Rust](https://rustup.rs) (stable, MSVC toolchain) and
the Visual Studio Build Tools with the C++ workload.

```powershell
cargo build --release
```

The app is `target\release\disky-app.exe`. Because it requires administrator
rights, `cargo run` only works from a terminal opened with **Run as administrator**.
Otherwise, start the `.exe` directly and accept the UAC prompt.

Engine tests and a command-line scan:

```powershell
cargo test -p disky-core
cargo run --release -p disky-core --example scan -- C   # administrator terminal
```

## Project layout

| Path | What it is |
|---|---|
| `crates/disky-core` | The engine: MFT reader, folder walker, file tree, treemap layout. No UI code. |
| `crates/disky-app` | The Windows app: Slint UI (`ui/app.slint`) and the glue code. |

## Built with

- [Slint](https://slint.dev) for the user interface (used under the GPLv3)
- [rayon](https://github.com/rayon-rs/rayon) for parallel folder walking
- [windows-sys](https://github.com/microsoft/windows-rs) for Windows APIs

## License

GPL-3.0-or-later.
