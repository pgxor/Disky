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
