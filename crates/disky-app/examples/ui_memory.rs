//! Opens the Disky window with sample content, then closes itself. Used to
//! measure the UI's own memory and to check the layout.
//! Arguments: `collapsed`, `nocards`, `full` set the layout toggles; `dark` the dark theme.
//! Examples don't get the administrator manifest, so this runs unelevated.
//! `shot=<file.bmp>` draws one frame off screen into a 1600x1000 bitmap and
//! exits, which works even when the desktop is locked.

use slint::{Color, ModelRc, VecModel};

slint::include_modules!();

#[path = "../src/window.rs"]
mod window;

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    let has = |s: &str| args.iter().any(|a| a == s);
    let shot = args
        .iter()
        .find_map(|a| a.strip_prefix("shot="))
        .map(String::from);
    let offscreen = if shot.is_some() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        w.set_size(slint::PhysicalSize::new(W, H));
        slint::platform::set_platform(Box::new(Offscreen(w.clone())))
            .map_err(|e| slint::PlatformError::Other(e.to_string()))?;
        Some(w)
    } else {
        None
    };
    let ui = AppWindow::new()?;
    ui.set_sidebar_collapsed(has("collapsed"));
    ui.set_cards_hidden(has("nocards"));
    ui.set_map_full(has("full"));
    ui.set_dark(has("dark"));
    if has("place") {
        // Checks the window placement used by the app (window.rs).
        let t = std::rc::Rc::new(slint::Timer::default());
        let me = std::rc::Rc::downgrade(&t);
        let tries = std::cell::Cell::new(0u32);
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(15),
            move || {
                tries.set(tries.get() + 1);
                if window::fit_and_center() {
                    println!("placed after {} tries", tries.get());
                    if let Some(t) = me.upgrade() {
                        t.stop();
                    }
                }
            },
        );
        std::mem::forget(t);
    }
    if has("files") || has("confirm") {
        // The Forgotten Files page with sample rows.
        let c = |v: u32| Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let rows: Vec<FileRow> = [
            (
                "ubuntu-22.04-desktop.iso",
                r"C:\Users\me\Downloads",
                "4.69 GB",
                "2 years ago",
                0xB45309,
                true,
                false,
            ),
            (
                "holiday-2021.mp4",
                r"C:\Users\me\Videos",
                "2.10 GB",
                "3 years ago",
                0x7C3AED,
                true,
                false,
            ),
            (
                "old-backup.zip",
                r"C:\Users\me\Documents\Backups",
                "1.32 GB",
                "1 year ago",
                0xB45309,
                false,
                false,
            ),
            (
                "setup-tools.msi",
                r"C:\Users\me\Downloads",
                "412 MB",
                "2 years ago",
                0x475569,
                false,
                false,
            ),
            (
                "WindowsUpdate.etl",
                r"C:\Windows\Logs",
                "96.0 MB",
                "1 year ago",
                0x0F766E,
                false,
                true,
            ),
        ]
        .iter()
        .enumerate()
        .map(|(i, (n, f, s, a, col, ch, lk))| FileRow {
            node: i as i32,
            name: (*n).into(),
            folder: (*f).into(),
            size: (*s).into(),
            changed: (*a).into(),
            dot: c(*col),
            checked: *ch,
            locked: *lk,
        })
        .collect();
        ui.set_file_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_files_title("Forgotten Files".into());
        ui.set_files_sub(
            "1,284 files, 18.4 GB in all, not changed in over a year and at least 10 MB each"
                .into(),
        );
        ui.set_files_selection("2 selected · 6.79 GB".into());
        ui.set_files_any_checked(true);
        ui.set_show_system(true);
        ui.set_page(2);
        if has("confirm") {
            ui.set_confirm_title("Move 2 files to the Recycle Bin?".into());
            ui.set_confirm_text("This frees about 6.79 GB. You can restore them from the Recycle Bin until you empty it.\n\n• ubuntu-22.04-desktop.iso  (4.69 GB)\n• holiday-2021.mp4  (2.10 GB)".into());
            ui.set_confirm_open(true);
        }
    }
    if has("bin") {
        let c = |v: u32| Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let rows: Vec<BinRow> = [
            (
                "ubuntu-22.04-desktop.iso",
                r"C:\Users\me\Downloads",
                "4.69 GB",
                "2 days ago",
                0xB45309,
                false,
                true,
            ),
            (
                "Old project",
                r"C:\Users\me\Documents",
                "815 MB",
                "1 week ago",
                0,
                true,
                true,
            ),
            (
                "holiday-2021.mp4",
                r"D:\Videos",
                "2.10 GB",
                "3 weeks ago",
                0x7C3AED,
                false,
                false,
            ),
            (
                "notes.txt",
                r"C:\Users\me\Desktop",
                "4.00 KB",
                "1 month ago",
                0x2563EB,
                false,
                false,
            ),
        ]
        .iter()
        .enumerate()
        .map(|(i, (n, f, s, d, col, dir, ch))| BinRow {
            index: i as i32,
            name: (*n).into(),
            folder: (*f).into(),
            size: (*s).into(),
            deleted: (*d).into(),
            dot: c(*col),
            dir: *dir,
            checked: *ch,
        })
        .collect();
        ui.set_bin_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_bin_sub(
            "51 items · 3.02 GB on 2 drives · only your own deleted files are shown".into(),
        );
        ui.set_bin_badge("3.02 GB".into());
        ui.set_bin_count(51);
        ui.set_files_selection("2 selected · 5.49 GB".into());
        ui.set_files_any_checked(true);
        ui.set_files_note("Restored 3 items to where they came from.".into());
        ui.set_page(7);
    }
    if has("junk") {
        let personal = "May remove personal data, settings or files needed later";
        let rows: Vec<JunkRow> = [
            (
                true, 0, "Windows", "6 items", false, "", "3,177", "2.22 GB", false, true, false,
            ),
            (
                false,
                1,
                "Temporary files (yours)",
                "",
                false,
                r"C:\Users\me\AppData\Local\Temp",
                "977",
                "493 MB",
                true,
                false,
                false,
            ),
            (
                false,
                2,
                "Windows log files",
                "",
                false,
                r"C:\Windows\Logs\CBS",
                "23",
                "406 MB",
                true,
                false,
                false,
            ),
            (
                false,
                3,
                "Windows Event Logs",
                personal,
                false,
                r"C:\Windows\System32\winevt\Logs",
                "674",
                "293 MB",
                false,
                false,
                false,
            ),
            (
                false,
                4,
                "Windows Update download cache",
                "Updates that are downloaded but not yet installed will be downloaded again.",
                true,
                r"C:\Windows\SoftwareDistribution\Download",
                "656",
                "90.0 MB",
                true,
                false,
                false,
            ),
            (
                false,
                5,
                "Thumbnail cache",
                "",
                false,
                r"C:\Users\me\AppData\Local\Microsoft\Windows\Explorer",
                "30",
                "25.3 MB",
                true,
                false,
                false,
            ),
            (
                true,
                1,
                "Web browsers",
                "5 items",
                false,
                "",
                "19,327",
                "2.51 GB",
                false,
                true,
                false,
            ),
            (
                false,
                6,
                "Google Chrome: Cache",
                "",
                false,
                r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\Cache",
                "14,825",
                "1.78 GB",
                true,
                false,
                false,
            ),
            (
                false,
                7,
                "Google Chrome: Site data",
                personal,
                false,
                r"C:\Users\me\AppData\Local\Google\Chrome\User Data\Default\File System",
                "5,412",
                "317 MB",
                false,
                false,
                false,
            ),
            (
                false,
                8,
                "Microsoft Edge: Cache",
                "",
                false,
                r"C:\Users\me\AppData\Local\Microsoft\Edge\User Data\Default\Cache",
                "2,079",
                "292 MB",
                true,
                false,
                false,
            ),
            (
                true,
                5,
                "Applications",
                "4 items",
                false,
                "",
                "1,288",
                "1.50 GB",
                true,
                false,
                false,
            ),
            (
                true,
                7,
                "Developer tools",
                "1 item",
                false,
                "",
                "38,480",
                "2.90 GB",
                false,
                false,
                true,
            ),
        ]
        .into_iter()
        .map(
            |(header, id, name, note, warn, place, files, size, checked, partial, collapsed)| {
                JunkRow {
                    header,
                    id,
                    name: name.into(),
                    note: note.into(),
                    warn,
                    place: place.into(),
                    files: files.into(),
                    size: size.into(),
                    checked,
                    partial,
                    collapsed,
                }
            },
        )
        .collect();
        ui.set_junk_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_junk_scanned(true);
        ui.set_junk_sub("9.40 GB in 126 items from Windows and 361 installed programs. Ticked items are safe to remove; the others hold things you may want, such as cookies, history or settings.".into());
        ui.set_junk_selection("98 of 126 items selected · 5.95 GB in 21,450 files".into());
        ui.set_junk_any(true);
        ui.set_junk_clean_text("Clean 5.95 GB".into());
        ui.set_page(5);
    }
    if has("settings") || has("settings2") {
        let sv = |v: &[&str]| -> ModelRc<slint::SharedString> {
            ModelRc::new(VecModel::from(
                v.iter()
                    .map(|s| (*s).into())
                    .collect::<Vec<slint::SharedString>>(),
            ))
        };
        let row = |kind: i32, key: &str, title: &str, desc: &str| SettingRow {
            kind,
            key: key.into(),
            title: title.into(),
            desc: desc.into(),
            on: false,
            options: ModelRc::default(),
            index: 0,
            value: Default::default(),
            text: Default::default(),
            button: Default::default(),
            danger: false,
            restart: false,
            warn: false,
            multiline: false,
            placeholder: Default::default(),
        };
        let mut rows = Vec::new();
        if has("settings") {
            rows.push(row(
                5,
                "",
                "Files & deleting",
                "The Largest Files and Forgotten Files pages, and how anything is deleted.",
            ));
            rows.push(SettingRow {
                value: "1,000".into(),
                ..row(
                    2,
                    "files_count",
                    "Files listed",
                    "How many files Largest Files and Forgotten Files show.",
                )
            });
            rows.push(row(0, "show_system", "Show Windows and program files", "List files inside Windows, Program Files and other system folders. They stay locked so they can't be deleted."));
            rows.push(SettingRow {
                options: sv(&["6 months", "A year", "2 years", "3 years"]),
                index: 1,
                ..row(
                    1,
                    "forgotten_age",
                    "Forgotten after",
                    "Default for Forgotten Files: not changed in over…",
                )
            });
            rows.push(SettingRow {
                options: sv(&["1 MB", "10 MB", "100 MB"]),
                index: 0,
                ..row(
                    1,
                    "forgotten_min",
                    "Forgotten files at least",
                    "Default smallest size for Forgotten Files.",
                )
            });
            rows.push(SettingRow { text: "D:\\Photos\nC:\\Users\\me\\Projects".into(), multiline: true, ..row(3, "protected", "Protected folders", "One folder per line. Disky never deletes anything in them: their files are locked on Largest and Forgotten Files, left out of Duplicates, and skipped by the Junk Sweeper.") });
            rows.push(SettingRow { warn: true, ..row(0, "delete_permanent", "Delete permanently", "Skip the Recycle Bin on Largest Files, Forgotten Files and Duplicates: space is freed at once, but files can't be restored.") });
            rows.push(SettingRow {
                warn: true,
                on: true,
                ..row(
                    0,
                    "confirm_delete",
                    "Ask before deleting",
                    "Show the confirmation with what will be removed and how much space it frees.",
                )
            });
            ui.set_settings_section(3);
        } else {
            rows.push(row(
                5,
                "",
                "Advanced & tools",
                "Files, folders, memory and diagnostics for power users.",
            ));
            rows.push(SettingRow {
                button: "Open in Notepad".into(),
                ..row(
                    4,
                    "open_file",
                    "Settings file",
                    "Open settings.ini in Notepad. Edit it, save, then press Reload here.",
                )
            });
            rows.push(SettingRow {
                button: "Free memory".into(),
                ..row(
                    4,
                    "trim",
                    "Free unused memory",
                    "Ask Windows to hand back memory Disky isn't using right now.",
                )
            });
            rows.push(SettingRow {
                button: "Reset".into(),
                danger: true,
                ..row(
                    4,
                    "reset",
                    "Reset all settings",
                    "Put every setting back to how Disky came. History is kept.",
                )
            });
            rows.push(SettingRow {
                value: "Automatic (16)".into(),
                restart: true,
                ..row(
                    2,
                    "threads",
                    "Worker threads",
                    "Threads for walking folders, the Junk Sweeper and the colour pages.",
                )
            });
            rows.push(row(5, "", "Diagnostics", ""));
            rows.push(SettingRow {
                value: "13.6 MB".into(),
                ..row(6, "", "Memory in use", "")
            });
            rows.push(SettingRow {
                value: "1,204,311 items, about 55.1 MB in a temporary file".into(),
                ..row(6, "", "Scan data", "")
            });
            rows.push(SettingRow {
                value: "3.2 s, NTFS file table".into(),
                ..row(6, "", "Last scan", "")
            });
            ui.set_settings_section(9);
            ui.set_settings_restart(true);
        }
        ui.set_settings_sections(sv(&[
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
        ]));
        ui.set_settings_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_page(8);
    }
    if has("dupes") {
        let c = |v: u32| Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        let mut rows = Vec::new();
        for (g, (name, each, freed, copies)) in [
            (
                "claude.exe",
                "302 MB",
                "302 MB",
                vec![
                    (r"C:\Users\me\.local\bin", true),
                    (r"C:\Users\me\Downloads", false),
                ],
            ),
            (
                "OneDriveSetup.exe",
                "143 MB",
                "286 MB",
                vec![
                    (r"C:\Users\me\AppData\Local\OneDrive\a", false),
                    (r"C:\Users\me\AppData\Local\OneDrive\b", true),
                    (r"C:\Users\me\Downloads", true),
                ],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(DupRow {
                header: true,
                group: g as i32,
                node: -1,
                name: format!("{} copies of {name}", copies.len()).into(),
                folder: format!("{each} each · {freed} can be freed").into(),
                size: "".into(),
                changed: "".into(),
                dot: c(0x475569),
                checked: false,
            });
            for (folder, checked) in copies {
                rows.push(DupRow {
                    header: false,
                    group: g as i32,
                    node: 1,
                    name: name.into(),
                    folder: folder.into(),
                    size: each.into(),
                    changed: "3 months ago".into(),
                    dot: c(0x475569),
                    checked,
                });
            }
        }
        ui.set_dup_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_dup_searched(true);
        ui.set_dup_sub("86 sets of identical files of 1 MB or more · 1.55 GB can be freed by keeping one copy of each".into());
        ui.set_files_selection("3 selected · 588 MB".into());
        ui.set_files_any_checked(true);
        ui.set_page(3);
    }
    if has("history") {
        let deltas = [
            0.0f32, 0.3, -0.2, 0.05, 1.0, -0.6, 0.15, 0.4, -0.1, 0.2, 0.7, -0.35,
        ];
        let n = deltas.len();
        let bars: Vec<HistBar> = deltas
            .iter()
            .enumerate()
            .map(|(i, &v)| HistBar {
                value: v,
                label: format!("{} Dec", i + 3).into(),
                info: format!(
                    "{} Dec 2026, 14:02 · 116 GB used · +1.20 GB since the scan before",
                    i + 3
                )
                .into(),
                first: i == 0,
                selected: i == n - 2,
                latest: i == n - 1,
                index: i as i32,
            })
            .collect();
        ui.set_hist_bars(ModelRc::new(VecModel::from(bars)));
        let rows: Vec<HistRow> = [
            (
                r"C:\Users\me\AppData\Local\Temp",
                "1.20 GB",
                "3.45 GB",
                "+2.25 GB",
                true,
                1.0,
            ),
            (
                r"C:\Program Files\Games",
                "8.10 GB",
                "6.30 GB",
                "−1.80 GB",
                false,
                0.8,
            ),
            (
                r"C:\Users\me\Downloads",
                "540 MB",
                "1.10 GB",
                "+560 MB",
                true,
                0.25,
            ),
        ]
        .iter()
        .map(|(p, b, a, ch, g, sh)| HistRow {
            path: (*p).into(),
            before: (*b).into(),
            after: (*a).into(),
            change: (*ch).into(),
            grew: *g,
            share: *sh,
        })
        .collect();
        ui.set_hist_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_hist_title("History of Local Disk (C:)".into());
        ui.set_hist_sub(
            "12 scans saved since 3 Dec 2026, 09:12 · kept on this PC in %LOCALAPPDATA%\\Disky"
                .into(),
        );
        ui.set_hist_count(12);
        ui.set_hist_used("116 GB".into());
        ui.set_hist_used_sub("of 236 GB · 14 Dec".into());
        ui.set_hist_change("+1.04 GB".into());
        ui.set_hist_change_label("Change since 13 Dec".into());
        ui.set_hist_change_sub("115 GB → 116 GB".into());
        ui.set_hist_compare(
            "Folders that changed between 13 Dec 2026, 10:40 and 14 Dec 2026, 14:02".into(),
        );
        ui.set_page(4);
    }
    if has("age") {
        // The Age page, with "1 – 3 years" chosen.
        let ages = [
            ("This week", "43.0 GB", 0.39, "213 K files", 0x2563EB),
            ("This month", "43.2 GB", 0.39, "516 K files", 0x0E7490),
            ("Last 6 months", "10.4 GB", 0.09, "64.3 K files", 0x0F766E),
            ("This year", "8.58 GB", 0.08, "63.4 K files", 0xA16207),
            ("1 – 3 years", "4.63 GB", 0.04, "62.6 K files", 0xC2410C),
            ("Older", "1.44 GB", 0.01, "22.1 K files", 0x9F1239),
        ];
        let c = |v: u32| Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
        ui.set_color_mode(2);
        ui.set_buckets_title("Files in the drive by last change".into());
        ui.set_buckets(ModelRc::new(VecModel::from(
            ages.iter()
                .enumerate()
                .map(|(i, (n, s, f, k, col))| BucketItem {
                    name: (*n).into(),
                    size: (*s).into(),
                    count: (*k).into(),
                    share: *f,
                    share_text: format!("{:.1}%", f * 100.0).into(),
                    swatch: c(*col),
                    selected: i == 4,
                    empty: false,
                })
                .collect::<Vec<_>>(),
        )));
        ui.set_name_header("LARGEST FILES · 1 – 3 YEARS · TOP 500".into());
        ui.set_files_header("CHANGED".into());
    }

    let c = |v: u32| Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8);
    ui.set_volumes(ModelRc::new(VecModel::from(vec![VolumeItem {
        title: "Local Disk (C:)".into(),
        subtitle: "120 GB free of 236 GB".into(),
        used: 0.49,
        selected: true,
        removable: false,
        bar: c(0x7C5CFF),
    }])));
    ui.set_crumbs(ModelRc::new(VecModel::from(vec![
        Crumb {
            node: 0,
            name: "Local Disk (C:)".into(),
            last: false,
        },
        Crumb {
            node: 1,
            name: "Users".into(),
            last: true,
        },
    ])));
    ui.set_used_value("116 GB".into());
    ui.set_used_of("of 236 GB".into());
    ui.set_used_frac(0.49);
    ui.set_free_value("120 GB".into());
    ui.set_free_sub("50.8% · NTFS".into());
    ui.set_items_value("937,642".into());
    ui.set_items_sub("files in 150,751 folders".into());
    ui.set_scan_value("4.1 s".into());
    ui.set_scan_sub("NTFS file table".into());
    ui.set_status_left("Sample layout".into());

    // A few sample rows and tiles laid out like a real map.
    let mut rows: Vec<RowItem> = vec![RowItem {
        node: 0,
        name: "Back up to Local Disk (C:)".into(),
        size: "".into(),
        share: 0.0,
        share_text: "".into(),
        files: "".into(),
        owner: "".into(),
        dot: c(0x475569),
        dir: true,
        selected: false,
        focus: false,
        openable: true,
        up: true,
    }];
    rows.extend(
        [
            ("Alex", "14.1 GB", 0.66, 0x6A4BEF, true),
            ("Public", "4.2 GB", 0.2, 0x0F766E, true),
            ("Default", "2.9 GB", 0.13, 0x2563EB, true),
            ("desktop.ini", "4 KB", 0.0, 0x475569, false),
        ]
        .iter()
        .enumerate()
        .map(|(i, (n, s, f, col, dir))| RowItem {
            node: 0,
            name: (*n).into(),
            size: (*s).into(),
            share: *f,
            share_text: format!("{:.1}%", f * 100.0).into(),
            files: if *dir { "402 K" } else { "" }.into(),
            owner: "Sam".into(),
            dot: c(*col),
            dir: *dir,
            selected: i < 2 && has("menu"),
            focus: i == 1 && has("menu"),
            openable: *dir,
            up: false,
        }),
    );
    ui.set_can_go_back(true);
    ui.set_can_go_up(true);
    ui.set_table_footer("3 folders · 1 file · 21.2 GB".into());
    if has("menu") {
        ui.set_marked_count(2);
        ui.set_marked_text("2 selected · 18.3 GB".into());
        let e = |id: &str, text: &str, hint: &str, icon: &str| MenuEntry {
            id: id.into(),
            text: text.into(),
            hint: hint.into(),
            icon: icon.into(),
            enabled: true,
            danger: false,
            separator: false,
        };
        let sep = MenuEntry {
            separator: true,
            ..e("", "", "", "")
        };
        let mut perm = e(
            "delete-perm",
            "Delete 2 items permanently…",
            "Shift+Del",
            "trash",
        );
        perm.danger = true;
        let mut locked = e("", "1 protected item is left alone", "", "lock");
        locked.enabled = false;
        ui.set_menu_title("2 items · 18.3 GB".into());
        ui.set_menu_items(ModelRc::new(VecModel::from(vec![
            e("copy", "Copy 2 paths", "Ctrl+C", "copy"),
            e("clear", "Clear the selection", "Esc", "close"),
            sep.clone(),
            e("delete", "Move 2 items to the Recycle Bin…", "Del", "trash"),
            perm,
            locked,
        ])));
        if has("menu1") {
            ui.set_menu_title("Alex · 14.1 GB".into());
            let mut perm = e("delete-perm", "Delete permanently…", "Shift+Del", "trash");
            perm.danger = true;
            ui.set_menu_items(ModelRc::new(VecModel::from(vec![
                e("open", "Open", "Enter", "folder"),
                e("explore", "Open in File Explorer", "", "open"),
                e("reveal", "Show in File Explorer", "", "folder"),
                sep.clone(),
                e("copy", "Copy path", "Ctrl+C", "copy"),
                e("copy-name", "Copy name", "", "copy"),
                e("props", "Properties", "Alt+Enter", "info"),
                e("protect", "Protect this folder", "", "shield"),
                sep,
                e("delete", "Move to the Recycle Bin…", "Del", "trash"),
                perm,
            ])));
        }
        ui.set_menu_x(200.0);
        ui.set_menu_y(330.0);
        ui.set_menu_open(true);
    }
    ui.set_rows(ModelRc::new(VecModel::from(rows)));

    let menu_shot = has("menu");
    let w = ui.as_weak();
    // Fill the map area once its size is known.
    slint::Timer::single_shot(std::time::Duration::from_millis(400), {
        let w = w.clone();
        move || {
            let Some(ui) = w.upgrade() else { return };
            let (mw, mh) = (ui.get_map_width(), ui.get_map_height());
            let cols = [0x6A4BEF, 0x0F766E, 0x2563EB, 0xB45309, 0xBE123C, 0x475569];
            let tiles: Vec<TileItem> = (0..6)
                .map(|i| {
                    let (x, wd) = if i < 2 {
                        (0.0, mw * 0.55)
                    } else {
                        (mw * 0.55 + 3.0, mw * 0.45 - 3.0)
                    };
                    let (y, ht) = match i {
                        0 => (0.0, mh * 0.6),
                        1 => (mh * 0.6 + 3.0, mh * 0.4 - 3.0),
                        _ => ((i - 2) as f32 * mh / 4.0, mh / 4.0 - 3.0),
                    };
                    TileItem {
                        node: 0,
                        x,
                        y,
                        w: wd,
                        h: ht,
                        bg: c(cols[i]),
                        fg: c(0xFFFFFF),
                        label: format!("Folder {i}").into(),
                        sub: "12.3 GB".into(),
                        header: false,
                        show_label: true,
                        show_sub: true,
                        selected: i == 0 && !menu_shot,
                        other: false,
                    }
                })
                .collect();
            ui.set_tiles(ModelRc::new(VecModel::from(tiles)));
        }
    });

    if let (Some(win), Some(path)) = (offscreen, shot) {
        ui.show()?;
        let mut buf = vec![slint::Rgb8Pixel::default(); (W * H) as usize];
        // The first frame lays the window out; the later ones draw the result.
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
            win.request_redraw();
            win.draw_if_needed(|r| {
                r.render(&mut buf, W as usize);
            });
        }
        if has("drag") {
            drag_test(&ui, &win, &mut buf);
        }
        if has("dbl") || has("dbl-replace") {
            double_click_test(&ui, &win, has("dbl-replace"));
        }
        write_bmp(&path, &buf).map_err(|e| slint::PlatformError::Other(e.to_string()))?;
        return Ok(());
    }

    slint::Timer::single_shot(std::time::Duration::from_secs(6), move || {
        if let Some(ui) = w.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    });
    ui.run()
}

const W: u32 = 1600;
const H: u32 = 1000;

struct Offscreen(std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>);

impl slint::platform::Platform for Offscreen {
    fn create_window_adapter(
        &self,
    ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

/// A 24-bit bottom-up BMP.
fn write_bmp(path: &str, px: &[slint::Rgb8Pixel]) -> std::io::Result<()> {
    let row = (W * 3).div_ceil(4) * 4;
    let size = 54 + row * H;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(W as i32).to_le_bytes());
    out.extend_from_slice(&(H as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 24]);
    for y in (0..H).rev() {
        let start = out.len();
        for p in &px[(y * W) as usize..((y + 1) * W) as usize] {
            out.extend_from_slice(&[p.b, p.g, p.r]);
        }
        out.resize(start + row as usize, 0);
    }
    std::fs::write(path, out)
}

/// Double-clicks the "Alex" table row. A click selects the row, as in the
/// app: in place (the fix) or by replacing the model (`replace`, the old
/// way). Prints whether the double-click reached `row-opened`.
fn double_click_test(
    ui: &AppWindow,
    win: &slint::platform::software_renderer::MinimalSoftwareWindow,
    replace: bool,
) {
    use slint::Model;
    use slint::platform::{PointerEventButton, WindowEvent};
    use std::cell::Cell;
    use std::rc::Rc;
    let opened = Rc::new(Cell::new(0));
    let w = ui.as_weak();
    ui.on_row_clicked(move |_, _, _| {
        let ui = w.unwrap();
        let rows: Vec<RowItem> = ui
            .get_rows()
            .iter()
            .enumerate()
            .map(|(i, mut r)| {
                r.selected = i == 1;
                r.focus = i == 1;
                r
            })
            .collect();
        if replace {
            ui.set_rows(ModelRc::new(VecModel::from(rows)));
        } else {
            let m = ui.get_rows();
            for (i, r) in rows.into_iter().enumerate() {
                if m.row_data(i).as_ref() != Some(&r) {
                    m.set_row_data(i, r);
                }
            }
        }
    });
    let o = opened.clone();
    ui.on_row_opened(move |_| o.set(o.get() + 1));
    let pos = slint::LogicalPosition::new(300.0, 187.0);
    for _ in 0..2 {
        win.dispatch_event(WindowEvent::PointerMoved { position: pos });
        win.dispatch_event(WindowEvent::PointerPressed {
            position: pos,
            button: PointerEventButton::Left,
        });
        win.dispatch_event(WindowEvent::PointerReleased {
            position: pos,
            button: PointerEventButton::Left,
        });
        slint::platform::update_timers_and_animations();
        win.draw_if_needed(|_| {});
    }
    println!(
        "{}: double-click opened the row {} time(s)",
        if replace {
            "replacing the model"
        } else {
            "updating in place"
        },
        opened.get()
    );
}

/// Drags the handle between the table and the map 200 px to the left,
/// then 400 px to the right, and prints the map's width each time.
fn drag_test(
    ui: &AppWindow,
    win: &slint::platform::software_renderer::MinimalSoftwareWindow,
    buf: &mut [slint::Rgb8Pixel],
) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let frame = |buf: &mut [slint::Rgb8Pixel]| {
        slint::platform::update_timers_and_animations();
        win.request_redraw();
        win.draw_if_needed(|r| {
            r.render(buf, W as usize);
        });
    };
    for dx in [-200.0f32, 400.0] {
        let before = ui.get_map_width();
        // The handle's middle: right padding 10, the map card (map + 2 x 5), half the 8 px handle.
        let x = W as f32 - 10.0 - (before + 10.0) - 4.0;
        let y = 500.0;
        let at = |x: f32| slint::LogicalPosition::new(x, y);
        win.dispatch_event(WindowEvent::PointerMoved { position: at(x) });
        win.dispatch_event(WindowEvent::PointerPressed {
            position: at(x),
            button: PointerEventButton::Left,
        });
        for k in 1..=10 {
            win.dispatch_event(WindowEvent::PointerMoved {
                position: at(x + dx * k as f32 / 10.0),
            });
            frame(buf);
        }
        win.dispatch_event(WindowEvent::PointerReleased {
            position: at(x + dx),
            button: PointerEventButton::Left,
        });
        frame(buf);
        println!(
            "dragged {dx:+} px: map {before:.0} -> {:.0} px, table width {:.0}",
            ui.get_map_width(),
            ui.get_table_width()
        );
    }
}
