//! The Disk Map page's table and map: back and forward, sorting, selecting
//! several items, the right-click menu, keyboard control, and deleting
//! files and folders.

use std::cmp::Reverse;
use std::collections::HashSet;

use disky_core::{NONE, ROOT, Tree, units};
use slint::platform::Key;
use slint::{ComponentHandle, SharedString};

use crate::{
    App, AppWindow, MenuEntry, files, model, settings, shell, trash, with_app, with_volume_root,
};

/// How many places Back remembers.
const HISTORY: usize = 64;
/// Rows that Page Up and Page Down move by.
const PAGE_ROWS: usize = 12;

pub struct Nav {
    pub back: Vec<u32>,
    pub fwd: Vec<u32>,
    /// The selected items, highlighted in the table and on the map.
    /// `App::selected` is the one the keyboard moves from.
    pub marked: HashSet<u32>,
    /// Where Shift+click and Shift+arrows extend from.
    anchor: u32,
    /// Table order: 0 size, 1 name, 2 the last column (files).
    pub sort: i32,
    pub desc: bool,
    /// A short message for the table's footer, until the next click.
    pub note: String,
    /// What the open menu acts on.
    menu: Vec<u32>,
    /// What the confirm dialog will delete, and whether for good.
    pending: Option<(Vec<u32>, bool)>,
    scroll_tick: i32,
}

impl Default for Nav {
    fn default() -> Self {
        Nav {
            back: Vec::new(),
            fwd: Vec::new(),
            marked: HashSet::new(),
            anchor: NONE,
            sort: 0,
            desc: true,
            note: String::new(),
            menu: Vec::new(),
            pending: None,
            scroll_tick: 0,
        }
    }
}

/// A new scan: the old places mean nothing any more. The sort stays.
pub fn reset(a: &mut App) {
    let (sort, desc) = (a.nav.sort, a.nav.desc);
    a.nav = Nav {
        sort,
        desc,
        ..Default::default()
    };
}

/// After live changes: forget anything that was deleted.
pub fn heal(a: &mut App) {
    let Some(t) = &a.tree else { return };
    if !t.is_alive(a.view) {
        a.view = ROOT;
    }
    if a.selected != NONE && !t.is_alive(a.selected) {
        a.selected = NONE;
    }
    a.nav.marked.retain(|&n| t.is_alive(n));
    a.nav.back.retain(|&n| t.is_alive(n));
    a.nav.fwd.retain(|&n| t.is_alive(n));
    if let Some(h) = &mut a.hits {
        h.retain(|&n| t.is_alive(n));
    }
}

pub fn select_one(a: &mut App, n: u32) {
    a.selected = n;
    a.nav.anchor = n;
    a.nav.marked.clear();
    if n != NONE {
        a.nav.marked.insert(n);
    }
}

pub fn clear_marks(a: &mut App) {
    a.nav.marked.clear();
    a.nav.anchor = NONE;
    a.selected = NONE;
}

// ── Going places ────────────────────────────────────────────────────────

/// Shows folder `to`. Going up selects the folder you came from.
fn show(ui: &AppWindow, a: &mut App, to: u32) {
    let from = a.view;
    a.view = to;
    a.nav.note.clear();
    let came_from = a.tree.as_ref().and_then(|t| {
        let chain = t.ancestors(from);
        let at = chain.iter().position(|&n| n == to)?;
        chain.get(at + 1).copied()
    });
    select_one(a, came_from.unwrap_or(NONE));
    crate::refresh_view(ui, a);
    scroll_to_focus(ui, a);
}

/// Opens folder `to`, remembering where we were for Back.
pub fn go(ui: &AppWindow, a: &mut App, to: u32) {
    let ok = a
        .tree
        .as_ref()
        .is_some_and(|t| t.is_alive(to) && t.node(to).is_dir());
    if !ok || to == a.view {
        return;
    }
    a.nav.back.push(a.view);
    if a.nav.back.len() > HISTORY {
        a.nav.back.remove(0);
    }
    a.nav.fwd.clear();
    show(ui, a, to);
}

pub fn go_up(ui: &AppWindow, a: &mut App) {
    let Some(t) = &a.tree else { return };
    let parent = t.node(a.view).parent;
    if parent != NONE {
        go(ui, a, parent);
    }
}

/// Back (or Forward), skipping places deleted since.
pub fn step(ui: &AppWindow, a: &mut App, forward: bool) {
    loop {
        let next = if forward {
            a.nav.fwd.pop()
        } else {
            a.nav.back.pop()
        };
        let Some(n) = next else { return };
        let alive = a.tree.as_ref().is_some_and(|t| t.is_alive(n));
        if alive && n != a.view {
            if forward {
                a.nav.back.push(a.view);
            } else {
                a.nav.fwd.push(a.view);
            }
            show(ui, a, n);
            return;
        }
    }
}

// ── Selecting ───────────────────────────────────────────────────────────

/// A click on a row (or a Ctrl+click on a tile).
pub fn click(ui: &AppWindow, a: &mut App, n: u32, ctrl: bool, shift: bool) {
    // Node numbers come from the UI: never trust one that isn't in the tree.
    if !a.tree.as_ref().is_some_and(|t| t.is_alive(n)) {
        return;
    }
    a.nav.note.clear();
    if ctrl {
        if !a.nav.marked.remove(&n) {
            a.nav.marked.insert(n);
        }
        a.selected = n;
        a.nav.anchor = n;
    } else if shift && a.nav.anchor != NONE {
        extend(a, n);
    } else {
        select_one(a, n);
    }
    crate::refresh_selection(ui, a);
}

/// Selects every row from the anchor to `n`.
fn extend(a: &mut App, n: u32) {
    let Some(t) = &a.tree else { return };
    let ids = crate::table_ids(a, t);
    let (Some(from), Some(to)) = (
        ids.iter().position(|&x| x == a.nav.anchor),
        ids.iter().position(|&x| x == n),
    ) else {
        select_one(a, n);
        return;
    };
    let (lo, hi) = (from.min(to), from.max(to));
    a.nav.marked = ids[lo..=hi].iter().copied().collect();
    a.selected = n;
}

/// A double-click, or Enter: opens a folder, or a file with its program.
/// A file listed away from its folder (search, the Age and Kind lists) is
/// shown in its folder first.
pub fn opened(ui: &AppWindow, a: &mut App, n: u32) {
    let Some(t) = &a.tree else { return };
    if !t.is_alive(n) {
        return;
    }
    let node = *t.node(n);
    if node.is_dir() {
        if node.first_child != NONE {
            go(ui, a, n);
        }
        return;
    }
    if node.parent != a.view || a.hits.is_some() {
        go(ui, a, node.parent);
        select_one(a, n);
        crate::refresh_selection(ui, a);
        scroll_to_focus(ui, a);
    } else {
        shell::open(&with_volume_root(t.path(n)));
    }
}

pub fn sort_by(ui: &AppWindow, a: &mut App, key: i32) {
    if a.nav.sort == key {
        a.nav.desc = !a.nav.desc;
    } else {
        a.nav.sort = key;
        // Names read A to Z first; sizes and counts largest first.
        a.nav.desc = key != 1;
    }
    crate::refresh_rows(ui, a);
    scroll_to_focus(ui, a);
}

/// Orders the table's items.
pub fn sort(a: &App, t: &Tree, ids: &mut [u32]) {
    let nodes = t.all();
    match a.nav.sort {
        1 => ids.sort_by(|&x, &y| {
            // Folders first, as in File Explorer.
            let (nx, ny) = (&nodes[x as usize], &nodes[y as usize]);
            ny.is_dir().cmp(&nx.is_dir()).then_with(|| {
                let o = t
                    .name(x)
                    .bytes()
                    .map(|b| b.to_ascii_lowercase())
                    .cmp(t.name(y).bytes().map(|b| b.to_ascii_lowercase()));
                if a.nav.desc { o.reverse() } else { o }
            })
        }),
        2 => ids.sort_by(|&x, &y| {
            let (nx, ny) = (&nodes[x as usize], &nodes[y as usize]);
            let o = nx.files.cmp(&ny.files).then(nx.size.cmp(&ny.size));
            if a.nav.desc { o.reverse() } else { o }
        }),
        _ => {
            if !a.nav.desc {
                ids.sort_by_key(|&x| nodes[x as usize].size);
            }
            // Otherwise they already come largest first.
        }
    }
}

/// Scrolls the table so the keyboard's row shows.
pub fn scroll_to_focus(ui: &AppWindow, a: &mut App) {
    let row = a.tree.as_ref().map_or(0, |t| {
        let ids = crate::table_ids(a, t);
        let up = crate::has_up_row(a) as usize;
        ids.iter()
            .position(|&x| x == a.selected)
            .map_or(0, |i| i + up)
    });
    a.nav.scroll_tick += 1;
    ui.set_scroll_row(row as i32);
    ui.set_scroll_tick(a.nav.scroll_tick);
}

/// The footer's text: what the folder holds, and what is selected.
pub fn footer(a: &App, t: &Tree, shown: usize) -> (String, String) {
    if !a.nav.note.is_empty() {
        return (a.nav.note.clone(), a.nav.note.clone());
    }
    let footer = if let Some(h) = &a.hits {
        format!(
            "{} {} on the drive",
            units::count(h.len() as u64),
            if h.len() == 1 { "match" } else { "matches" }
        )
    } else if a.mode != 0 {
        format!(
            "The {} largest files in {}",
            units::count(shown as u64),
            place(a, t, a.view)
        )
    } else {
        let (mut dirs, mut files) = (0u64, 0u64);
        for c in t.children(a.view) {
            if t.node(c).is_dir() {
                dirs += 1;
            } else {
                files += 1;
            }
        }
        let mut s = format!(
            "{} {} · {} {} · {}",
            units::count(dirs),
            if dirs == 1 { "folder" } else { "folders" },
            units::count(files),
            if files == 1 { "file" } else { "files" },
            units::size(t.node(a.view).size)
        );
        if (dirs + files) as usize > shown {
            s += &format!(" · showing {}", units::count(shown as u64));
        }
        s
    };
    let bytes: u64 = a.nav.marked.iter().map(|&n| t.node(n).size).sum();
    let marked = format!(
        "{} selected · {}",
        units::count(a.nav.marked.len() as u64),
        units::size(bytes)
    );
    (footer, marked)
}

/// A folder's name for messages: "the drive" for the root.
fn place(a: &App, t: &Tree, n: u32) -> String {
    if n == ROOT {
        a.volumes
            .get(a.vol)
            .map_or_else(|| "the drive".into(), |v| v.title())
    } else {
        t.name(n).to_string()
    }
}

// ── The keyboard ────────────────────────────────────────────────────────

pub fn key(ui: &AppWindow, a: &mut App, text: &str, shift: bool, ctrl: bool, alt: bool) -> bool {
    if a.tree.is_none() || a.scanning {
        return false;
    }
    let mut chars = text.chars();
    let (Some(k), None) = (chars.next(), chars.next()) else {
        return false;
    };
    let is = |key: Key| k == char::from(key);
    if alt && is(Key::LeftArrow) {
        step(ui, a, false);
    } else if alt && is(Key::RightArrow) {
        step(ui, a, true);
    } else if is(Key::Backspace) || (alt && is(Key::UpArrow)) {
        go_up(ui, a);
    } else if alt && is(Key::Return) {
        if a.selected != NONE {
            let path = a
                .tree
                .as_ref()
                .map(|t| with_volume_root(t.path(a.selected)));
            if let Some(p) = path {
                shell::properties(&p);
            }
        }
    } else if is(Key::Return) {
        if a.selected != NONE {
            opened(ui, a, a.selected);
        }
    } else if is(Key::UpArrow)
        || is(Key::DownArrow)
        || is(Key::Home)
        || is(Key::End)
        || is(Key::PageUp)
        || is(Key::PageDown)
    {
        move_focus(ui, a, k, shift);
    } else if is(Key::Delete) {
        return delete_key(ui, a, shift);
    } else if is(Key::Escape) {
        if a.nav.marked.is_empty() {
            return false;
        }
        clear_marks(a);
        crate::refresh_selection(ui, a);
    } else if ctrl && (k == 'a' || k == 'A') {
        let Some(t) = &a.tree else { return false };
        let ids = crate::table_ids(a, t);
        a.nav.marked = ids.iter().copied().collect();
        if a.selected == NONE {
            a.selected = ids.first().copied().unwrap_or(NONE);
        }
        crate::refresh_selection(ui, a);
    } else if ctrl && (k == 'c' || k == 'C') {
        let mut targets: Vec<u32> = a.nav.marked.iter().copied().collect();
        if targets.is_empty() && a.selected != NONE {
            targets.push(a.selected);
        }
        copy_paths(ui, a, &targets);
    } else if is(Key::Menu) || (shift && is(Key::F10)) {
        if a.selected != NONE {
            // No mouse position: open it in the middle of the window.
            let size = ui.window().size();
            let scale = ui.window().scale_factor();
            let (x, y) = (
                size.width as f32 / scale / 3.0,
                size.height as f32 / scale / 3.0,
            );
            open_menu(ui, a, a.selected, x, y);
        }
    } else {
        return false;
    }
    true
}

fn move_focus(ui: &AppWindow, a: &mut App, k: char, shift: bool) {
    let Some(t) = &a.tree else { return };
    let ids = crate::table_ids(a, t);
    if ids.is_empty() {
        return;
    }
    let last = ids.len() - 1;
    let cur = ids.iter().position(|&x| x == a.selected);
    let is = |key: Key| k == char::from(key);
    let to = if is(Key::Home) {
        0
    } else if is(Key::End) {
        last
    } else {
        match cur {
            None => 0,
            Some(c) if is(Key::DownArrow) => (c + 1).min(last),
            Some(c) if is(Key::UpArrow) => c.saturating_sub(1),
            Some(c) if is(Key::PageDown) => (c + PAGE_ROWS).min(last),
            Some(c) => c.saturating_sub(PAGE_ROWS),
        }
    };
    a.nav.note.clear();
    let n = ids[to];
    if shift {
        if a.nav.anchor == NONE {
            a.nav.anchor = cur.map_or(n, |c| ids[c]);
        }
        extend(a, n);
    } else {
        select_one(a, n);
    }
    crate::refresh_selection(ui, a);
    scroll_to_focus(ui, a);
}

/// Delete, or Shift+Delete for good.
fn delete_key(ui: &AppWindow, a: &mut App, shift: bool) -> bool {
    if a.selected == NONE && a.nav.marked.is_empty() {
        return false;
    }
    if ask_delete(ui, a, shift) {
        // "Ask before deleting" is off: go straight on, outside this borrow.
        let w = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = w.upgrade() {
                confirmed(&ui);
            }
        });
    }
    true
}

// ── The right-click menu ────────────────────────────────────────────────

fn entry(id: &str, text: impl Into<SharedString>, hint: &str, icon: &str) -> MenuEntry {
    MenuEntry {
        id: id.into(),
        text: text.into(),
        hint: hint.into(),
        icon: icon.into(),
        enabled: true,
        danger: false,
        separator: false,
    }
}

fn separator() -> MenuEntry {
    MenuEntry {
        separator: true,
        ..entry("", "", "", "")
    }
}

fn note(text: impl Into<SharedString>, icon: &str) -> MenuEntry {
    MenuEntry {
        enabled: false,
        ..entry("", text, "", icon)
    }
}

/// Why Disky won't delete `n`, if it won't.
pub fn blocked(a: &App, t: &Tree, n: u32) -> Option<&'static str> {
    if n == ROOT {
        return Some("the whole drive");
    }
    let top = files::top_level(t, n);
    if files::system_items(t).contains(&top) {
        return Some("part of Windows or installed programs");
    }
    if t.name(top).eq_ignore_ascii_case("users") && (n == top || t.node(n).parent == top) {
        return Some("a user profile folder");
    }
    if !a.cfg.protected.is_empty()
        && settings::is_protected(&a.cfg.protected, &with_volume_root(t.path(n)))
    {
        return Some("in a protected folder (see Settings)");
    }
    None
}

/// The selected items still in the tree, largest first, or `n` alone.
fn targets(a: &App, t: &Tree, n: u32) -> Vec<u32> {
    let mut v: Vec<u32> = a
        .nav
        .marked
        .iter()
        .copied()
        .filter(|&m| t.is_alive(m))
        .collect();
    if v.is_empty() && n != NONE {
        v.push(n);
    }
    v.sort_unstable_by_key(|&m| Reverse(t.node(m).size));
    v
}

pub fn open_menu(ui: &AppWindow, a: &mut App, n: u32, x: f32, y: f32) {
    if a.scanning || !a.tree.as_ref().is_some_and(|t| t.is_alive(n)) {
        return;
    }
    // Right-clicking outside the selection selects just that item.
    if !a.nav.marked.contains(&n) {
        a.nav.note.clear();
        select_one(a, n);
        crate::refresh_selection(ui, a);
    } else {
        a.selected = n;
    }
    let Some(t) = &a.tree else { return };
    let items = targets(a, t, n);
    let first = items[0];
    let node = *t.node(first);
    let single = items.len() == 1;
    let bytes: u64 = items.iter().map(|&m| t.node(m).size).sum();
    let busy = a.deleting || a.scanning;

    let mut menu: Vec<MenuEntry> = Vec::new();
    let title = if single {
        format!("{} · {}", place(a, t, first), units::size(node.size))
    } else {
        format!(
            "{} items · {}",
            units::count(items.len() as u64),
            units::size(bytes)
        )
    };
    if single {
        if node.is_dir() {
            if node.first_child != NONE && first != a.view {
                menu.push(entry("open", "Open", "Enter", "folder"));
            }
            menu.push(entry("explore", "Open in File Explorer", "", "open"));
        } else {
            menu.push(entry("open-file", "Open", "Enter", "open"));
        }
        if first != ROOT {
            menu.push(entry("reveal", "Show in File Explorer", "", "folder"));
        }
        if !node.is_dir() && (node.parent != a.view || a.hits.is_some()) {
            menu.push(entry("go-folder", "Go to its folder", "", "up"));
        }
        menu.push(separator());
        menu.push(entry("copy", "Copy path", "Ctrl+C", "copy"));
        menu.push(entry("copy-name", "Copy name", "", "copy"));
        menu.push(entry("props", "Properties", "Alt+Enter", "info"));
        if node.is_dir() && first != ROOT {
            let path = with_volume_root(t.path(first));
            if exact_protected(a, &path).is_some() {
                menu.push(entry(
                    "protect",
                    "Stop protecting this folder",
                    "",
                    "shield",
                ));
            } else if settings::is_protected(&a.cfg.protected, &path) {
                menu.push(note("Protected by a folder above it", "shield"));
            } else {
                menu.push(entry("protect", "Protect this folder", "", "shield"));
            }
        }
    } else {
        menu.push(entry(
            "copy",
            format!("Copy {} paths", units::count(items.len() as u64)),
            "Ctrl+C",
            "copy",
        ));
        menu.push(entry("clear", "Clear the selection", "Esc", "close"));
    }

    menu.push(separator());
    if a.job.running() {
        menu.push(entry("stop-compress", "Stop compressing", "", "close"));
    } else if items.iter().any(|&m| blocked(a, t, m).is_none()) {
        menu.push(entry("compress", "Compress to save space", "", "compress"));
        menu.push(entry("uncompress", "Uncompress", "", "compress"));
    }
    if single && node.is_dir() {
        menu.push(entry("export-csv", "Export list (CSV)", "", "export"));
        menu.push(entry("export-html", "Export report (HTML)", "", "export"));
    }

    menu.push(separator());
    let reasons: Vec<&str> = items.iter().filter_map(|&m| blocked(a, t, m)).collect();
    let ok = items.len() - reasons.len();
    if ok == 0 {
        let why = if single {
            format!("Can't delete: {}", reasons[0])
        } else {
            "Can't delete: all are protected".to_string()
        };
        menu.push(note(why, "lock"));
    } else {
        let what = if single {
            String::new()
        } else {
            format!(" {} items", units::count(ok as u64))
        };
        if !a.cfg.delete_permanent {
            let mut e = entry(
                "delete",
                format!("Move{what} to the Recycle Bin…"),
                "Del",
                "trash",
            );
            e.enabled = !busy;
            menu.push(e);
        }
        let mut e = entry(
            "delete-perm",
            format!("Delete{what} permanently…"),
            if a.cfg.delete_permanent {
                "Del"
            } else {
                "Shift+Del"
            },
            "trash",
        );
        e.danger = true;
        e.enabled = !busy;
        menu.push(e);
        if !reasons.is_empty() {
            menu.push(note(
                format!(
                    "{} protected {} left alone",
                    units::count(reasons.len() as u64),
                    if reasons.len() == 1 {
                        "item is"
                    } else {
                        "items are"
                    }
                ),
                "lock",
            ));
        }
    }

    a.nav.menu = items;
    ui.set_menu_title(title.into());
    ui.set_menu_items(model(menu));
    ui.set_menu_x(x);
    ui.set_menu_y(y);
    ui.set_menu_open(true);
}

/// The index of `path` in the protected list, written any way.
fn exact_protected(a: &App, path: &str) -> Option<usize> {
    let p = path.trim_end_matches('\\');
    a.cfg
        .protected
        .iter()
        .position(|k| k.trim().trim_end_matches('\\').eq_ignore_ascii_case(p))
}

fn copy_paths(ui: &AppWindow, a: &mut App, items: &[u32]) {
    let Some(t) = &a.tree else { return };
    if items.is_empty() {
        return;
    }
    let mut items = items.to_vec();
    items.sort_unstable_by_key(|&m| Reverse(t.node(m).size));
    let text = items
        .iter()
        .map(|&m| with_volume_root(t.path(m)))
        .collect::<Vec<_>>()
        .join("\r\n");
    a.nav.note = if !shell::copy(&text) {
        "Couldn't copy: another program is using the clipboard.".into()
    } else if items.len() == 1 {
        "Copied the path.".into()
    } else {
        format!("Copied {} paths.", units::count(items.len() as u64))
    };
    crate::refresh_rows(ui, a);
}

pub fn menu_chosen(ui: &AppWindow, id: &str) {
    let now = with_app(|a| {
        let items = std::mem::take(&mut a.nav.menu);
        let Some(&first) = items.first() else {
            return false;
        };
        let Some((path, parent, name)) = a.tree.as_ref().and_then(|t| {
            t.is_alive(first).then(|| {
                (
                    with_volume_root(t.path(first)),
                    t.node(first).parent,
                    place(a, t, first),
                )
            })
        }) else {
            return false;
        };
        match id {
            "open" => go(ui, a, first),
            "open-file" | "explore" => shell::open(&path),
            "reveal" => files::reveal(&path),
            "go-folder" => {
                go(ui, a, parent);
                select_one(a, first);
                crate::refresh_selection(ui, a);
                scroll_to_focus(ui, a);
            }
            "copy" => copy_paths(ui, a, &items),
            "copy-name" => {
                a.nav.note = if shell::copy(&name) {
                    "Copied the name.".into()
                } else {
                    "Couldn't copy: another program is using the clipboard.".into()
                };
                crate::refresh_rows(ui, a);
            }
            "props" => shell::properties(&path),
            "protect" => {
                if let Some(i) = exact_protected(a, &path) {
                    a.cfg.protected.remove(i);
                    a.nav.note = format!("{path} is no longer protected.");
                } else {
                    a.cfg.protected.push(path.clone());
                    a.nav.note = format!("{path} is protected: Disky won't delete anything in it.");
                }
                let _ = settings::save(&a.cfg);
                crate::junk_page::invalidate(a);
                crate::refresh_rows(ui, a);
            }
            "clear" => {
                clear_marks(a);
                crate::refresh_selection(ui, a);
            }
            "compress" => {
                let algo = disky_core::compress::Algorithm::from_index(a.cfg.compress_algo);
                crate::jobs::compress(ui, a, &items, Some(algo));
            }
            "uncompress" => crate::jobs::compress(ui, a, &items, None),
            "stop-compress" => crate::jobs::stop(a),
            "export-csv" => crate::jobs::export(ui, a, first, false),
            "export-html" => crate::jobs::export(ui, a, first, true),
            "delete" | "delete-perm" => {
                a.nav.marked = items.iter().copied().collect();
                return ask_delete(ui, a, id == "delete-perm");
            }
            _ => {}
        }
        false
    });
    if now {
        confirmed(ui);
    }
}

// ── Deleting ────────────────────────────────────────────────────────────

/// Sets up the confirm dialog for the selected items. Returns true when
/// "Ask before deleting" is off, so the caller should go ahead at once.
pub fn ask_delete(ui: &AppWindow, a: &mut App, permanent: bool) -> bool {
    if a.deleting || a.scanning {
        return false;
    }
    let Some(t) = &a.tree else { return false };
    let mut items = targets(a, t, a.selected);
    if items.is_empty() || (items.len() == 1 && items[0] == NONE) {
        return false;
    }
    // An item inside another selected folder goes with that folder.
    let set: HashSet<u32> = items.iter().copied().collect();
    items.retain(|&n| !t.ancestors(n).iter().rev().skip(1).any(|p| set.contains(p)));
    let blocked_count = items
        .iter()
        .filter(|&&n| blocked(a, t, n).is_some())
        .count();
    if blocked_count == items.len() {
        let why = blocked(a, t, items[0]).unwrap_or("protected");
        a.nav.note = if items.len() == 1 {
            format!("Disky won't delete this: it's {why}.")
        } else {
            "Disky won't delete these: they're all protected.".into()
        };
        crate::refresh_rows(ui, a);
        return false;
    }
    items.retain(|&n| blocked(a, t, n).is_none());
    let permanent = permanent || a.cfg.delete_permanent;

    let bytes: u64 = items.iter().map(|&n| t.node(n).size).sum();
    let files: u64 = items.iter().map(|&n| t.node(n).files as u64).sum();
    let dirs = items.iter().filter(|&&n| t.node(n).is_dir()).count();
    let count = items.len();
    let what = if count == 1 {
        format!("“{}”", t.name(items[0]))
    } else {
        format!("{} items", units::count(count as u64))
    };
    let title = if permanent {
        format!("Delete {what} permanently?")
    } else {
        format!("Move {what} to the Recycle Bin?")
    };
    let mut text = format!("This frees about {}.", units::size(bytes));
    if dirs > 0 {
        text += &format!(
            " Folders go with everything in them: {} {} in all.",
            units::count(files),
            if files == 1 { "file" } else { "files" }
        );
    }
    text += if permanent {
        " They are deleted for good and can't be restored."
    } else {
        " You can restore them from the Recycle Bin until you empty it."
    };
    text += "\n";
    for &n in items.iter().take(5) {
        let slash = if t.node(n).is_dir() { "\\" } else { "" };
        text += &format!(
            "\n• {}{slash}  ({})",
            with_volume_root(t.path(n)),
            units::size(t.node(n).size)
        );
    }
    if count > 5 {
        text += &format!("\n• and {} more", units::count(count as u64 - 5));
    }
    if blocked_count > 0 {
        text += &format!(
            "\n\n{} protected {} left alone.",
            units::count(blocked_count as u64),
            if blocked_count == 1 {
                "item is"
            } else {
                "items are"
            }
        );
    }

    a.nav.pending = Some((items, permanent));
    if !a.cfg.confirm_delete {
        return true;
    }
    ui.set_confirm_title(title.into());
    ui.set_confirm_text(text.into());
    ui.set_confirm_button(
        if permanent {
            "Delete permanently"
        } else {
            "Move to Recycle Bin"
        }
        .into(),
    );
    ui.set_confirm_open(true);
    false
}

/// The user said yes: delete on a worker thread with Windows' own progress.
pub fn confirmed(ui: &AppWindow) {
    let job = with_app(|a| {
        let (ids, permanent) = a.nav.pending.take()?;
        let t = a.tree.as_ref()?;
        if a.deleting || a.scanning {
            return None;
        }
        let paths: Vec<String> = ids.iter().map(|&n| with_volume_root(t.path(n))).collect();
        a.deleting = true;
        a.nav.note = format!(
            "{} {} {}…",
            if permanent { "Deleting" } else { "Moving" },
            units::count(ids.len() as u64),
            match (ids.len() == 1, permanent) {
                (true, true) => "item",
                (true, false) => "item to the Recycle Bin",
                (false, true) => "items",
                (false, false) => "items to the Recycle Bin",
            }
        );
        crate::refresh_rows(ui, a);
        Some((ids, paths, permanent))
    });
    let Some((ids, paths, permanent)) = job else {
        return;
    };
    ui.set_deleting(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let gone = trash::remove(&paths, permanent);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| finish(&ui, a, &ids, &gone, permanent));
        });
    });
}

fn finish(ui: &AppWindow, a: &mut App, ids: &[u32], gone: &[bool], permanent: bool) {
    a.deleting = false;
    ui.set_deleting(false);
    let (mut freed, mut moved, mut before) = (0u64, 0u64, 0u64);
    if let Some(t) = &mut a.tree {
        for (&id, &g) in ids.iter().zip(gone) {
            if !t.is_alive(id) {
                continue;
            }
            let missing = !g && !std::path::Path::new(&with_volume_root(t.path(id))).exists();
            if !g && !missing {
                continue;
            }
            if g {
                freed += t.node(id).size;
                moved += 1;
            } else {
                before += 1;
            }
            // Keep showing a folder that still exists.
            if t.ancestors(a.view).contains(&id) {
                a.view = t.node(id).parent;
            }
            t.remove_node(id);
            a.removed.insert(id);
        }
    }
    let failed = ids.len() as u64 - moved - before;
    let mut text = if moved > 0 {
        format!(
            "{} {} {} ({}){}.",
            if permanent { "Deleted" } else { "Moved" },
            units::count(moved),
            if moved == 1 { "item" } else { "items" },
            units::size(freed),
            if permanent {
                " permanently"
            } else {
                " to the Recycle Bin"
            }
        )
    } else {
        "Nothing was deleted.".to_string()
    };
    if failed > 0 {
        text += &format!(
            " {} couldn't be: open in another program, or cancelled.",
            units::count(failed)
        );
    }
    if before > 0 {
        text += &format!(
            " {} had already been deleted since the scan.",
            units::count(before)
        );
    }
    if failed > 0 {
        a.banner = text.clone();
    }
    heal(a);
    clear_marks(a);
    files::refresh_free_space(ui, a);
    crate::recycle_page::badge(ui, a);
    crate::refresh_view(ui, a);
    a.nav.note = text;
    crate::refresh_rows(ui, a);
}
