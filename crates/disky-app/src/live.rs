//! Keeps the scanned tree current after a scan by following the drive's
//! NTFS change journal (see `disky_core::usn`). A worker thread reads the
//! journal every two seconds and hands the changes to the UI thread, which
//! edits the tree in place and redraws.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use disky_core::usn::{Change, Journal};
use disky_core::{NONE, ROOT, volumes};
use slint::ComponentHandle;

use crate::{App, AppWindow, with_app};

const EVERY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Live {
    /// Set to stop the current journal thread.
    stop: Option<Arc<AtomicBool>>,
    /// Changes applied since the scan.
    pub changes: u64,
}

impl Live {
    pub fn running(&self) -> bool {
        self.stop.is_some()
    }
}

/// Stops following the journal (a new scan, another drive, or Settings).
pub fn stop(ui: &AppWindow, a: &mut App) {
    if let Some(s) = a.live.stop.take() {
        s.store(true, Ordering::Relaxed);
    }
    ui.set_live(false);
}

/// Starts following `journal` for the tree just scanned.
pub fn start(ui: &AppWindow, a: &mut App, mut journal: Journal) {
    stop(ui, a);
    let flag = Arc::new(AtomicBool::new(false));
    a.live.stop = Some(flag.clone());
    a.live.changes = 0;
    ui.set_live(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        loop {
            // Sleep in short steps so stopping is quick.
            for _ in 0..20 {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(EVERY / 20);
            }
            let result = journal.read();
            let failed = result.is_err();
            if matches!(&result, Ok(c) if c.is_empty()) {
                continue;
            }
            let flag2 = flag.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| match result {
                Ok(changes) => apply(&ui, &flag2, changes),
                Err(e) => lost(&ui, &flag2, &e.to_string()),
            });
            if failed {
                return;
            }
        }
    });
}

fn lost(ui: &AppWindow, flag: &AtomicBool, why: &str) {
    if flag.load(Ordering::Relaxed) {
        return;
    }
    with_app(|a| {
        stop(ui, a);
        a.banner = format!(
            "Disky stopped following changes on this drive ({why}). Rescan to see it as it is now."
        );
        crate::refresh_header(ui, a);
        crate::refresh_status(ui, a);
    });
}

fn apply(ui: &AppWindow, flag: &AtomicBool, changes: Vec<Change>) {
    // A rescan or another drive started since this was read.
    if flag.load(Ordering::Relaxed) {
        return;
    }
    with_app(|a| {
        let Some(t) = a.tree.as_mut() else { return };
        let mut changed = 0u64;
        let mut full = false;
        for c in changes {
            let r = match c {
                Change::Gone { record } => Ok(t.live_remove(record)),
                Change::Upsert {
                    record,
                    parent,
                    name,
                    dir,
                    size,
                    logical,
                    mtime,
                } => t.live_upsert(record, parent, &name, dir, size, logical, mtime),
            };
            match r {
                Ok(true) => changed += 1,
                Ok(false) => {}
                Err(_) => {
                    full = true;
                    break;
                }
            }
        }
        if full {
            stop(ui, a);
            a.banner = "So much has changed since the scan that Disky stopped following changes. Rescan to see the drive as it is now.".into();
        }
        if changed == 0 && !full {
            return;
        }
        a.live.changes += changed;

        // Anything shown may have been deleted.
        let t = a.tree.as_ref().unwrap();
        if t.is_gone(a.view) || t.ancestors(a.view).first() != Some(&ROOT) {
            a.view = ROOT;
        }
        if a.selected != NONE
            && (t.is_gone(a.selected) || t.ancestors(a.selected).first() != Some(&ROOT))
        {
            a.selected = NONE;
        }
        if let Some(h) = &mut a.hits {
            h.retain(|&n| !t.is_gone(n));
        }
        let stale_files = a.files.iter().any(|&n| t.is_gone(n));

        // Free space changed too.
        let letter = a.volumes.get(a.vol).map(|v| v.letter);
        a.volumes = volumes::list();
        a.vol = a
            .volumes
            .iter()
            .position(|v| Some(v.letter) == letter)
            .unwrap_or(0);
        crate::refresh_volumes(ui, a);
        if a.page == 0 {
            crate::refresh_view(ui, a);
        } else {
            crate::refresh_header(ui, a);
            crate::refresh_status(ui, a);
            if stale_files && crate::files::is_files_page(a.page) {
                crate::files::refresh(ui, a);
            }
        }
    });
}
