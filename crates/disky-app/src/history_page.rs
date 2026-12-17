//! The History page: a snapshot of folder sizes is saved after every scan,
//! and any two scans of a drive can be compared to see what grew.

use std::path::PathBuf;

use disky_core::history::{self, Snapshot};
use disky_core::{NONE, ROOT, Tree, units};
use slint::{ComponentHandle, SharedString};

use crate::{App, AppWindow, HistBar, HistRow, model, with_app};

pub const PAGE: i32 = 4;
/// Bars in the chart: the most recent scans.
const MAX_ROWS: usize = 300;

/// Where a drive's history lives: %LOCALAPPDATA%\Disky\history\C.txt.
fn file_for(letter: char) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(base)
            .join("Disky")
            .join("history")
            .join(format!("{letter}.txt")),
    )
}

/// Local date and time of a Unix time: (day, month, year, hour, minute).
fn local(unix: i64) -> (u16, u16, u16, u16, u16) {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ticks = (unix.max(0) as u64 + 11_644_473_600) * 10_000_000;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    let mut loc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc);
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc) == 0 {
            loc = utc;
        }
    }
    (loc.wDay, loc.wMonth, loc.wYear, loc.wHour, loc.wMinute)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn month(m: u16) -> &'static str {
    MONTHS[(m.clamp(1, 12) - 1) as usize]
}

/// "10 Dec 2026, 14:02"
fn long_date(unix: i64) -> String {
    let (d, m, y, h, min) = local(unix);
    format!("{d} {} {y}, {h:02}:{min:02}", month(m))
}

/// "10 Dec"
fn short_date(unix: i64) -> String {
    let (d, m, ..) = local(unix);
    format!("{d} {}", month(m))
}

/// "+2.10 GB" / "−512 MB" / "no change"
fn signed(delta: i64) -> String {
    match delta {
        0 => "no change".into(),
        d if d > 0 => format!("+{}", units::size(d as u64)),
        d => format!("−{}", units::size(d.unsigned_abs())),
    }
}

/// Saves a snapshot of the scan that just finished, in the background.
pub fn record(ui: &AppWindow, a: &App) {
    let (Some(t), Some(v)) = (&a.tree, a.volumes.get(a.vol)) else {
        return;
    };
    let Some(file) = file_for(v.letter) else {
        return;
    };
    if !a.cfg.hist_record {
        return;
    }
    let snap = history::snapshot_with(
        t,
        crate::now_unix(),
        v.used(),
        v.total,
        a.cfg.hist_depth.clamp(1, 6) as usize,
        a.cfg.hist_min_mb.max(1) as u64 * (1 << 20),
    );
    let keep = a.cfg.hist_keep.max(1) as usize;
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let saved = history::append_keep(&file, &snap, keep).is_ok();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                if saved {
                    a.hist_base = None;
                }
                if a.page == PAGE {
                    refresh(&ui, a);
                }
            });
        });
    });
}

/// Reloads the drive's history from disk and rebuilds the page. Nothing is
/// kept in memory between visits.
pub fn refresh(ui: &AppWindow, a: &mut App) {
    let vol = a.volumes.get(a.vol);
    let title = vol.map_or_else(String::new, |v| v.title());
    let all: Vec<Snapshot> = vol
        .and_then(|v| file_for(v.letter))
        .map(|f| history::load(&f))
        .unwrap_or_default();

    ui.set_hist_title(format!("History of {title}").into());
    ui.set_hist_count(all.len() as i32);
    let Some(latest) = all.last() else {
        ui.set_hist_sub("No scans saved yet. Disky saves one after every scan.".into());
        ui.set_hist_bars(model(Vec::new()));
        ui.set_hist_rows(model(Vec::new()));
        return;
    };
    ui.set_hist_sub(
        format!(
            "{} {} saved since {} · kept on this PC in %LOCALAPPDATA%\\Disky",
            units::count(all.len() as u64),
            if all.len() == 1 { "scan" } else { "scans" },
            long_date(all[0].time)
        )
        .into(),
    );

    // The scan to compare the latest with: the chosen one, or the one before.
    let base_idx = a
        .hist_base
        .and_then(|t| all.iter().position(|s| s.time == t))
        .filter(|&i| i + 1 < all.len())
        .unwrap_or(all.len().saturating_sub(2));

    // Chart: change in used space at each scan, against the scan before it.
    let start = all.len().saturating_sub(a.cfg.hist_bars.max(1) as usize);
    let deltas: Vec<i64> = (start..all.len())
        .map(|i| {
            if i == 0 {
                0
            } else {
                all[i].used as i64 - all[i - 1].used as i64
            }
        })
        .collect();
    let max = deltas
        .iter()
        .map(|d| d.unsigned_abs())
        .max()
        .unwrap_or(0)
        .max(1) as f32;
    let bars: Vec<HistBar> = (start..all.len())
        .zip(&deltas)
        .map(|(i, &d)| {
            let s = &all[i];
            let change = if i == 0 {
                "first scan".to_string()
            } else {
                format!("{} since the scan before", signed(d))
            };
            HistBar {
                value: d as f32 / max,
                label: short_date(s.time).into(),
                info: format!(
                    "{} · {} used · {change}",
                    long_date(s.time),
                    units::size(s.used)
                )
                .into(),
                first: i == 0,
                selected: i == base_idx && all.len() > 1,
                latest: i + 1 == all.len(),
                index: i as i32,
            }
        })
        .collect();
    ui.set_hist_bars(model(bars));
    ui.set_hist_used(units::size(latest.used).into());
    ui.set_hist_used_sub(
        format!(
            "of {} · {}",
            units::size(latest.total),
            short_date(latest.time)
        )
        .into(),
    );

    if all.len() < 2 {
        ui.set_hist_change("—".into());
        ui.set_hist_change_label("Change".into());
        ui.set_hist_change_sub("needs a second scan".into());
        ui.set_hist_compare(SharedString::new());
        ui.set_hist_rows(model(Vec::new()));
        return;
    }
    let base = &all[base_idx];
    let d = latest.used as i64 - base.used as i64;
    ui.set_hist_change(signed(d).into());
    ui.set_hist_change_label(format!("Change since {}", short_date(base.time)).into());
    ui.set_hist_change_sub(
        format!("{} → {}", units::size(base.used), units::size(latest.used)).into(),
    );
    ui.set_hist_grew(d > 0);
    ui.set_hist_compare(
        format!(
            "Folders that changed between {} and {}",
            long_date(base.time),
            long_date(latest.time)
        )
        .into(),
    );

    let changes = history::compare(
        base,
        latest,
        a.cfg.hist_min_change_mb.max(1) as u64 * (1 << 20),
    );
    let top = changes
        .first()
        .map_or(1, |c| c.delta().unsigned_abs())
        .max(1) as f32;
    let letter = vol.map_or('C', |v| v.letter);
    let size_or_dash = |s: Option<u64>| s.map_or("under 10 MB".to_string(), units::size);
    let rows: Vec<HistRow> = changes
        .iter()
        .take(MAX_ROWS)
        .map(|c| HistRow {
            path: format!("{letter}:\\{}", c.path).into(),
            before: size_or_dash(c.before).into(),
            after: size_or_dash(c.after).into(),
            change: signed(c.delta()).into(),
            grew: c.delta() > 0,
            share: c.delta().unsigned_abs() as f32 / top,
        })
        .collect();
    ui.set_hist_rows(model(rows));
}

/// The node for "C:\Users\me", if it's in the current scan.
fn find_path(t: &Tree, path: &str) -> Option<u32> {
    let rest = path.split_once(":\\").map_or(path, |x| x.1);
    let mut node = ROOT;
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        node = t
            .children(node)
            .find(|&c| t.name(c).eq_ignore_ascii_case(part))?;
    }
    Some(node)
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_hist_bar_clicked(move |i| {
        let ui = w.unwrap();
        with_app(|a| {
            let Some(file) = a.volumes.get(a.vol).and_then(|v| file_for(v.letter)) else {
                return;
            };
            let all = history::load(&file);
            if let Some(s) = all.get(i as usize)
                && (i as usize) + 1 < all.len()
            {
                a.hist_base = Some(s.time);
                refresh(&ui, a);
            }
        });
    });

    // Double-clicking a folder opens it on the Disk Map.
    let w = ui.as_weak();
    ui.on_hist_opened(move |path| {
        let ui = w.unwrap();
        let found = with_app(|a| {
            let node = a.tree.as_ref().and_then(|t| find_path(t, &path))?;
            a.view = node;
            a.selected = NONE;
            crate::refresh_view(&ui, a);
            Some(())
        });
        if found.is_some() {
            ui.set_page(0);
        }
    });
}
