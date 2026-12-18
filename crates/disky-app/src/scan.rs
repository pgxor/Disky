//! Opening a drive: a saved scan caught up from the change journal, or a
//! fresh scan (the MFT reader, or the folder walk), then showing the result.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use disky_core::{NONE, ROOT, Tree, mft, walk};
use slint::{ComponentHandle, SharedString};

use crate::*;

/// Saves the current tree as its drive's saved scan, if live updates
/// brought it further than the saved one (see `disky_core::cache`).
pub(crate) fn save_cache(a: &mut App) {
    let (Some(t), Some(pos)) = (&a.tree, a.live.pos) else {
        return;
    };
    if !a.cfg.scan_cache || !t.has_records() || a.cache_pos == Some(pos) {
        return;
    }
    let info = disky_core::cache::Info {
        journal_id: pos.0,
        next_usn: pos.1,
        scanned: a.scanned_at,
        scan_ms: (a.scan_secs * 1000.0) as u64,
    };
    if disky_core::cache::save(t, a.tree_letter, &info).is_ok() {
        a.cache_pos = Some(pos);
    }
}

/// Scans the chosen drive, reading it afresh.
pub(crate) fn start_scan(ui: &AppWindow) {
    scan(ui, false);
}

/// Shows the chosen drive: its saved scan brought up to date from the
/// change journal if there is one that can be, else a fresh scan.
pub(crate) fn open_drive(ui: &AppWindow) {
    scan(ui, true);
}

pub(crate) fn scan(ui: &AppWindow, use_cache: bool) {
    let Some(vol) = with_app(|a| {
        if a.scanning || a.deleting || a.volumes.is_empty() {
            return None;
        }
        // Leaving a drive: keep what live updates learned about it.
        if use_cache {
            save_cache(a);
        }
        a.scanning = true;
        a.scan_gen += 1;
        live::stop(ui, a);
        a.live.pos = None;
        a.cache_pos = None;
        a.tree = None;
        a.view = ROOT;
        a.selected = NONE;
        map_page::reset(a);
        a.hits = None;
        a.banner.clear();
        let spill = a.cfg.spill.then(|| {
            let d = a.cfg.spill_dir.trim();
            (!d.is_empty()).then(|| std::path::PathBuf::from(d))
        });
        Some((
            a.volumes[a.vol].clone(),
            a.cfg.scan_method == 1,
            spill,
            a.cfg.live_updates,
            a.cfg.scan_cache,
        ))
    }) else {
        return;
    };
    let (vol, always_walk, spill, follow, cache_on) = vol;

    let ntfs = vol.fs.eq_ignore_ascii_case("NTFS") && !always_walk;
    ui.set_scanning(true);
    ui.set_progress(0.0);
    ui.set_progress_text(SharedString::from(if ntfs {
        format!("Reading the file table of {}…", vol.title())
    } else {
        format!("Scanning {}…", vol.title())
    }));
    ui.set_banner_text(SharedString::new());
    ui.set_menu_open(false);
    ui.set_rows(model(Vec::new()));
    ui.set_tiles(model(Vec::new()));
    ui.set_buckets(model(Vec::new()));
    with_app(|a| files::reset(ui, a));

    let ui_weak = ui.as_weak();
    std::thread::spawn(move || {
        let started = Instant::now();
        // The saved scan, if the journal still reaches back to it.
        if use_cache
            && ntfs
            && follow
            && cache_on
            && let Some((tree, info, journal)) = load_saved(vol.letter)
        {
            let secs = started.elapsed().as_secs_f64();
            let letter = vol.letter;
            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                with_app(|a| {
                    a.scanning = false;
                    live::start(&ui, a, journal, true);
                    a.tree = Some(tree);
                    a.tree_letter = letter;
                    a.scanned_at = info.scanned;
                    a.from_cache = true;
                    a.cache_pos = Some((info.journal_id, info.next_usn));
                    a.scan_secs = secs;
                    a.method = "saved scan";
                    shown(&ui, a, String::new());
                });
            });
            return;
        }
        let progress_ui = Mutex::new(ui_weak.clone());
        let last_pct = AtomicU32::new(u32::MAX);
        let progress = |p: f32| {
            let pct = (p * 100.0) as u32;
            if last_pct.swap(pct, Ordering::Relaxed) != pct {
                let weak = progress_ui.lock().unwrap().clone();
                let _ = weak.upgrade_in_event_loop(move |ui| ui.set_progress(p));
            }
        };

        let root_name = format!("{}:", vol.letter);
        let mut note = String::new();
        // Note the journal's position before reading the file table, so
        // nothing that changes during the scan is missed.
        let mut journal = if ntfs && follow {
            disky_core::usn::Journal::open(vol.letter).ok()
        } else {
            None
        };
        let (tree, method) = if ntfs {
            match mft::scan(vol.letter, &progress) {
                Ok(t) => (t, "NTFS file table"),
                Err(e) => {
                    note = format!(
                        "Couldn't read the file table directly ({e}), so Disky walked the folders instead. Results are complete but the scan was slower."
                    );
                    (
                        walk::scan(
                            vol.root().as_ref(),
                            &root_name,
                            vol.cluster,
                            vol.used(),
                            &progress,
                        ),
                        "folder walk",
                    )
                }
            }
        } else {
            (
                walk::scan(
                    vol.root().as_ref(),
                    &root_name,
                    vol.cluster,
                    vol.used(),
                    &progress,
                ),
                "folder walk",
            )
        };
        let mut tree = tree;
        let secs = started.elapsed().as_secs_f64();
        let scanned_at = now_unix();
        if !tree.has_records() {
            journal = None;
        }
        // Save it for the next start; the saved file then also serves as
        // the memory-mapped copy (see below).
        let mut cache_pos = None;
        if cache_on && let Some(j) = &journal {
            let (id, next) = j.position();
            let info = disky_core::cache::Info {
                journal_id: id,
                next_usn: next,
                scanned: scanned_at,
                scan_ms: (secs * 1000.0) as u64,
            };
            if disky_core::cache::save(&tree, vol.letter, &info).is_ok() {
                cache_pos = Some((id, next));
                if spill.is_some()
                    && let Ok((mapped, _)) = disky_core::cache::load(vol.letter)
                {
                    tree = mapped;
                }
            }
        }
        // Move the file data out of private memory into a mapped temp file.
        if let Some(dir) = &spill
            && !tree.is_on_disk()
            && tree.spill_to_disk_in(dir.as_deref()).is_err()
            && dir.is_some()
        {
            // The chosen folder failed (gone, or read-only): use the temp folder.
            let _ = tree.spill_to_disk();
        }
        let letter = vol.letter;

        let _ = ui_weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.scanning = false;
                if let Some(j) = journal {
                    live::start(&ui, a, j, false);
                }
                a.tree = Some(tree);
                a.tree_letter = letter;
                a.scanned_at = scanned_at;
                a.from_cache = false;
                a.cache_pos = cache_pos;
                a.scan_secs = secs;
                a.method = method;
                shown(&ui, a, note);
                history_page::record(&ui, a);
            });
        });
    });
}

/// Drive `letter`'s saved scan and the journal to bring it up to date, if
/// it can be. A damaged file is deleted; an outdated one is left to be
/// replaced by the scan that follows.
pub(crate) fn load_saved(
    letter: char,
) -> Option<(Tree, disky_core::cache::Info, disky_core::usn::Journal)> {
    let (tree, info) = match disky_core::cache::load(letter) {
        Ok(v) => v,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::InvalidData {
                disky_core::cache::remove(letter);
            }
            return None;
        }
    };
    let journal = disky_core::usn::Journal::resume(letter, info.journal_id, info.next_usn).ok()?;
    Some((tree, info, journal))
}

/// Shows a tree that just arrived (scanned or loaded).
pub(crate) fn shown(ui: &AppWindow, a: &mut App, note: String) {
    a.banner = note;
    a.view = ROOT;
    a.selected = NONE;
    map_page::reset(a);
    a.hits = None;
    if a.query.chars().count() >= a.cfg.search_min.max(1) as usize {
        run_search(a);
    }
    ui.set_scanning(false);
    refresh_view(ui, a);
    if files::is_files_page(a.page) {
        files::refresh(ui, a);
    }
    if let Some(p) = a.open_path.take() {
        go_to_path(ui, a, &p);
    }
}

/// Shows the folder at `path`, or selects the file there in its folder.
pub(crate) fn go_to_path(ui: &AppWindow, a: &mut App, path: &str) {
    let Some(t) = &a.tree else { return };
    let letter = path.chars().next().map(|c| c.to_ascii_uppercase());
    match t.find(path).filter(|_| letter == Some(a.tree_letter)) {
        Some(n) if t.node(n).is_dir() => map_page::go(ui, a, n),
        Some(n) => {
            let parent = t.node(n).parent;
            map_page::go(ui, a, parent);
            map_page::select_one(a, n);
            refresh_selection(ui, a);
            map_page::scroll_to_focus(ui, a);
        }
        None => {
            a.banner = format!("Disky couldn't find {path} on this drive.");
            refresh_header(ui, a);
        }
    }
}

// ── Refreshing the UI from state ────────────────────────────────────────
