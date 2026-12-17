//! Opens the Disky window with sample content, then closes itself. Used to
//! measure the UI's own memory and to check the layout.
//! Arguments: `collapsed`, `nocards`, `full` set the layout toggles.
//! Examples don't get the administrator manifest, so this runs unelevated.

use slint::{Color, ModelRc, VecModel};

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args().collect();
    let has = |s: &str| args.iter().any(|a| a == s);
    let ui = AppWindow::new()?;
    ui.set_sidebar_collapsed(has("collapsed"));
    ui.set_cards_hidden(has("nocards"));
    ui.set_map_full(has("full"));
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
    let rows: Vec<RowItem> = [
        ("Windows", "39.4 GB", 0.36, 0x6A4BEF),
        ("Users", "21.2 GB", 0.19, 0x0F766E),
        ("Program Files (x86)", "16.5 GB", 0.15, 0x2563EB),
    ]
    .iter()
    .map(|(n, s, f, col)| RowItem {
        node: 0,
        name: (*n).into(),
        size: (*s).into(),
        share: *f,
        share_text: format!("{:.1}%", f * 100.0).into(),
        files: "402 K".into(),
        dot: c(*col),
        dir: true,
        selected: false,
    })
    .collect();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));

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
                        selected: i == 0,
                        other: false,
                    }
                })
                .collect();
            ui.set_tiles(ModelRc::new(VecModel::from(tiles)));
        }
    });

    slint::Timer::single_shot(std::time::Duration::from_secs(6), move || {
        if let Some(ui) = w.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    });
    ui.run()
}
