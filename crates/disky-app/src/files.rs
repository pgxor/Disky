//! The Largest Files and Forgotten Files pages, and moving files to the
//! Recycle Bin from them.

use std::collections::HashSet;

use disky_core::insights::{self, find_files};
use disky_core::{NONE, ROOT, Tree, units, volumes};
use slint::{ComponentHandle, SharedString};

use crate::{App, AppWindow, FileRow, colors, now_unix, trash, with_app, with_volume_root};

pub const LARGEST: i32 = 1;
pub const FORGOTTEN: i32 = 2;

/// "Not changed in over …" choices, in days.
const AGES: [(i64, &str); 4] = [
    (182, "6 months"),
    (365, "a year"),
    (730, "2 years"),
    (1095, "3 years"),
];
/// "At least …" choices.
const MINS: [(u64, &str); 3] = [
    (1 << 20, "1 MB"),
    (10 << 20, "10 MB"),
    (100 << 20, "100 MB"),
];

/// Top-level folders that belong to Windows or installed programs. Files in
/// them are hidden, or shown locked, because deleting them can break things.
const SYSTEM_DIRS: [&str; 14] = [
    "windows",
    "windows.old",
    "program files",
    "program files (x86)",
    "programdata",
    "system volume information",
    "recovery",
    "config.msi",
    "perflogs",
    "boot",
    "msocache",
    "efi",
    "intel",
    "amd",
];
const SYSTEM_FILES: [&str; 6] = [
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "bootmgr",
    "bootnxt",
    "dumpstack.log",
];

pub fn is_files_page(page: i32) -> bool {
    page == LARGEST || page == FORGOTTEN
}

/// Top-level items that are off limits: Windows and program folders, the
/// Windows swap and hibernation files, and NTFS's own `$` files and folders.
pub fn system_items(t: &Tree) -> Vec<u32> {
    t.children(ROOT)
        .filter(|&c| {
            let name = t.name(c).to_ascii_lowercase();
            name.starts_with('$')
                || if t.node(c).is_dir() {
                    SYSTEM_DIRS.contains(&name.as_str())
                } else {
                    SYSTEM_FILES.iter().any(|f| name.starts_with(f))
                }
        })
        .collect()
}

/// The top-level item a node sits under.
pub(crate) fn top_level(t: &Tree, mut n: u32) -> u32 {
    loop {
        let p = t.node(n).parent;
        if p == ROOT || p == NONE {
            return n;
        }
        n = p;
    }
}

/// Recomputes the list for the current page and filters.
pub fn refresh(ui: &AppWindow, a: &mut App) {
    ui.set_files_note(a.files_note.as_str().into());
    let Some(t) = &a.tree else {
        a.files.clear();
        ui.set_files_title(title(a.page).into());
        ui.set_files_sub("Scanning…".into());
        push_rows(ui, a);
        return;
    };
    let system = system_items(t);
    let skip: &[u32] = if a.show_system { &[] } else { &system };
    let removed = &a.removed;
    let age = AGES[a.forgotten_age.clamp(0, 3) as usize];
    let min = MINS[a.forgotten_min.clamp(0, 2) as usize];
    let count = a.cfg.files_count.max(1) as usize;
    let found = if a.page == LARGEST {
        find_files(t, ROOT, skip, count, |i, _| !removed.contains(&i))
    } else {
        let cutoff = now_unix() - age.0 * 86_400;
        find_files(t, ROOT, skip, count, |i, n| {
            n.mtime > 0 && (n.mtime as i64) < cutoff && n.size >= min.0 && !removed.contains(&i)
        })
    };

    let system: HashSet<u32> = system.into_iter().collect();
    a.locked = found
        .top
        .iter()
        .copied()
        .filter(|&f| {
            system.contains(&top_level(t, f))
                || (!a.cfg.protected.is_empty()
                    && crate::settings::is_protected(
                        &a.cfg.protected,
                        &with_volume_root(t.path(f)),
                    ))
        })
        .collect();
    let visible: HashSet<u32> = found.top.iter().copied().collect();
    a.checked
        .retain(|n| visible.contains(n) && !a.locked.contains(n));

    let drive = a.volumes.get(a.vol).map_or_else(String::new, |v| v.title());
    let hidden = if a.show_system {
        ""
    } else {
        " · Windows and program files hidden"
    };
    let sub = if a.page == LARGEST {
        format!(
            "The {} largest of {} files on {drive}{hidden}",
            units::count(found.top.len() as u64),
            units::count(found.files),
        )
    } else {
        format!(
            "{} files, {} in all, not changed in over {} and at least {} each{hidden}",
            units::count(found.files),
            units::size(found.bytes),
            age.1,
            min.1,
        )
    };
    ui.set_files_title(title(a.page).into());
    ui.set_files_sub(sub.into());
    a.files = found.top;
    push_rows(ui, a);
}

fn title(page: i32) -> &'static str {
    if page == LARGEST {
        "Largest Files"
    } else {
        "Forgotten Files"
    }
}

/// Rebuilds the rows and the selection summary from `a.files`.
pub fn push_rows(ui: &AppWindow, a: &App) {
    let rows: Vec<FileRow> = match &a.tree {
        Some(t) => {
            let now = now_unix();
            a.files
                .iter()
                .map(|&id| {
                    let n = t.node(id);
                    let name = t.name(id);
                    FileRow {
                        node: id as i32,
                        name: name.into(),
                        folder: with_volume_root(t.path(n.parent)).into(),
                        size: units::size(n.size).into(),
                        changed: if n.mtime > 0 {
                            units::ago(now - n.mtime as i64)
                        } else {
                            String::new()
                        }
                        .into(),
                        dot: colors::group_color(3, insights::kind_of(name)),
                        checked: a.checked.contains(&id),
                        locked: a.locked.contains(&id),
                    }
                })
                .collect()
        }
        None => Vec::new(),
    };
    crate::update_rows(ui.get_file_rows(), rows, |m| ui.set_file_rows(m));
    push_selection(ui, a);
}

/// The selection summary and buttons, shared by every page that deletes.
pub fn push_selection(ui: &AppWindow, a: &App) {
    let bytes: u64 = a
        .tree
        .as_ref()
        .map_or(0, |t| a.checked.iter().map(|&n| t.node(n).size).sum());
    let selectable = a.files.len() - a.locked.len();
    ui.set_files_selection(
        if a.checked.is_empty() {
            "Nothing selected. Click files to select them.".to_string()
        } else {
            format!(
                "{} selected · {}",
                units::count(a.checked.len() as u64),
                units::size(bytes)
            )
        }
        .into(),
    );
    ui.set_files_any_checked(!a.checked.is_empty());
    ui.set_files_all_checked(selectable > 0 && a.checked.len() == selectable);
    ui.set_deleting(a.deleting);
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_page_changed(move |p| {
        let ui = w.unwrap();
        with_app(|a| {
            if a.page != p && !a.deleting {
                a.checked.clear();
                a.files_note.clear();
            }
            a.page = p;
            if is_files_page(p) {
                refresh(&ui, a);
            } else if p == crate::dupes_page::PAGE {
                crate::dupes_page::push(&ui, a);
            } else if p == crate::history_page::PAGE {
                crate::history_page::refresh(&ui, a);
            } else if p == crate::recycle_page::PAGE {
                crate::recycle_page::refresh(&ui, a);
            } else if p == crate::junk_page::PAGE {
                crate::junk_page::push(&ui, a);
            } else if p == crate::space_page::PAGE {
                crate::space_page::push(&ui, a);
            } else if p == crate::settings_page::PAGE {
                crate::settings_page::push(&ui, a);
            }
        });
        if p == crate::junk_page::PAGE {
            crate::junk_page::first_scan(&ui);
        }
    });

    let w = ui.as_weak();
    ui.on_files_filters_changed(move || {
        let ui = w.unwrap();
        with_app(|a| {
            a.forgotten_age = ui.get_forgotten_age();
            a.forgotten_min = ui.get_forgotten_min();
            a.show_system = ui.get_show_system();
            refresh(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_file_toggled(move |node| {
        let ui = w.unwrap();
        with_app(|a| {
            let n = node as u32;
            if a.deleting || a.locked.contains(&n) {
                return;
            }
            if !a.checked.remove(&n) {
                a.checked.insert(n);
            }
            push_rows(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_files_check_all(move |on| {
        let ui = w.unwrap();
        with_app(|a| {
            if a.deleting {
                return;
            }
            a.checked.clear();
            if on {
                let locked = &a.locked;
                a.checked
                    .extend(a.files.iter().copied().filter(|n| !locked.contains(n)));
            }
            push_rows(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_file_opened(move |node| {
        let _ui = w.unwrap();
        with_app(|a| {
            if let Some(t) = &a.tree {
                reveal(&with_volume_root(t.path(node as u32)));
            }
        });
    });

    // Ask first.
    let w = ui.as_weak();
    ui.on_files_delete(move || {
        let ui = w.unwrap();
        let now = with_app(|a| {
            let Some(t) = &a.tree else { return false };
            if a.checked.is_empty() || a.deleting {
                return false;
            }
            let mut ids: Vec<u32> = a.checked.iter().copied().collect();
            ids.sort_unstable_by_key(|&n| std::cmp::Reverse(t.node(n).size));
            let bytes: u64 = ids.iter().map(|&n| t.node(n).size).sum();
            let count = ids.len();
            if !a.cfg.confirm_delete {
                return true;
            }
            let permanent = a.cfg.delete_permanent;
            let mut text = if permanent {
                format!(
                    "This frees about {}. They are deleted for good, not moved to the Recycle Bin, and can't be restored.\n",
                    units::size(bytes)
                )
            } else {
                format!(
                    "This frees about {}. You can restore them from the Recycle Bin until you empty it.\n",
                    units::size(bytes)
                )
            };
            for &n in ids.iter().take(5) {
                text += &format!("\n• {}  ({})", t.name(n), units::size(t.node(n).size));
            }
            if count > 5 {
                text += &format!("\n• and {} more", units::count(count as u64 - 5));
            }
            let files = if count == 1 {
                "1 file".to_string()
            } else {
                format!("{} files", units::count(count as u64))
            };
            ui.set_confirm_title(
                if permanent {
                    format!("Delete {files} permanently?")
                } else {
                    format!("Move {files} to the Recycle Bin?")
                }
                .into(),
            );
            ui.set_confirm_text(text.into());
            ui.set_confirm_button(
                if permanent { "Delete permanently" } else { "Move to Recycle Bin" }.into(),
            );
            a.dupes.link_pending = false;
            ui.set_confirm_open(true);
            false
        });
        // "Ask before deleting" is off.
        if now {
            ui.invoke_confirm_delete();
        }
    });

    let w = ui.as_weak();
    ui.on_cancel_delete(move || {
        w.unwrap().set_confirm_open(false);
        with_app(|a| a.dupes.link_pending = false);
    });

    let w = ui.as_weak();
    ui.on_confirm_delete(move || {
        let ui = w.unwrap();
        ui.set_confirm_open(false);
        let page = with_app(|a| a.page);
        if page == 0 {
            crate::map_page::confirmed(&ui);
            return;
        }
        if page == crate::recycle_page::PAGE {
            crate::recycle_page::confirmed(&ui);
            return;
        }
        if page == crate::junk_page::PAGE {
            crate::junk_page::confirmed(&ui);
            return;
        }
        if page == crate::settings_page::PAGE {
            crate::settings_page::confirmed(&ui);
            return;
        }
        if page == crate::space_page::PAGE {
            crate::space_page::confirmed(&ui);
            return;
        }
        if page == crate::dupes_page::PAGE && with_app(|a| a.dupes.link_pending) {
            crate::dupes_page::link_confirmed(&ui);
            return;
        }
        let job = with_app(|a| {
            let t = a.tree.as_ref()?;
            if a.checked.is_empty() || a.deleting {
                return None;
            }
            let ids: Vec<u32> = if a.page == crate::dupes_page::PAGE {
                // Never every copy of a file.
                crate::dupes_page::deletable(a)
            } else {
                a.checked
                    .iter()
                    .copied()
                    .filter(|n| !a.locked.contains(n))
                    .collect()
            };
            if ids.is_empty() {
                return None;
            }
            let paths: Vec<String> = ids.iter().map(|&n| with_volume_root(t.path(n))).collect();
            a.deleting = true;
            let permanent = a.cfg.delete_permanent;
            a.files_note = format!(
                "{} {} files…",
                if permanent { "Deleting" } else { "Moving" },
                units::count(ids.len() as u64)
            ) + if permanent { "" } else { " to the Recycle Bin" };
            Some((ids, paths, permanent))
        });
        let Some((ids, paths, permanent)) = job else {
            return;
        };
        ui.set_deleting(true);
        ui.set_files_note(SharedString::from(with_app(|a| a.files_note.clone())));

        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let gone = trash::remove(&paths, permanent);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                with_app(|a| finish_delete(&ui, a, &ids, &gone));
            });
        });
    });
}

fn finish_delete(ui: &AppWindow, a: &mut App, ids: &[u32], gone: &[bool]) {
    a.deleting = false;
    a.checked.clear();
    let mut freed = 0;
    let mut moved = 0u64;
    let mut gone_before = 0u64;
    if let Some(t) = &mut a.tree {
        for (&id, &g) in ids.iter().zip(gone) {
            if !t.is_alive(id) {
                continue;
            }
            if g {
                freed += t.node(id).size;
                moved += 1;
            } else if !std::path::Path::new(&with_volume_root(t.path(id))).exists() {
                // Already deleted by something else since the scan.
                gone_before += 1;
            } else {
                continue;
            }
            // Off the map and out of every total at once.
            t.remove_node(id);
            a.removed.insert(id);
        }
    }
    let failed = ids.len() as u64 - moved - gone_before;
    let mut note = if moved > 0 {
        format!(
            "{} {} {} ({}){}.",
            if a.cfg.delete_permanent {
                "Deleted"
            } else {
                "Moved"
            },
            units::count(moved),
            if moved == 1 { "file" } else { "files" },
            units::size(freed),
            if a.cfg.delete_permanent {
                " permanently"
            } else {
                " to the Recycle Bin"
            },
        )
    } else {
        String::from("Nothing was moved.")
    };
    if failed > 0 {
        note += &format!(
            " {} couldn't be moved: they may be open in another program, or the operation was cancelled.",
            units::count(failed)
        );
    }
    if gone_before > 0 {
        note += &format!(
            " {} had already been deleted since the scan.",
            units::count(gone_before)
        );
    }
    a.files_note = note.clone();
    a.banner = note;

    crate::map_page::heal(a);
    refresh_free_space(ui, a);
    crate::recycle_page::badge(ui, a);
    crate::refresh_view(ui, a);
    if a.page == crate::dupes_page::PAGE {
        crate::dupes_page::push(ui, a);
    } else {
        refresh(ui, a);
    }
}

/// Reads the drives' free space again after deleting, and shows it.
pub fn refresh_free_space(ui: &AppWindow, a: &mut App) {
    let letter = a.volumes.get(a.vol).map(|v| v.letter);
    a.volumes = volumes::list();
    a.vol = a
        .volumes
        .iter()
        .position(|v| Some(v.letter) == letter)
        .unwrap_or(0);
    crate::refresh_volumes(ui, a);
    crate::refresh_header(ui, a);
}

/// Opens File Explorer with `path` selected.
pub fn reveal(path: &str) {
    use std::os::windows::process::CommandExt;
    let _ = crate::shell::explorer()
        .raw_arg(format!("/select,\"{path}\""))
        .spawn();
}

/// Forgets everything from the last scan.
pub fn reset(ui: &AppWindow, a: &mut App) {
    a.files.clear();
    a.checked.clear();
    a.locked.clear();
    a.removed.clear();
    a.files_note.clear();
    push_rows(ui, a);
    crate::dupes_page::reset(ui, a);
}
