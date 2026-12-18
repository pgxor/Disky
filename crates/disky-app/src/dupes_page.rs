//! The Duplicates page: files with identical contents, and removing extra copies.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use disky_core::dupes::{self, Candidate, FolderFile};
use disky_core::insights::{self, find_files};
use disky_core::{ROOT, Tree, units};
use slint::{ComponentHandle, SharedString};

use crate::{App, AppWindow, DupRow, colors, files, model, now_unix, with_app, with_volume_root};

pub const PAGE: i32 = 3;
/// Groups shown at once, largest waste first.
const MINS: [(u64, &str); 3] = [
    (1 << 20, "1 MB"),
    (10 << 20, "10 MB"),
    (100 << 20, "100 MB"),
];

/// Duplicate-search state kept in `App`.
#[derive(Default)]
pub struct Dupes {
    pub running: bool,
    /// Set to stop a running search.
    pub cancel: Option<Arc<AtomicBool>>,
    /// None until a search has finished.
    pub groups: Option<Vec<Vec<u32>>>,
    pub min: i32,
    pub searched_min: String,
    /// The confirm dialog is for "Replace with links".
    pub link_pending: bool,
}

/// Similar folders compared at most, and their files in all.
const FOLDER_GROUPS: usize = 300;
const FOLDER_FILES: usize = 300_000;

/// Files that may be moved: the ticked ones, but never the last copy in a group.
pub fn deletable(a: &App) -> Vec<u32> {
    let Some(groups) = &a.dupes.groups else {
        return Vec::new();
    };
    let Some(t) = &a.tree else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for g in groups {
        // Copies deleted since the search (from the Disk Map, or by another
        // program while Disky follows changes) don't count as kept.
        let alive: Vec<u32> = g.iter().copied().filter(|&n| t.is_alive(n)).collect();
        let (ticked, kept): (Vec<u32>, Vec<u32>) =
            alive.iter().partition(|n| a.checked.contains(n));
        // At least one copy that isn't deleted must still be on the disk.
        let survives = kept
            .iter()
            .any(|&n| std::path::Path::new(&crate::with_volume_root(t.path(n))).exists());
        if survives {
            out.extend(ticked);
        }
    }
    out
}

/// Rebuilds the page from the state.
pub fn push(ui: &AppWindow, a: &mut App) {
    // Files moved to the Recycle Bin leave their groups; a group of one is done.
    if let (Some(groups), Some(t)) = (&mut a.dupes.groups, &a.tree) {
        for g in groups.iter_mut() {
            g.retain(|&n| !a.removed.contains(&n) && t.is_alive(n));
        }
        groups.retain(|g| g.len() > 1);
        a.checked.retain(|&n| t.is_alive(n));
    }
    ui.set_dup_running(a.dupes.running);
    ui.set_dup_searched(a.dupes.groups.is_some());
    ui.set_dup_min(a.dupes.min);
    ui.set_files_note(a.files_note.as_str().into());

    let (Some(t), Some(groups)) = (&a.tree, &a.dupes.groups) else {
        ui.set_dup_rows(model(Vec::new()));
        ui.set_dup_sub(
            if a.tree.is_none() {
                "Waiting for the scan to finish…"
            } else {
                "Finds files with exactly the same contents, so you can keep one copy and free the rest."
            }
            .into(),
        );
        files::push_selection(ui, a);
        return;
    };

    let now = now_unix();
    let wasted: u64 = groups
        .iter()
        .map(|g| t.node(g[0]).size * (g.len() as u64 - 1))
        .sum();
    ui.set_dup_sub(
        if groups.is_empty() {
            format!("No duplicate files of {} or more.", a.dupes.searched_min)
        } else {
            format!(
                "{} sets of identical files of {} or more · {} can be freed by keeping one copy of each",
                units::count(groups.len() as u64),
                a.dupes.searched_min,
                units::size(wasted)
            )
        }
        .into(),
    );

    let mut rows: Vec<DupRow> = Vec::new();
    for (gi, g) in groups
        .iter()
        .take(a.cfg.dup_groups.max(1) as usize)
        .enumerate()
    {
        let first = t.node(g[0]);
        let name = t.name(g[0]);
        rows.push(DupRow {
            header: true,
            group: gi as i32,
            node: -1,
            name: if first.is_dir() {
                format!(
                    "{} copies of the folder {name} ({} files)",
                    g.len(),
                    units::count(first.files as u64)
                )
            } else {
                format!("{} copies of {name}", g.len())
            }
            .into(),
            folder: format!(
                "{} each · {} can be freed",
                units::size(first.size),
                units::size(first.size * (g.len() as u64 - 1))
            )
            .into(),
            size: SharedString::new(),
            changed: SharedString::new(),
            dot: colors::group_color(3, insights::kind_of(name)),
            checked: false,
        });
        for &id in g {
            let n = t.node(id);
            rows.push(DupRow {
                header: false,
                group: gi as i32,
                node: id as i32,
                name: t.name(id).into(),
                folder: with_volume_root(t.path(n.parent)).into(),
                size: units::size(n.size).into(),
                changed: if n.mtime > 0 {
                    units::ago(now - n.mtime as i64)
                } else {
                    String::new()
                }
                .into(),
                dot: colors::group_color(3, insights::kind_of(t.name(id))),
                checked: a.checked.contains(&id),
            });
        }
    }
    crate::update_rows(ui.get_dup_rows(), rows, |m| ui.set_dup_rows(m));
    files::push_selection(ui, a);
}

pub fn reset(ui: &AppWindow, a: &mut App) {
    if let Some(c) = &a.dupes.cancel {
        c.store(true, Ordering::Relaxed);
    }
    a.dupes.groups = None;
    a.dupes.running = false;
    a.dupes.cancel = None;
    push(ui, a);
}

/// Ticks every copy except the one changed longest ago in each group.
fn select_extras(a: &mut App) {
    let (Some(t), Some(groups)) = (&a.tree, &a.dupes.groups) else {
        return;
    };
    a.checked.clear();
    let policy = a.cfg.dup_keep;
    for g in groups {
        // Settings > Duplicates > "Select extra copies" keeps.
        let key = |n: u32| {
            let (m, l) = (i64::from(t.node(n).mtime), t.path(n).len() as i64);
            match policy {
                1 => (-m, l),
                2 => (l, m),
                3 => (-l, m),
                _ => (m, l),
            }
        };
        let keep = g.iter().copied().min_by_key(|&n| key(n)).unwrap_or(g[0]);
        a.checked.extend(g.iter().copied().filter(|&n| n != keep));
    }
}

fn start(ui: &AppWindow) {
    let job = with_app(|a| {
        let t = a.tree.as_ref()?;
        if a.dupes.running || a.deleting {
            return None;
        }
        let min = MINS[a.dupes.min.clamp(0, 2) as usize];
        // Candidates: files of the minimum size or more, outside Windows and
        // program folders, whose exact length is shared with another file.
        let system = files::system_items(t);
        let removed = &a.removed;
        let found = find_files(t, ROOT, &system, usize::MAX, |i, n| {
            n.logical >= min.0 && !removed.contains(&i)
        });
        let mut per_len: HashMap<u64, u32> = HashMap::new();
        for &id in &found.top {
            *per_len.entry(t.node(id).logical).or_default() += 1;
        }
        let cands: Vec<Candidate> = found
            .top
            .iter()
            .filter(|&&id| per_len[&t.node(id).logical] > 1)
            .map(|&id| Candidate {
                id,
                len: t.node(id).logical,
                path: with_volume_root(t.path(id)),
            })
            // Protected folders (Settings) are left out entirely.
            .filter(|c| !crate::settings::is_protected(&a.cfg.protected, &c.path))
            .collect();
        // Whole folders that look the same, from the scan alone; their
        // contents are compared on the worker thread.
        let protected = &a.cfg.protected;
        let skip = |i: u32| {
            i == ROOT
                || system.contains(&files::top_level(t, i))
                || crate::settings::is_protected(protected, &with_volume_root(t.path(i)))
        };
        let mut folders = Vec::new();
        let mut listed = 0;
        for g in dupes::similar_folders(t, min.0, &skip)
            .into_iter()
            .take(FOLDER_GROUPS)
        {
            let entry: Vec<(u32, Vec<FolderFile>)> =
                g.iter().map(|&f| (f, folder_files(t, f))).collect();
            listed += entry.iter().map(|e| e.1.len()).sum::<usize>();
            if listed > FOLDER_FILES {
                break;
            }
            folders.push(entry);
        }
        let readers = a.cfg.dup_threads.max(1) as usize;
        let cancel = Arc::new(AtomicBool::new(false));
        a.checked.clear();
        a.files_note.clear();
        a.dupes.running = true;
        a.dupes.cancel = Some(cancel.clone());
        a.dupes.searched_min = min.1.to_string();
        Some((cands, folders, cancel, readers))
    });
    let Some((cands, folders, cancel, readers)) = job else {
        return;
    };
    let total: u64 = cands.iter().map(|c| c.len).sum();
    ui.set_dup_progress(0.0);
    ui.set_dup_progress_text(
        format!(
            "Comparing {} files ({})…",
            units::count(cands.len() as u64),
            units::size(total)
        )
        .into(),
    );
    with_app(|a| push(ui, a));

    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let progress_ui = Mutex::new(weak.clone());
        let last = AtomicU32::new(u32::MAX);
        let progress = |p: f32| {
            let pct = (p * 100.0) as u32;
            if last.swap(pct, Ordering::Relaxed) != pct {
                let w = progress_ui.lock().unwrap().clone();
                let _ = w.upgrade_in_event_loop(move |ui| ui.set_dup_progress(p));
            }
        };
        let groups = dupes::find_with(cands, readers, &progress, &cancel);
        let ids: Vec<Vec<u32>> = groups
            .into_iter()
            .map(|g| g.into_iter().map(|c| c.id).collect())
            .collect();
        // Files already compared need no second read.
        let known: HashMap<u32, usize> = ids
            .iter()
            .enumerate()
            .flat_map(|(k, g)| g.iter().map(move |&id| (id, k)))
            .collect();
        let same_folders = dupes::identical_folders(folders, &known, &cancel);
        let cancelled = cancel.load(Ordering::Relaxed);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                // A rescan may have started meanwhile; its reset already cleared this search.
                let current = a
                    .dupes
                    .cancel
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(c, &cancel));
                if !current {
                    return;
                }
                a.dupes.running = false;
                a.dupes.cancel = None;
                a.dupes.groups = if cancelled {
                    None
                } else {
                    a.tree.as_ref().map(|t| combine(t, same_folders, ids))
                };
                if cancelled {
                    a.files_note = "Search stopped.".into();
                }
                push(&ui, a);
            });
        });
    });
}

/// Every file below folder `f`, with its path relative to `f`.
fn folder_files(t: &Tree, f: u32) -> Vec<FolderFile> {
    let base = with_volume_root(t.path(f));
    let mut out = Vec::new();
    let mut stack = vec![f];
    while let Some(i) = stack.pop() {
        for c in t.children(i) {
            let n = t.node(c);
            if n.is_dir() {
                stack.push(c);
            } else {
                let path = with_volume_root(t.path(c));
                out.push(FolderFile {
                    rel: path[base.len()..].trim_start_matches('\\').to_string(),
                    id: c,
                    path,
                    len: n.logical,
                });
            }
        }
    }
    out
}

/// Duplicate folders first-class, with the file groups: a file group whose
/// copies all lie inside duplicate folders says nothing new and is left out.
/// Largest waste first.
fn combine(t: &Tree, folders: Vec<Vec<u32>>, files: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let dup_folders: std::collections::HashSet<u32> = folders.iter().flatten().copied().collect();
    let inside = |n: u32| t.ancestors(n).iter().any(|a| dup_folders.contains(a));
    let mut all = folders;
    all.extend(
        files
            .into_iter()
            .filter(|g| dup_folders.is_empty() || !g.iter().all(|&n| inside(n))),
    );
    all.sort_by_key(|g| std::cmp::Reverse(t.node(g[0]).size * (g.len() as u64 - 1)));
    all
}

/// "Replace with links": asks first.
fn ask_link(ui: &AppWindow, a: &mut App) {
    let Some(t) = &a.tree else { return };
    let files: Vec<u32> = deletable(a)
        .into_iter()
        .filter(|&n| !t.node(n).is_dir())
        .collect();
    if files.is_empty() {
        a.files_note = "Select extra copies of files first (folders can't be linked; delete their extra copies instead).".into();
        push(ui, a);
        return;
    }
    let bytes: u64 = files.iter().map(|&n| t.node(n).size).sum();
    a.dupes.link_pending = true;
    ui.set_confirm_title(
        format!(
            "Replace {} copies with links?",
            units::count(files.len() as u64)
        )
        .into(),
    );
    ui.set_confirm_text(
        format!(
            "Each selected copy is replaced by a hard link to the copy you keep, freeing {}. \
             Every path keeps working and shows the same contents, but they become one file: \
             changing it through one path changes it everywhere. Only for files on the same drive \
             that are still identical; anything else is left alone.",
            units::size(bytes)
        )
        .into(),
    );
    ui.set_confirm_button("Replace with links".into());
    ui.set_confirm_open(true);
}

/// The confirm dialog's button, for "Replace with links".
pub fn link_confirmed(ui: &AppWindow) {
    let job = with_app(|a| {
        a.dupes.link_pending = false;
        let t = a.tree.as_ref()?;
        let groups = a.dupes.groups.as_ref()?;
        if a.deleting {
            return None;
        }
        let ticked: std::collections::HashSet<u32> = deletable(a).into_iter().collect();
        // (copy, path of the copy kept, path of the copy to replace)
        let mut pairs = Vec::new();
        for g in groups {
            let keep = g.iter().copied().find(|n| {
                !ticked.contains(n)
                    && !t.node(*n).is_dir()
                    && t.is_alive(*n)
                    && std::path::Path::new(&with_volume_root(t.path(*n))).is_file()
            });
            let Some(keep) = keep else { continue };
            let keep_path = with_volume_root(t.path(keep));
            for &n in g
                .iter()
                .filter(|n| ticked.contains(n) && !t.node(**n).is_dir())
            {
                pairs.push((n, keep_path.clone(), with_volume_root(t.path(n))));
            }
        }
        if pairs.is_empty() {
            return None;
        }
        a.deleting = true;
        a.files_note = format!("Linking {} copies…", units::count(pairs.len() as u64));
        push(ui, a);
        Some(pairs)
    });
    let Some(pairs) = job else {
        with_app(|a| push(ui, a));
        return;
    };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut linked: Vec<u32> = Vec::new();
        let (mut freed, mut failed) = (0u64, Vec::new());
        for (n, keep, dup) in &pairs {
            match dupes::link_copy(keep, dup) {
                Ok(b) => {
                    linked.push(*n);
                    freed += b;
                }
                Err(e) => failed.push(format!("{dup}: {e}")),
            }
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.deleting = false;
                if let Some(t) = a.tree.as_mut() {
                    for &n in &linked {
                        // The space is shared now; the copy takes none of its own.
                        t.set_disk_size(n, 0);
                    }
                }
                for n in &linked {
                    a.checked.remove(n);
                    a.removed.insert(*n);
                }
                a.files_note = format!(
                    "Replaced {} copies with links, freeing {}.{}",
                    units::count(linked.len() as u64),
                    units::size(freed),
                    match failed.len() {
                        0 => String::new(),
                        1 => format!(" Left alone: {}", failed[0]),
                        k => format!(" {k} were left alone, for example {}", failed[0]),
                    }
                );
                files::refresh_free_space(&ui, a);
                push(&ui, a);
            });
        });
    });
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_dup_link(move || {
        let ui = w.unwrap();
        with_app(|a| {
            if !a.deleting && !a.dupes.running {
                ask_link(&ui, a);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_dup_find(move || start(&w.unwrap()));

    let w = ui.as_weak();
    ui.on_dup_cancel(move || {
        let _ui = w.unwrap();
        with_app(|a| {
            if let Some(c) = &a.dupes.cancel {
                c.store(true, Ordering::Relaxed);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_dup_min_changed(move |m| {
        let _ui = w.unwrap();
        with_app(|a| a.dupes.min = m);
    });

    let w = ui.as_weak();
    ui.on_dup_toggled(move |node| {
        let ui = w.unwrap();
        with_app(|a| {
            let n = node as u32;
            if a.deleting || n == u32::MAX {
                return;
            }
            if a.checked.remove(&n) {
                a.files_note.clear();
            } else {
                // Refuse to tick the last unticked copy of a file.
                let group = a
                    .dupes
                    .groups
                    .as_ref()
                    .and_then(|gs| gs.iter().find(|g| g.contains(&n)));
                let others_kept = group.is_some_and(|g| {
                    g.iter().any(|&o| o != n && !a.checked.contains(&o))
                });
                if others_kept {
                    a.checked.insert(n);
                    a.files_note.clear();
                } else {
                    a.files_note =
                        "Disky keeps at least one copy of every file, so the last copy can't be selected."
                            .into();
                }
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_dup_select_extras(move || {
        let ui = w.unwrap();
        with_app(|a| {
            if !a.deleting {
                select_extras(a);
                a.files_note.clear();
                push(&ui, a);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_dup_clear(move || {
        let ui = w.unwrap();
        with_app(|a| {
            if !a.deleting {
                a.checked.clear();
                push(&ui, a);
            }
        });
    });
}
