//! The Recycle Bin page: what you've deleted, on every drive, with restore,
//! permanent delete and empty.

use disky_core::recycle::{self, Item};
use disky_core::{insights, units, volumes};
use slint::{ComponentHandle, SharedString};

use crate::{App, AppWindow, BinRow, admin, colors, model, now_unix, with_app};

pub const PAGE: i32 = 7;

/// What the confirmation dialog will do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    None,
    Delete,
    Empty,
}

fn letters(a: &App) -> Vec<char> {
    a.volumes.iter().map(|v| v.letter).collect()
}

/// Re-reads the Recycle Bin and rebuilds the page and the sidebar badge.
pub fn refresh(ui: &AppWindow, a: &mut App) {
    a.bin = match admin::current_user_sid() {
        Some(sid) => recycle::list(&letters(a), &sid),
        None => Vec::new(),
    };
    // Selections are positions in the list, so they don't survive a reload.
    a.checked.clear();
    push(ui, a);
}

/// Re-reads the Recycle Bin for the sidebar's size badge only.
pub fn badge(ui: &AppWindow, a: &mut App) {
    if a.page == PAGE {
        return;
    }
    if !a.cfg.bin_badge {
        ui.set_bin_badge(SharedString::new());
        return;
    }
    a.bin = admin::current_user_sid()
        .map(|sid| recycle::list(&letters(a), &sid))
        .unwrap_or_default();
    let all = total(&a.bin);
    ui.set_bin_badge(
        if a.bin.is_empty() {
            String::new()
        } else {
            units::size(all)
        }
        .into(),
    );
}

fn total(items: &[Item]) -> u64 {
    items.iter().map(|i| i.size).sum()
}

fn checked_items(a: &App) -> Vec<Item> {
    let mut idx: Vec<u32> = a.checked.iter().copied().collect();
    idx.sort_unstable();
    idx.iter()
        .filter_map(|&i| a.bin.get(i as usize).cloned())
        .collect()
}

pub fn push(ui: &AppWindow, a: &App) {
    let now = now_unix();
    let rows: Vec<BinRow> = a
        .bin
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let (folder, name) = it
                .original
                .rsplit_once('\\')
                .unwrap_or(("", it.original.as_str()));
            let folder = if folder.len() == 2 {
                format!("{folder}\\")
            } else {
                folder.to_string()
            };
            BinRow {
                index: i as i32,
                name: name.into(),
                folder: folder.into(),
                size: units::size(it.size).into(),
                deleted: units::ago(now - it.deleted).into(),
                dot: if it.is_dir {
                    colors::hex(colors::EMPTY_FOLDER)
                } else {
                    colors::group_color(3, insights::kind_of(name))
                },
                dir: it.is_dir,
                checked: a.checked.contains(&(i as u32)),
            }
        })
        .collect();
    ui.set_bin_rows(model(rows));

    let all = total(&a.bin);
    let drives = {
        let mut d: Vec<char> = a
            .bin
            .iter()
            .filter_map(|i| i.original.chars().next())
            .collect();
        d.sort_unstable();
        d.dedup();
        d.len()
    };
    ui.set_bin_sub(
        if a.bin.is_empty() {
            "Your Recycle Bin is empty.".to_string()
        } else {
            format!(
                "{} {} · {} on {} {} · only your own deleted files are shown",
                units::count(a.bin.len() as u64),
                if a.bin.len() == 1 { "item" } else { "items" },
                units::size(all),
                drives,
                if drives == 1 { "drive" } else { "drives" }
            )
        }
        .into(),
    );
    ui.set_bin_badge(
        if a.bin.is_empty() {
            String::new()
        } else {
            units::size(all)
        }
        .into(),
    );
    ui.set_bin_count(a.bin.len() as i32);

    let sel = checked_items(a);
    ui.set_files_selection(
        if sel.is_empty() {
            "Nothing selected. Click items to select them.".to_string()
        } else {
            format!(
                "{} selected · {}",
                units::count(sel.len() as u64),
                units::size(total(&sel))
            )
        }
        .into(),
    );
    ui.set_files_any_checked(!sel.is_empty());
    ui.set_files_all_checked(!a.bin.is_empty() && sel.len() == a.bin.len());
    ui.set_files_note(a.files_note.as_str().into());
    ui.set_deleting(a.deleting);
}

/// Runs `job` on a background thread, then shows its message and reloads.
fn run(ui: &AppWindow, busy: &str, job: impl FnOnce() -> String + Send + 'static) {
    let started = with_app(|a| {
        if a.deleting {
            return false;
        }
        a.deleting = true;
        a.files_note = busy.to_string();
        push(ui, a);
        true
    });
    if !started {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let note = job();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.deleting = false;
                a.checked.clear();
                a.files_note = note;
                // Free space changed (or will, for restores on other drives).
                let letter = a.volumes.get(a.vol).map(|v| v.letter);
                a.volumes = volumes::list();
                a.vol = a
                    .volumes
                    .iter()
                    .position(|v| Some(v.letter) == letter)
                    .unwrap_or(0);
                crate::refresh_volumes(&ui, a);
                crate::refresh_header(&ui, a);
                refresh(&ui, a);
            });
        });
    });
}

/// Tells File Explorer a folder changed, so open windows update.
fn notify(dir: &std::path::Path) {
    use windows_sys::Win32::UI::Shell::{SHCNE_UPDATEDIR, SHCNF_PATHW, SHChangeNotify};
    let w: Vec<u16> = dir
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        SHChangeNotify(
            SHCNE_UPDATEDIR as i32,
            SHCNF_PATHW,
            w.as_ptr().cast(),
            std::ptr::null(),
        )
    };
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "item" } else { "items" }
}

fn restore(ui: &AppWindow) {
    let items = with_app(|a| checked_items(a));
    if items.is_empty() {
        return;
    }
    run(ui, "Restoring…", move || {
        let mut ok = 0;
        let mut renamed = 0;
        let mut failed = Vec::new();
        for it in &items {
            match recycle::restore(it) {
                Ok(p) => {
                    ok += 1;
                    if p.to_string_lossy() != it.original {
                        renamed += 1;
                    }
                    if let Some(parent) = p.parent() {
                        notify(parent);
                    }
                    if let Some(bin) = it.info.parent() {
                        notify(bin);
                    }
                }
                Err(e) => failed.push(format!("{} ({e})", it.original)),
            }
        }
        let mut note = format!("Restored {} {} to where they came from.", ok, plural(ok));
        if renamed > 0 {
            note += &format!(
                " {renamed} got \"(restored)\" added to the name, because something else is in their place now."
            );
        }
        if !failed.is_empty() {
            note += &format!(" Couldn't restore {}: {}", failed.len(), failed.join("; "));
        }
        note
    });
}

fn purge(ui: &AppWindow, items: Vec<Item>) {
    run(ui, "Deleting permanently…", move || {
        let mut ok = 0;
        let mut freed = 0;
        let mut failed = 0;
        for it in &items {
            match recycle::purge(it) {
                Ok(()) => {
                    ok += 1;
                    freed += it.size;
                    if let Some(bin) = it.info.parent() {
                        notify(bin);
                    }
                }
                Err(_) => failed += 1,
            }
        }
        let mut note = format!(
            "Permanently deleted {} {}, freeing {}. Rescan to update the Disk Map.",
            ok,
            plural(ok),
            units::size(freed)
        );
        if failed > 0 {
            note += &format!(" {failed} couldn't be deleted; they may be in use.");
        }
        note
    });
}

fn empty(ui: &AppWindow, size: u64) {
    run(ui, "Emptying the Recycle Bin…", move || {
        use windows_sys::Win32::UI::Shell::{
            SHERB_NOCONFIRMATION, SHERB_NOSOUND, SHEmptyRecycleBinW,
        };
        // Windows empties every drive's Recycle Bin for this user, showing its own progress.
        let hr = unsafe {
            SHEmptyRecycleBinW(
                std::ptr::null_mut(),
                std::ptr::null(),
                SHERB_NOCONFIRMATION | SHERB_NOSOUND,
            )
        };
        if hr >= 0 {
            format!(
                "Emptied the Recycle Bin, freeing {}. Rescan to update the Disk Map.",
                units::size(size)
            )
        } else {
            format!(
                "Windows couldn't empty the Recycle Bin (error 0x{:08X}).",
                hr as u32
            )
        }
    });
}

/// The confirmation dialog's button was pressed.
pub fn confirmed(ui: &AppWindow) {
    let (action, items, size) = with_app(|a| {
        let action = std::mem::take(&mut a.bin_action);
        (action, checked_items(a), total(&a.bin))
    });
    match action {
        Action::Delete if !items.is_empty() => purge(ui, items),
        Action::Empty => empty(ui, size),
        _ => {}
    }
}

fn ask(ui: &AppWindow, title: String, text: String, button: &str) {
    ui.set_confirm_title(title.into());
    ui.set_confirm_text(text.into());
    ui.set_confirm_button(button.into());
    ui.set_confirm_open(true);
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_bin_toggled(move |i| {
        let ui = w.unwrap();
        with_app(|a| {
            if a.deleting || i < 0 {
                return;
            }
            let i = i as u32;
            if !a.checked.remove(&i) {
                a.checked.insert(i);
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_bin_check_all(move |on| {
        let ui = w.unwrap();
        with_app(|a| {
            if a.deleting {
                return;
            }
            a.checked.clear();
            if on {
                a.checked.extend(0..a.bin.len() as u32);
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_bin_refresh(move || {
        let ui = w.unwrap();
        with_app(|a| {
            if !a.deleting {
                a.files_note.clear();
                refresh(&ui, a);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_bin_restore(move || restore(&w.unwrap()));

    let w = ui.as_weak();
    ui.on_bin_delete(move || {
        let ui = w.unwrap();
        let ask_for = with_app(|a| {
            let items = checked_items(a);
            if items.is_empty() || a.deleting {
                return None;
            }
            a.bin_action = Action::Delete;
            let mut text = format!(
                "This frees {} and can't be undone: the files won't be in the Recycle Bin any more.\n",
                units::size(total(&items))
            );
            for it in items.iter().take(5) {
                let name = it.original.rsplit('\\').next().unwrap_or(&it.original);
                text += &format!("\n• {name}  ({})", units::size(it.size));
            }
            if items.len() > 5 {
                text += &format!("\n• and {} more", units::count(items.len() as u64 - 5));
            }
            Some((
                format!(
                    "Permanently delete {} {}?",
                    units::count(items.len() as u64),
                    plural(items.len())
                ),
                text,
            ))
        });
        if let Some((title, text)) = ask_for {
            ask(&ui, title, text, "Delete permanently");
        }
    });

    let w = ui.as_weak();
    ui.on_bin_empty(move || {
        let ui = w.unwrap();
        let ask_for = with_app(|a| {
            if a.bin.is_empty() || a.deleting {
                return None;
            }
            a.bin_action = Action::Empty;
            Some(format!(
                "All {} {} ({}) will be deleted for good. This can't be undone.",
                units::count(a.bin.len() as u64),
                plural(a.bin.len()),
                units::size(total(&a.bin))
            ))
        });
        if let Some(text) = ask_for {
            ask(
                &ui,
                "Empty the Recycle Bin?".into(),
                text,
                "Empty Recycle Bin",
            );
        }
    });
}
