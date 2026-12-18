//! The Settings page. Rows are built here from `Settings` and drawn by one
//! generic Slint component, so a new setting is a few lines in `all_rows`.

use disky_core::units;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::settings::{self, Settings};
use crate::{App, AppWindow, SettingRow, model, with_app};

pub const PAGE: i32 = 8;

pub const SECTIONS: [&str; 11] = [
    "General",
    "Scanning",
    "Disk Map",
    "Files & deleting",
    "Duplicates",
    "Junk Sweeper",
    "History",
    "Recycle Bin",
    "Appearance",
    "Advanced & tools",
    "About",
];

const PAGES: [(i32, &str); 9] = [
    (0, "Disk Map"),
    (1, "Largest Files"),
    (2, "Forgotten Files"),
    (3, "Duplicates"),
    (4, "History"),
    (5, "Junk Sweeper"),
    (6, "Hidden Space"),
    (7, "Recycle Bin"),
    (8, "Settings"),
];

/// Settings page state kept in `App`.
#[derive(Default)]
pub struct Page {
    pub section: i32,
    pub query: String,
    /// The tool waiting for the confirmation dialog.
    pending: Option<String>,
    /// Values that only change when Disky restarts, as they were at start.
    pub at_start: (i32, i32),
}

// ── Row builders ────────────────────────────────────────────────────────

fn blank() -> SettingRow {
    SettingRow {
        kind: 0,
        key: SharedString::new(),
        title: SharedString::new(),
        desc: SharedString::new(),
        on: false,
        options: ModelRc::default(),
        index: 0,
        value: SharedString::new(),
        text: SharedString::new(),
        button: SharedString::new(),
        danger: false,
        restart: false,
        warn: false,
        multiline: false,
        placeholder: SharedString::new(),
    }
}

fn heading(title: &str, desc: &str) -> SettingRow {
    SettingRow {
        kind: 5,
        title: title.into(),
        desc: desc.into(),
        ..blank()
    }
}

fn toggle(key: &str, title: &str, desc: &str, on: bool) -> SettingRow {
    SettingRow {
        kind: 0,
        key: key.into(),
        title: title.into(),
        desc: desc.into(),
        on,
        ..blank()
    }
}

fn choice(key: &str, title: &str, desc: &str, options: &[String], index: i32) -> SettingRow {
    let opts: Vec<SharedString> = options.iter().map(|o| o.as_str().into()).collect();
    SettingRow {
        kind: 1,
        key: key.into(),
        title: title.into(),
        desc: desc.into(),
        options: ModelRc::new(VecModel::from(opts)),
        index,
        ..blank()
    }
}

fn opts(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn number(key: &str, title: &str, desc: &str, value: String) -> SettingRow {
    SettingRow {
        kind: 2,
        key: key.into(),
        title: title.into(),
        desc: desc.into(),
        value: value.into(),
        ..blank()
    }
}

fn text(
    key: &str,
    title: &str,
    desc: &str,
    value: String,
    multiline: bool,
    placeholder: &str,
) -> SettingRow {
    SettingRow {
        kind: 3,
        key: key.into(),
        title: title.into(),
        desc: desc.into(),
        text: value.into(),
        multiline,
        placeholder: placeholder.into(),
        ..blank()
    }
}

fn action(key: &str, title: &str, desc: &str, button: &str, danger: bool) -> SettingRow {
    SettingRow {
        kind: 4,
        key: key.into(),
        title: title.into(),
        desc: desc.into(),
        button: button.into(),
        danger,
        ..blank()
    }
}

fn info(title: &str, value: String) -> SettingRow {
    SettingRow {
        kind: 6,
        title: title.into(),
        value: value.into(),
        ..blank()
    }
}

fn restart(mut r: SettingRow) -> SettingRow {
    r.restart = true;
    r
}

fn warn(mut r: SettingRow) -> SettingRow {
    r.warn = true;
    r
}

fn mb(v: i32) -> String {
    units::size(v as u64 * (1 << 20))
}

fn hours(h: i32) -> String {
    match h {
        0 => "Off".into(),
        1 => "1 hour".into(),
        h if h < 24 => format!("{h} hours"),
        24 => "1 day".into(),
        h if h < 168 => format!("{} days", h / 24),
        168 => "1 week".into(),
        h if h < 720 => format!("{} weeks", h / 168),
        _ => "30 days".into(),
    }
}

/// Every row, with its section.
fn all_rows(a: &App) -> Vec<(i32, SettingRow)> {
    let s = &a.cfg;
    let mut v: Vec<(i32, SettingRow)> = Vec::new();
    let mut add = |sec: i32, r: SettingRow| v.push((sec, r));
    let count = |n: i32| units::count(n as u64);

    // General
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let mut drives = vec![format!("System drive ({system})"), "Last used".to_string()];
    drives.extend(a.volumes.iter().map(|v| format!("{}:", v.letter)));
    let drive_index = match s.start_drive.as_str() {
        "system" => 0,
        "last" => 1,
        d => a
            .volumes
            .iter()
            .position(|v| d.eq_ignore_ascii_case(&v.letter.to_string()))
            .map_or(0, |i| i as i32 + 2),
    };
    add(
        0,
        choice(
            "start_drive",
            "Drive to open at start",
            "Which drive Disky shows when it opens.",
            &drives,
            drive_index,
        ),
    );
    add(
        0,
        toggle(
            "scan_on_start",
            "Scan when Disky opens",
            "Start scanning that drive straight away. Turn off to open Disky without reading the disk; press Rescan when you want a scan.",
            s.scan_on_start,
        ),
    );
    let pages: Vec<String> = PAGES.iter().map(|p| p.1.to_string()).collect();
    let page_index = PAGES.iter().position(|p| p.0 == s.start_page).unwrap_or(0) as i32;
    add(
        0,
        choice(
            "start_page",
            "Page to open at start",
            "The sidebar page Disky shows first.",
            &pages,
            page_index,
        ),
    );
    add(
        0,
        toggle(
            "remember_layout",
            "Remember the layout",
            "Keep the sidebar collapsed or expanded, and the summary cards shown or hidden, as you left them.",
            s.remember_layout,
        ),
    );

    // Scanning
    add(
        1,
        choice(
            "scan_method",
            "How to read NTFS drives",
            "Automatic reads the NTFS file table directly, which is many times faster, and walks folders only if that fails. \"Always walk folders\" lists every folder through Windows instead, like most disk tools.",
            &opts(&["Automatic (fastest)", "Always walk folders"]),
            s.scan_method,
        ),
    );
    add(
        1,
        toggle(
            "spill",
            "Keep scan results on disk",
            "After a scan, move the file list into a temporary file that Windows maps into memory as needed. This is what keeps Disky at about 14 MB after scanning a million files. Turn off to keep everything in RAM.",
            s.spill,
        ),
    );
    add(
        1,
        toggle(
            "live_updates",
            "Follow changes live",
            "After scanning an NTFS drive, read its change journal every two seconds, so the map, sizes and free space stay current without rescanning. Starts with the next scan.",
            s.live_updates,
        ),
    );
    add(
        1,
        toggle(
            "scan_cache",
            "Remember scans between sessions",
            "Keep each NTFS drive's scan in %LOCALAPPDATA%\\Disky\\cache when Disky closes. Next time it opens at once and catches up from the change journal, instead of scanning again. Uses about 50 MB of disk per million files.",
            s.scan_cache,
        ),
    );
    add(
        1,
        action(
            "forget_cache",
            "Forget saved scans",
            "Delete every saved scan now, to free the space or start afresh. To stop saving them, turn off the switch above.",
            "Forget",
            false,
        ),
    );
    add(
        1,
        text(
            "spill_dir",
            "Folder for scan data",
            "Where that temporary file goes. Leave empty for the Windows temp folder. A fast drive helps. The file deletes itself when Disky closes.",
            s.spill_dir.clone(),
            false,
            r"Empty: the Windows temp folder, for example D:\Temp",
        ),
    );
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    add(
        1,
        restart(number(
            "threads",
            "Worker threads",
            "Threads for walking folders, the Junk Sweeper and the colour pages. Automatic uses one per processor.",
            if s.threads == 0 {
                format!("Automatic ({cpus})")
            } else {
                s.threads.to_string()
            },
        )),
    );
    add(
        1,
        action(
            "rescan",
            "Scan again now",
            "Applies the scanning settings to the current drive.",
            "Rescan",
            false,
        ),
    );

    // Disk Map
    add(
        2,
        toggle(
            "show_owner",
            "Show the Owner column",
            "List who owns each file and folder in the Disk Map table. Looked up only for the rows shown.",
            s.show_owner,
        ),
    );
    add(
        2,
        choice(
            "compress_algo",
            "Compression for \"Compress to save space\"",
            "Windows' own transparent compression: files stay usable as before. LZX saves the most and suits files that are read rarely; XPRESS 4K is quickest to read. Files that don't shrink are left as they were.",
            &opts(&[
                "XPRESS 4K (fastest)",
                "XPRESS 8K",
                "XPRESS 16K",
                "LZX (smallest)",
            ]),
            s.compress_algo,
        ),
    );
    add(
        2,
        choice(
            "map_mode",
            "Colour mode at start",
            "How tiles are coloured when Disky opens.",
            &opts(&["Folder", "Size heat", "Age", "Kind"]),
            s.map_mode,
        ),
    );
    add(
        2,
        number(
            "map_depth",
            "Nesting depth at start",
            "How many folder levels the map shows inside each other.",
            format!("{} levels", s.map_depth),
        ),
    );
    add(
        2,
        number(
            "max_tiles",
            "Most tiles",
            "More tiles show more detail but take longer to draw. Smaller items are merged into grey \"small items\" tiles.",
            count(s.max_tiles),
        ),
    );
    add(
        2,
        number(
            "min_area",
            "Smallest tile",
            "Items that would be smaller than this are merged, in square pixels.",
            format!("{} px²", s.min_area),
        ),
    );
    add(
        2,
        number(
            "tile_gap",
            "Gap between tiles",
            "Space between neighbouring tiles.",
            format!("{} px", s.tile_gap),
        ),
    );
    add(
        2,
        number(
            "tile_pad",
            "Padding inside folders",
            "Space between a folder's edge and its contents.",
            format!("{} px", s.tile_pad),
        ),
    );
    add(
        2,
        number(
            "table_rows",
            "Most rows in the table",
            "The folder table lists the largest items first, up to this many.",
            count(s.table_rows),
        ),
    );
    add(
        2,
        number(
            "search_min",
            "Search starts after",
            "Search the whole drive once you've typed this many characters.",
            format!(
                "{} {}",
                s.search_min,
                if s.search_min == 1 {
                    "character"
                } else {
                    "characters"
                }
            ),
        ),
    );
    add(
        2,
        number(
            "search_hits",
            "Most search results",
            "The largest matches are kept, up to this many.",
            count(s.search_hits),
        ),
    );
    add(
        2,
        number(
            "list_files",
            "Files listed on colour pages",
            "How many of the largest files Size heat, Age and Kind list.",
            count(s.list_files),
        ),
    );

    // Files & deleting
    add(
        3,
        number(
            "files_count",
            "Files listed",
            "How many files Largest Files and Forgotten Files show.",
            count(s.files_count),
        ),
    );
    add(
        3,
        toggle(
            "show_system",
            "Show Windows and program files",
            "List files inside Windows, Program Files and other system folders. They stay locked so they can't be deleted.",
            s.show_system,
        ),
    );
    add(
        3,
        choice(
            "forgotten_age",
            "Forgotten after",
            "Default for Forgotten Files: not changed in over…",
            &opts(&["6 months", "A year", "2 years", "3 years"]),
            s.forgotten_age,
        ),
    );
    add(
        3,
        choice(
            "forgotten_min",
            "Forgotten files at least",
            "Default smallest size for Forgotten Files.",
            &opts(&["1 MB", "10 MB", "100 MB"]),
            s.forgotten_min,
        ),
    );
    add(
        3,
        text(
            "protected",
            "Protected folders",
            "One folder per line. Disky never deletes anything in them: their files are locked on Largest and Forgotten Files, left out of Duplicates, and skipped by the Junk Sweeper.",
            s.protected.join("\n"),
            true,
            "D:\\Photos\nC:\\Users\\me\\Projects",
        ),
    );
    add(
        3,
        warn(toggle(
            "delete_permanent",
            "Delete permanently",
            "Skip the Recycle Bin on Largest Files, Forgotten Files and Duplicates: space is freed at once, but files can't be restored.",
            s.delete_permanent,
        )),
    );
    add(
        3,
        warn(toggle(
            "confirm_delete",
            "Ask before deleting",
            "Show the confirmation with what will be removed and how much space it frees. Applies to Largest Files, Forgotten Files and Duplicates; turned off, they delete as soon as you press the button. The Junk Sweeper and Recycle Bin always ask.",
            s.confirm_delete,
        )),
    );

    // Duplicates
    add(
        4,
        choice(
            "dup_min",
            "Smallest file at start",
            "Default minimum size for the duplicate search.",
            &opts(&["1 MB", "10 MB", "100 MB"]),
            s.dup_min,
        ),
    );
    add(
        4,
        choice(
            "dup_keep",
            "\"Select extra copies\" keeps",
            "Which copy in each set stays unticked.",
            &opts(&["Oldest", "Newest", "Shortest path", "Longest path"]),
            s.dup_keep,
        ),
    );
    add(
        4,
        number(
            "dup_threads",
            "Files read at once",
            "More is faster on SSDs; 1 or 2 is kinder to hard drives.",
            s.dup_threads.to_string(),
        ),
    );
    add(
        4,
        number(
            "dup_groups",
            "Most sets listed",
            "Sets with the most wasted space come first.",
            count(s.dup_groups),
        ),
    );

    // Junk Sweeper
    add(
        5,
        toggle(
            "junk_disky",
            "Disky's Windows rules",
            "Temp files, Windows Update cache, error reports, memory dumps, thumbnail and shader caches, logs.",
            s.junk_disky,
        ),
    );
    add(
        5,
        toggle(
            "junk_bleachbit",
            "BleachBit's rules",
            "BleachBit's Windows cleaners: browsers, Office, VS Code, Discord, Zoom and more.",
            s.junk_bleachbit,
        ),
    );
    add(
        5,
        toggle(
            "junk_winapp2",
            "Winapp2 community rules",
            "Almost 4,000 rules covering thousands of programs, from the Winapp2 project.",
            s.junk_winapp2,
        ),
    );
    add(
        5,
        choice(
            "junk_select",
            "After a scan, tick",
            "Recommended ticks caches, temp files and logs, and leaves out anything with personal data.",
            &opts(&["Recommended", "Everything", "Nothing"]),
            s.junk_select,
        ),
    );
    add(
        5,
        toggle(
            "junk_to_bin",
            "Clean into the Recycle Bin",
            "Move junk files to the Recycle Bin instead of deleting them, so a clean can be undone. Slower, and frees no space until the bin is emptied.",
            s.junk_to_bin,
        ),
    );
    add(
        5,
        action(
            "open_rules",
            "Your rules file",
            "Rules in winapp2.ini format, in %LOCALAPPDATA%\\Disky\\rules.ini, read at every scan. Opens it, with examples, in your text editor.",
            "Open file",
            false,
        ),
    );
    add(
        5,
        toggle(
            "junk_autoscan",
            "Scan when the page opens",
            "Look for junk the first time you open the Junk Sweeper.",
            s.junk_autoscan,
        ),
    );
    add(
        5,
        number(
            "junk_min_age_hours",
            "Skip recent files",
            "Leave files alone that changed less than this long ago, in every rule. Protects files programs may still be using.",
            hours(s.junk_min_age_hours),
        ),
    );
    add(
        5,
        text(
            "junk_custom",
            "Your own rules",
            "One rule per line, in Winapp2's FileKey form: folder|files|flags. Flags are RECURSE (include subfolders), REMOVESELF (also remove the folders) and AGE=days. A line with only a folder means every file in it and its subfolders. %LocalAppData%, %AppData%, %UserProfile%, %Temp%, %ProgramFiles% and other variables work.",
            s.junk_custom.join("\n"),
            true,
            "%LocalAppData%\\MyApp\\Cache|*|RECURSE\nD:\\Renders\\temp|*.tmp;*.bak|RECURSE|AGE=7",
        ),
    );
    add(
        5,
        text(
            "junk_hidden",
            "Hidden items",
            "Names of items never to list, one per line, exactly as the Junk Sweeper shows them.",
            s.junk_hidden.join("\n"),
            true,
            "Google Chrome: Site data",
        ),
    );

    // History
    add(
        6,
        toggle(
            "hist_record",
            "Record history",
            "Save a small summary of folder sizes after every scan, for the History page.",
            s.hist_record,
        ),
    );
    add(
        6,
        number(
            "hist_keep",
            "Scans kept per drive",
            "Older scans are dropped.",
            count(s.hist_keep),
        ),
    );
    add(
        6,
        number(
            "hist_depth",
            "Folder levels recorded",
            "Deeper shows changes in smaller folders, in a bigger file.",
            format!("{} levels", s.hist_depth),
        ),
    );
    add(
        6,
        number(
            "hist_min_mb",
            "Smallest folder recorded",
            "Folders smaller than this aren't saved.",
            mb(s.hist_min_mb),
        ),
    );
    add(
        6,
        number(
            "hist_bars",
            "Scans in the chart",
            "How many recent scans the chart shows.",
            s.hist_bars.to_string(),
        ),
    );
    add(
        6,
        number(
            "hist_min_change_mb",
            "Smallest change listed",
            "Folders that grew or shrank by less are left out of the list.",
            mb(s.hist_min_change_mb),
        ),
    );
    add(
        6,
        action(
            "open_history",
            "History files",
            "Open the folder with each drive's history.",
            "Open folder",
            false,
        ),
    );
    add(
        6,
        action(
            "clear_hist_drive",
            "Delete this drive's history",
            "Forget every recorded scan of the current drive.",
            "Delete",
            true,
        ),
    );
    add(
        6,
        action(
            "clear_hist_all",
            "Delete all history",
            "Forget every recorded scan of every drive.",
            "Delete all",
            true,
        ),
    );

    // Recycle Bin
    add(
        7,
        toggle(
            "bin_badge",
            "Show its size in the sidebar",
            "Show how much space the Recycle Bin takes next to its name.",
            s.bin_badge,
        ),
    );
    add(
        7,
        action(
            "open_bin",
            "Windows' Recycle Bin",
            "Open the Recycle Bin in File Explorer.",
            "Open",
            false,
        ),
    );

    // Appearance
    add(
        8,
        choice(
            "theme",
            "Theme",
            "Light, dark, or the same as Windows' app mode (changes with it).",
            &opts(&["Light", "Dark", "Like Windows"]),
            s.theme,
        ),
    );
    add(
        8,
        choice(
            "size_units",
            "Size units",
            "Windows Explorer's style counts 1 KB as 1,024 bytes. IEC writes that as KiB. SI counts 1 kB as 1,000 bytes, as drive makers do, so a \"1 TB\" drive reads 1 TB.",
            &opts(&["Windows (KB)", "IEC (KiB)", "SI (kB, 1000)"]),
            s.size_units,
        ),
    );
    add(
        8,
        restart(number(
            "ui_scale",
            "Interface size",
            "Makes everything bigger or smaller, on top of Windows' own display scaling.",
            format!("{}%", s.ui_scale),
        )),
    );

    // Advanced & tools
    add(
        9,
        action(
            "open_file",
            "Settings file",
            "Open settings.ini in Notepad. Edit it, save, then press Reload here.",
            "Open in Notepad",
            false,
        ),
    );
    add(
        9,
        action(
            "reload",
            "Reload settings from file",
            "Read settings.ini again and apply it.",
            "Reload",
            false,
        ),
    );
    add(
        9,
        action(
            "export",
            "Save a copy of the settings",
            "Write \"Disky settings.ini\" to your desktop, to back up or move to another PC.",
            "Save copy",
            false,
        ),
    );
    add(
        9,
        action(
            "open_data",
            "Disky's data folder",
            "Settings and history live in %LOCALAPPDATA%\\Disky.",
            "Open folder",
            false,
        ),
    );
    add(
        9,
        action(
            "open_scan_folder",
            "Scan data folder",
            "Where the temporary scan file is kept while Disky runs.",
            "Open folder",
            false,
        ),
    );
    if !installed() {
        let on = crate::explorer_menu::is_added();
        add(
            9,
            action(
                "explorer_menu",
                "\"Analyze with Disky\" in File Explorer",
                if on {
                    "Right-clicking a folder or drive offers to open it in this copy of Disky."
                } else {
                    "Add an entry to File Explorer's right-click menu on folders and drives, for this copy of Disky. The installer adds it for you."
                },
                if on { "Remove" } else { "Add" },
                false,
            ),
        );
    }
    add(
        9,
        action(
            "trim",
            "Free unused memory",
            "Ask Windows to hand back memory Disky isn't using right now.",
            "Free memory",
            false,
        ),
    );
    add(
        9,
        action(
            "restart",
            "Restart Disky",
            "Close and reopen Disky, to apply settings marked \"after restart\".",
            "Restart",
            false,
        ),
    );
    add(
        9,
        action(
            "reset",
            "Reset all settings",
            "Put every setting back to how Disky came. History is kept.",
            "Reset",
            true,
        ),
    );
    for r in diagnostics(a) {
        add(9, r);
    }

    // About
    add(
        10,
        info("Disky", format!("Version {}", env!("CARGO_PKG_VERSION"))),
    );
    add(10, heading("What Disky is", ABOUT));
    add(10, info("Created by", AUTHOR.into()));
    add(
        10,
        action("copy_email", "Contact", AUTHOR_EMAIL, "Copy email", false),
    );
    add(10, heading("Details", ""));
    add(
        10,
        info(
            "Licence",
            "Free software under the GNU GPL v3 or later".into(),
        ),
    );
    add(
        10,
        info(
            "Built with",
            "Rust, Slint, rayon, BLAKE3 and windows-sys".into(),
        ),
    );
    add(
        10,
        info(
            "Junk Sweeper rules",
            "Winapp2 (CC BY-SA 4.0) and BleachBit (GPL v3 or later)".into(),
        ),
    );
    add(10, heading("Licences", ""));
    for (name, licence) in LICENCES {
        add(10, info(name, (*licence).into()));
    }
    add(
        10,
        info(
            "Winapp2 attribution",
            "Junk rules from Winapp2.ini by the Winapp2 community (github.com/MoscaDotTo/Winapp2), licensed CC BY-SA 4.0, used unchanged.".into(),
        ),
    );
    add(
        10,
        info(
            "BleachBit attribution",
            "Cleaner definitions converted from BleachBit's CleanerML (bleachbit.org), GPL v3 or later.".into(),
        ),
    );
    if let Some(repo) = option_env!("CARGO_PKG_REPOSITORY").filter(|r| !r.is_empty()) {
        add(10, info("Source code", repo.into()));
    }
    add(
        10,
        info(
            "Your data",
            "Nothing leaves your PC. Disky has no network code.".into(),
        ),
    );
    v
}

const AUTHOR: &str = "Parjanya Gala";
const AUTHOR_EMAIL: &str = "parjanya.gala@gmail.com";

/// What Disky is, shown at the top of the About section.
const ABOUT: &str = "Disky shows what is filling your drives and helps you free the space. \
It reads the NTFS file table directly, so a whole drive takes seconds to scan, and draws every folder \
on a map you can click into. From there you can find your largest, forgotten and duplicate files, see \
what has grown since earlier scans, sweep junk left by Windows and your programs, restore or empty the \
Recycle Bin, and shrink the space Windows uses behind the scenes.\n\n\
It is written in Rust to be fast and light on memory. Disky is free and open source, with no ads, \
no telemetry and no network connections: everything it learns about your files stays on this PC.";

/// Third-party code built into Disky.exe.
const LICENCES: &[(&str, &str)] = &[
    ("Slint", "GPL v3 (Slint is used under its GPL v3 licence)"),
    ("rayon", "MIT or Apache 2.0"),
    (
        "BLAKE3",
        "CC0, Apache 2.0 or Apache 2.0 with LLVM exception",
    ),
    ("windows-sys", "MIT or Apache 2.0"),
    ("Rust standard library", "MIT or Apache 2.0"),
];

/// Disky was installed by the installer (which adds the Explorer entry itself).
fn installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("unins000.exe").exists()))
        .unwrap_or(false)
}

/// Live numbers about this Disky process.
fn diagnostics(a: &App) -> Vec<SettingRow> {
    let mut out = vec![heading("Diagnostics", "")];
    out.push(info("Memory in use", units::size(private_memory())));
    out.push(info(
        "Worker threads",
        rayon::current_num_threads().to_string(),
    ));
    match &a.tree {
        Some(t) => {
            out.push(info(
                "Scan data",
                format!(
                    "{} items, about {} {}",
                    units::count(t.len() as u64),
                    units::size(t.len() as u64 * 48),
                    if t.is_on_disk() {
                        "in a temporary file"
                    } else {
                        "in memory"
                    }
                ),
            ));
            out.push(info(
                "Last scan",
                format!("{:.1} s, {}", a.scan_secs, a.method),
            ));
        }
        None => out.push(info("Scan data", "No scan yet".into())),
    }
    out.push(info(
        "Settings file",
        settings::file().map_or_else(|| "Not available".into(), |f| f.display().to_string()),
    ));
    out
}

fn private_memory() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a zeroed counters struct with its size set is valid input.
    let mut c: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    c.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut c).cast(), c.cb) };
    c.PrivateWorkingSetSize as u64
}

// ── Showing the page ────────────────────────────────────────────────────

pub fn push(ui: &AppWindow, a: &App) {
    let q = a.settings.query.trim().to_lowercase();
    let all = all_rows(a);
    let mut rows: Vec<SettingRow> = Vec::new();
    if q.is_empty() {
        let sec = a.settings.section.clamp(0, SECTIONS.len() as i32 - 1);
        rows.push(heading(SECTIONS[sec as usize], section_desc(sec)));
        rows.extend(all.into_iter().filter(|(s, _)| *s == sec).map(|(_, r)| r));
    } else {
        let mut last = -1;
        for (sec, r) in all {
            let hit = r.kind != 5
                && (r.title.to_lowercase().contains(&q) || r.desc.to_lowercase().contains(&q));
            if hit {
                if sec != last {
                    rows.push(heading(SECTIONS[sec as usize], ""));
                    last = sec;
                }
                rows.push(r);
            }
        }
        if rows.is_empty() {
            rows.push(heading(
                "No matches",
                "No setting mentions that. Try another word.",
            ));
        }
    }
    // A new model each time, so text boxes show the stored text again.
    ui.set_settings_rows(model(rows));
    ui.set_settings_section(a.settings.section);
    ui.set_settings_restart((a.cfg.threads, a.cfg.ui_scale) != a.settings.at_start);
    ui.set_files_note(a.files_note.as_str().into());
}

fn section_desc(sec: i32) -> &'static str {
    match sec {
        0 => "What happens when Disky opens.",
        1 => "How drives are read, and where scan results are kept.",
        2 => "How the treemap and table look and how much they show.",
        3 => "The Largest Files and Forgotten Files pages, and how anything is deleted.",
        4 => "Finding files with identical contents.",
        5 => "Which rules look for junk, and your own rules.",
        6 => "The record of folder sizes kept after every scan.",
        7 => "Your deleted files.",
        8 => "How Disky shows sizes, and how big everything is.",
        9 => "Files, folders, memory and diagnostics for power users.",
        _ => "",
    }
}

// ── Changing settings ───────────────────────────────────────────────────

fn save(a: &mut App) {
    if let Err(e) = settings::save(&a.cfg) {
        a.files_note = format!("Couldn't save settings: {e}");
    }
}

/// Puts a changed setting into effect.
fn apply(ui: &AppWindow, a: &mut App, key: &str) {
    match key {
        "size_units" => {
            units::set_size_style(a.cfg.size_units as u8);
            crate::refresh_volumes(ui, a);
            crate::refresh_view(ui, a);
            crate::recycle_page::badge(ui, a);
        }
        "max_tiles" | "min_area" | "tile_gap" | "tile_pad" => crate::refresh_tiles(ui, a),
        "table_rows" | "list_files" => crate::refresh_view(ui, a),
        "search_hits" | "search_min" => {
            crate::run_search(a);
            crate::refresh_rows(ui, a);
        }
        "show_system" => {
            a.show_system = a.cfg.show_system;
            ui.set_show_system(a.show_system);
        }
        "forgotten_age" => {
            a.forgotten_age = a.cfg.forgotten_age;
            ui.set_forgotten_age(a.forgotten_age);
        }
        "forgotten_min" => {
            a.forgotten_min = a.cfg.forgotten_min;
            ui.set_forgotten_min(a.forgotten_min);
        }
        "dup_min" => {
            a.dupes.min = a.cfg.dup_min;
            ui.set_dup_min(a.dupes.min);
        }
        "junk_disky" | "junk_bleachbit" | "junk_winapp2" | "junk_custom" | "junk_min_age_hours"
        | "protected" | "junk_to_bin" => crate::junk_page::invalidate(a),
        "scan_cache" => {
            if !a.cfg.scan_cache {
                disky_core::cache::remove_all();
            }
        }
        "show_owner" => crate::refresh_rows(ui, a),
        "junk_hidden" => {}
        "bin_badge" => crate::recycle_page::badge(ui, a),
        "theme" => crate::theme::apply(ui, a.cfg.theme),
        "live_updates" => {
            if !a.cfg.live_updates {
                crate::live::stop(ui, a);
                crate::refresh_status(ui, a);
            } else if !a.live.running() && a.tree.is_some() {
                a.files_note =
                    "Disky will follow changes from the next scan. Rescan to start now.".into();
            }
        }
        "remember_layout" => {
            a.cfg.sidebar_collapsed = ui.get_sidebar_collapsed();
            a.cfg.cards_hidden = ui.get_cards_hidden();
            a.cfg.table_width = ui.get_table_width().round() as i32;
        }
        _ => {}
    }
}

fn changed(ui: &AppWindow, a: &mut App, key: &str, redraw: bool) {
    apply(ui, a, key);
    save(a);
    if redraw {
        push(ui, a);
    }
}

fn step(ui: &AppWindow, a: &mut App, key: &str, dir: i32) {
    let steps = settings::steps(key);
    let Some(v) = a.cfg.int(key) else { return };
    let i = steps.iter().position(|s| s == v).unwrap_or(0) as i32;
    let next = (i + dir.signum()).clamp(0, steps.len() as i32 - 1);
    *v = steps[next as usize];
    changed(ui, a, key, true);
}

fn choose(ui: &AppWindow, a: &mut App, key: &str, i: i32) {
    match key {
        "start_drive" => {
            a.cfg.start_drive = match i {
                0 => "system".into(),
                1 => "last".into(),
                n => a
                    .volumes
                    .get((n - 2) as usize)
                    .map_or_else(|| "system".into(), |v| v.letter.to_string()),
            };
        }
        "start_page" => a.cfg.start_page = PAGES.get(i as usize).map_or(0, |p| p.0),
        _ => {
            let Some(v) = a.cfg.int(key) else { return };
            *v = i;
        }
    }
    changed(ui, a, key, true);
}

fn edit_text(ui: &AppWindow, a: &mut App, key: &str, value: &str) {
    if let Some(list) = a.cfg.list(key) {
        *list = value
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
    } else if let Some(s) = a.cfg.string(key) {
        *s = value.trim().to_string();
    } else {
        return;
    }
    // No redraw: it would reset the text box being typed in.
    changed(ui, a, key, false);
}

fn open(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    let _ = crate::shell::explorer().arg(path).spawn();
}

fn history_dir() -> Option<std::path::PathBuf> {
    settings::data_dir().map(|d| d.join("history"))
}

fn ask(ui: &AppWindow, a: &mut App, key: &str, title: &str, body: &str, button: &str) {
    a.settings.pending = Some(key.to_string());
    ui.set_confirm_title(title.into());
    ui.set_confirm_text(body.into());
    ui.set_confirm_button(button.into());
    ui.set_confirm_open(true);
}

/// A tool button was pressed. Returns true if Disky should scan again.
fn run_action(ui: &AppWindow, a: &mut App, key: &str) -> bool {
    match key {
        "rescan" => return true,
        "forget_cache" => {
            disky_core::cache::remove_all();
            a.cache_pos = None;
            a.files_note = "Saved scans deleted.".into();
        }
        "open_rules" => crate::junk_page::open_rules_file(),
        "copy_email" => {
            a.files_note = if crate::shell::copy(AUTHOR_EMAIL) {
                "Copied the email address.".into()
            } else {
                "Couldn't copy: another program is using the clipboard.".into()
            };
        }
        "explorer_menu" => {
            a.files_note = if crate::explorer_menu::is_added() {
                crate::explorer_menu::remove();
                "Removed \"Analyze with Disky\" from File Explorer's menu.".into()
            } else if crate::explorer_menu::add() {
                "Added \"Analyze with Disky\" to File Explorer's menu for folders and drives."
                    .into()
            } else {
                "Couldn't add the File Explorer entry.".into()
            };
        }
        "open_file" => {
            save(a);
            if let Some(f) = settings::file() {
                // Through Explorer: the editor runs without admin rights.
                crate::shell::open(&f.to_string_lossy());
            }
        }
        "reload" => {
            a.cfg = settings::load();
            for k in [
                "size_units",
                "show_system",
                "forgotten_age",
                "forgotten_min",
                "dup_min",
                "bin_badge",
                "protected",
                "theme",
                "live_updates",
            ] {
                apply(ui, a, k);
            }
            crate::refresh_view(ui, a);
            a.files_note = "Settings reloaded from settings.ini.".into();
        }
        "export" => {
            let desktop = std::env::var_os("USERPROFILE").map(|p| {
                std::path::PathBuf::from(p)
                    .join("Desktop")
                    .join("Disky settings.ini")
            });
            a.files_note = match desktop.map(|d| {
                (
                    disky_core::safedel::write_file(&d, a.cfg.to_text().as_bytes()),
                    d,
                )
            }) {
                Some((Ok(()), d)) => format!("Saved a copy to {}.", d.display()),
                Some((Err(e), _)) => format!("Couldn't save the copy: {e}"),
                None => "Couldn't find your desktop.".into(),
            };
        }
        "open_data" => {
            if let Some(d) = settings::data_dir() {
                open(&d);
            }
        }
        "open_history" => {
            if let Some(d) = history_dir() {
                open(&d);
            }
        }
        "open_scan_folder" => {
            let dir = if a.cfg.spill_dir.trim().is_empty() {
                std::env::temp_dir()
            } else {
                std::path::PathBuf::from(a.cfg.spill_dir.trim())
            };
            open(&dir);
        }
        "open_bin" => {
            let _ = crate::shell::explorer()
                .arg("shell:RecycleBinFolder")
                .spawn();
        }
        "trim" => {
            let before = private_memory();
            // SAFETY: plain call on this process's own handle.
            unsafe {
                windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet(
                    windows_sys::Win32::System::Threading::GetCurrentProcess(),
                )
            };
            let after = private_memory();
            a.files_note = format!(
                "Memory in use went from {} to {}. Windows brings pages back as Disky needs them.",
                units::size(before),
                units::size(after)
            );
        }
        "restart" => {
            save(a);
            if let Ok(exe) = std::env::current_exe()
                && std::process::Command::new(exe).spawn().is_ok()
            {
                let _ = slint::quit_event_loop();
            } else {
                a.files_note = "Couldn't start Disky again. Close it and open it yourself.".into();
            }
        }
        "reset" => ask(
            ui,
            a,
            key,
            "Reset all settings?",
            "Every setting goes back to how Disky came, including protected folders, your own junk rules and hidden items. History is kept.",
            "Reset",
        ),
        "clear_hist_drive" => {
            let letter = a.volumes.get(a.vol).map_or('C', |v| v.letter);
            ask(
                ui,
                a,
                key,
                &format!("Delete the history of {letter}:?"),
                "Every recorded scan of this drive is forgotten. This can't be undone.",
                "Delete",
            );
        }
        "clear_hist_all" => ask(
            ui,
            a,
            key,
            "Delete all history?",
            "Every recorded scan of every drive is forgotten. This can't be undone.",
            "Delete all",
        ),
        _ => {}
    }
    false
}

/// The confirmation dialog's button was pressed.
pub fn confirmed(ui: &AppWindow) {
    with_app(|a| {
        let Some(key) = a.settings.pending.take() else {
            return;
        };
        match key.as_str() {
            "reset" => {
                let layout = (
                    a.cfg.sidebar_collapsed,
                    a.cfg.cards_hidden,
                    a.cfg.table_width,
                );
                a.cfg = Settings::default();
                (
                    a.cfg.sidebar_collapsed,
                    a.cfg.cards_hidden,
                    a.cfg.table_width,
                ) = layout;
                for k in [
                    "size_units",
                    "show_system",
                    "forgotten_age",
                    "forgotten_min",
                    "dup_min",
                    "bin_badge",
                    "protected",
                    "theme",
                    "live_updates",
                ] {
                    apply(ui, a, k);
                }
                save(a);
                crate::refresh_view(ui, a);
                a.files_note = "All settings are back to their defaults.".into();
            }
            "clear_hist_drive" => {
                let letter = a.volumes.get(a.vol).map_or('C', |v| v.letter);
                let f = history_dir().map(|d| d.join(format!("{letter}.txt")));
                a.files_note = match f.map(|f| disky_core::safedel::delete_exact(&f)) {
                    Some(_) => format!("Deleted the history of {letter}:."),
                    None => "There's no history folder.".into(),
                };
            }
            "clear_hist_all" => {
                if let Some(d) = history_dir() {
                    let _ = std::fs::remove_dir_all(&d);
                }
                a.files_note = "Deleted all history.".into();
            }
            _ => {}
        }
        push(ui, a);
    });
}

/// Saves the layout toggles, if the user wants them remembered.
pub fn layout_changed(ui: &AppWindow) {
    with_app(|a| {
        if a.cfg.remember_layout {
            a.cfg.sidebar_collapsed = ui.get_sidebar_collapsed();
            a.cfg.cards_hidden = ui.get_cards_hidden();
            a.cfg.table_width = ui.get_table_width().round() as i32;
            save(a);
        }
    });
}

pub fn wire(ui: &AppWindow) {
    let names: Vec<SharedString> = SECTIONS.iter().map(|s| (*s).into()).collect();
    ui.set_settings_sections(model(names));

    let w = ui.as_weak();
    ui.on_settings_section_changed(move |i| {
        let ui = w.unwrap();
        with_app(|a| {
            a.settings.section = i;
            a.files_note.clear();
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_settings_search(move |q| {
        let ui = w.unwrap();
        with_app(|a| {
            a.settings.query = q.to_string();
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_setting_toggled(move |key| {
        let ui = w.unwrap();
        with_app(|a| {
            if let Some(f) = a.cfg.flag(&key) {
                *f = !*f;
                changed(&ui, a, &key, true);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_setting_chosen(move |key, i| {
        let ui = w.unwrap();
        with_app(|a| choose(&ui, a, &key, i));
    });

    let w = ui.as_weak();
    ui.on_setting_step(move |key, dir| {
        let ui = w.unwrap();
        with_app(|a| step(&ui, a, &key, dir));
    });

    let w = ui.as_weak();
    ui.on_setting_text(move |key, value| {
        let ui = w.unwrap();
        with_app(|a| edit_text(&ui, a, &key, &value));
    });

    let w = ui.as_weak();
    ui.on_setting_action(move |key| {
        let ui = w.unwrap();
        let rescan = with_app(|a| {
            a.files_note.clear();
            let r = run_action(&ui, a, &key);
            push(&ui, a);
            r
        });
        if rescan {
            crate::start_scan(&ui);
        }
    });

    let w = ui.as_weak();
    ui.on_layout_changed(move || layout_changed(&w.unwrap()));
}
