//! Rebuilding the UI's models from the tree: drives, header, map tiles,
//! the table, colour-mode panels, legend, status line and search.

use std::cell::RefCell;
use std::collections::HashMap;

use disky_core::insights::{self, Group};
use disky_core::{NONE, ROOT, Tree, treemap, units};
use slint::{Color, SharedString};

use crate::colors::{self, FAMILIES, SLATE, hex};
use crate::*;

pub(crate) fn refresh_volumes(ui: &AppWindow, a: &App) {
    let items: Vec<VolumeItem> = a
        .volumes
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let used = if v.total > 0 {
                v.used() as f32 / v.total as f32
            } else {
                0.0
            };
            VolumeItem {
                title: v.title().into(),
                subtitle: format!("{} free of {}", units::size(v.free), units::size(v.total))
                    .into(),
                used,
                selected: i == a.vol,
                removable: v.removable,
                bar: if used > 0.9 {
                    hex(0xE11D48)
                } else {
                    hex(0x7C5CFF)
                },
            }
        })
        .collect();
    ui.set_volumes(model(items));
}

/// Everything that depends on the current folder.
pub(crate) fn refresh_view(ui: &AppWindow, a: &mut App) {
    a.families.clear();
    if let Some(t) = &a.tree {
        let mut k = 0;
        for c in t.sorted_children(a.view) {
            if t.node(c).is_dir() {
                a.families.insert(c, k % FAMILIES.len());
                k += 1;
            }
        }
    }
    refresh_list(a);
    refresh_header(ui, a);
    refresh_buckets(ui, a);
    refresh_rows(ui, a);
    refresh_tiles(ui, a);
    refresh_legend(ui, a);
    refresh_status(ui, a);
}

/// After the selection changed (and nothing else): updates the highlight of
/// the rows and tiles already shown, in place. Rebuilding them would sort the
/// folder again, lay out the whole map and, on the Age, Kind and Size heat
/// pages, re-analyse the folder: tens of milliseconds per arrow key.
pub(crate) fn refresh_selection(ui: &AppWindow, a: &App) {
    use slint::Model;
    let Some(t) = &a.tree else {
        refresh_rows(ui, a);
        refresh_status(ui, a);
        return;
    };
    let rows = ui.get_rows();
    let up = has_up_row(a) as usize;
    for i in 0..rows.row_count() {
        let Some(mut r) = rows.row_data(i) else {
            continue;
        };
        if r.up {
            continue;
        }
        let n = r.node as u32;
        let (sel, focus) = (a.nav.marked.contains(&n), n == a.selected);
        if r.selected != sel || r.focus != focus {
            r.selected = sel;
            r.focus = focus;
            rows.set_row_data(i, r);
        }
    }
    let (footer, marked) = map_page::footer(a, t, rows.row_count().saturating_sub(up));
    ui.set_table_footer(footer.into());
    ui.set_marked_text(marked.into());
    ui.set_marked_count(a.nav.marked.len() as i32);

    let tiles = ui.get_tiles();
    for i in 0..tiles.row_count() {
        let Some(mut tl) = tiles.row_data(i) else {
            continue;
        };
        let sel = !tl.other && a.nav.marked.contains(&(tl.node as u32));
        if tl.selected != sel {
            tl.selected = sel;
            tiles.set_row_data(i, tl);
        }
    }
    refresh_status(ui, a);
}

pub(crate) fn refresh_header(ui: &AppWindow, a: &App) {
    let vol = a.volumes.get(a.vol);
    ui.set_banner_text(a.banner.as_str().into());

    let mut crumbs: Vec<Crumb> = Vec::new();
    if let (Some(t), Some(v)) = (&a.tree, vol) {
        let chain = t.ancestors(a.view);
        let name = |n: u32| {
            if n == ROOT {
                v.title()
            } else {
                t.name(n).to_string()
            }
        };
        let last = chain.len() - 1;
        for (i, &n) in chain.iter().enumerate() {
            // Long paths: keep the drive and the last three folders.
            if chain.len() > 5 && i > 0 && i < chain.len() - 3 {
                if i == 1 {
                    crumbs.push(Crumb {
                        node: chain[chain.len() - 4] as i32,
                        name: "…".into(),
                        last: false,
                    });
                }
                continue;
            }
            crumbs.push(Crumb {
                node: n as i32,
                name: name(n).into(),
                last: i == last,
            });
        }
        ui.set_can_go_up(a.view != ROOT);
    } else {
        if let Some(v) = vol {
            crumbs.push(Crumb {
                node: ROOT as i32,
                name: v.title().into(),
                last: true,
            });
        }
        ui.set_can_go_up(false);
    }
    ui.set_crumbs(model(crumbs));
    ui.set_can_go_back(!a.nav.back.is_empty());
    ui.set_can_go_forward(!a.nav.fwd.is_empty());

    if let Some(v) = vol {
        ui.set_used_value(units::size(v.used()).into());
        ui.set_used_of(format!("of {}", units::size(v.total)).into());
        ui.set_used_frac(if v.total > 0 {
            v.used() as f32 / v.total as f32
        } else {
            0.0
        });
        ui.set_free_value(units::size(v.free).into());
        let free_pct = if v.total > 0 {
            v.free as f64 / v.total as f64
        } else {
            0.0
        };
        ui.set_free_sub(format!("{} of the drive · {}", units::pct(free_pct), v.fs).into());
    }
    match &a.tree {
        Some(t) => {
            ui.set_items_value(units::count(t.total_files).into());
            ui.set_items_sub(format!("files in {} folders", units::count(t.total_dirs)).into());
            ui.set_scan_value(format!("{:.1} s", a.scan_secs).into());
            ui.set_scan_sub(
                if a.from_cache {
                    format!(
                        "Saved scan from {}, kept current",
                        units::ago(now_unix() - a.scanned_at)
                    )
                } else {
                    format!("Read with the {}", a.method)
                }
                .into(),
            );
        }
        None => {
            ui.set_items_value("—".into());
            ui.set_items_sub("Scanning…".into());
            ui.set_scan_value("—".into());
            ui.set_scan_sub(SharedString::new());
        }
    }
}

/// Colour of a tile or table dot for `node`, a descendant of top-level `top`.
pub(crate) fn leaf_color(a: &App, t: &Tree, node: u32, top: u32, depth: u8) -> Color {
    let d = depth.min(2) as usize;
    let n = t.node(node);
    match a.mode {
        0 => match a.families.get(&top) {
            Some(&f) => hex(FAMILIES[f].leaves[d]),
            None => hex(SLATE.leaves[d]),
        },
        1 => colors::heat_for_share(n.size as f64 / t.node(a.view).size.max(1) as f64),
        2 => colors::group_color(2, insights::age_group(n.mtime, now_unix())),
        _ => {
            if n.is_dir() {
                hex(colors::EMPTY_FOLDER)
            } else {
                colors::group_color(3, insights::kind_of(t.name(node)))
            }
        }
    }
}

pub(crate) fn header_colors(a: &App, top: u32, depth: u8) -> (Color, Color) {
    let d = depth.min(2) as usize;
    if a.mode == 0 {
        let f = a.families.get(&top).map_or(&SLATE, |&i| &FAMILIES[i]);
        (hex(f.tints[d]), hex(f.text))
    } else {
        (hex(colors::NEUTRAL_TINTS[d]), hex(colors::NEUTRAL_TEXT))
    }
}

/// Whether the table starts with a ".." row.
pub(crate) fn has_up_row(a: &App) -> bool {
    a.tree.is_some() && a.hits.is_none() && a.view != ROOT
}

/// The items the table lists, in order (without the ".." row).
pub(crate) fn table_ids(a: &App, t: &Tree) -> Vec<u32> {
    if a.hits.is_none() && a.mode != 0 {
        return a.list.as_ref().map_or_else(Vec::new, |l| l.top.clone());
    }
    let mut ids = match &a.hits {
        Some(h) => h.clone(),
        None => t.sorted_children(a.view),
    };
    map_page::sort(a, t, &mut ids);
    ids.truncate(a.cfg.table_rows as usize);
    ids
}

/// The ".." row.
pub(crate) fn up_row(a: &App, t: &Tree) -> RowItem {
    let parent = t.node(a.view).parent;
    let name = if parent == ROOT {
        a.volumes.get(a.vol).map_or_else(String::new, |v| v.title())
    } else {
        t.name(parent).to_string()
    };
    RowItem {
        node: parent as i32,
        name: format!("Back up to {name}").into(),
        size: SharedString::new(),
        share: 0.0,
        share_text: SharedString::new(),
        files: SharedString::new(),
        owner: SharedString::new(),
        dot: hex(SLATE.leaves[0]),
        dir: true,
        selected: false,
        focus: false,
        openable: true,
        up: true,
    }
}

pub(crate) fn refresh_rows(ui: &AppWindow, a: &App) {
    let Some(t) = &a.tree else {
        ui.set_rows(model(Vec::new()));
        ui.set_table_footer(SharedString::new());
        ui.set_marked_count(0);
        return;
    };
    let ids = table_ids(a, t);
    let (footer, marked) = map_page::footer(a, t, ids.len());
    ui.set_table_footer(footer.into());
    ui.set_marked_text(marked.into());
    ui.set_marked_count(a.nav.marked.len() as i32);
    if a.hits.is_none() && a.mode != 0 {
        ui.set_sortable(false);
        refresh_list_rows(ui, a, t, &ids);
        return;
    }
    ui.set_sortable(true);
    ui.set_sort_key(a.nav.sort);
    ui.set_sort_desc(a.nav.desc);
    ui.set_files_header("FILES".into());
    let searching = a.hits.is_some();
    let whole = if searching {
        t.node(ROOT).size
    } else {
        t.node(a.view).size
    }
    .max(1) as f64;
    let mut rows: Vec<RowItem> = Vec::with_capacity(ids.len() + 1);
    if has_up_row(a) {
        rows.push(up_row(a, t));
    }
    rows.extend(ids.iter().map(|&id| {
        let n = t.node(id);
        let share = n.size as f64 / whole;
        let top = if searching { NONE } else { id };
        RowItem {
            node: id as i32,
            name: if searching {
                t.path(id)
            } else {
                t.name(id).to_string()
            }
            .into(),
            size: units::size(n.size).into(),
            share: share as f32,
            share_text: units::pct(share).into(),
            files: if n.is_dir() {
                units::short_count(n.files as u64)
            } else {
                String::new()
            }
            .into(),
            owner: owner::of(a, id).into(),
            dot: leaf_color(a, t, id, top, 0),
            dir: n.is_dir(),
            selected: a.nav.marked.contains(&id),
            focus: id == a.selected,
            openable: n.is_dir() && n.first_child != NONE,
            up: false,
        }
    }));
    ui.set_name_header(match &a.hits {
        Some(h) if h.len() >= a.cfg.search_hits as usize => {
            format!("TOP {} MATCHES", units::count(a.cfg.search_hits as u64)).into()
        }
        Some(h) => format!("{} MATCHES", units::count(h.len() as u64)).into(),
        None => "NAME".into(),
    });
    update_rows(ui.get_rows(), rows, |m| ui.set_rows(m));
    ui.set_show_owner(a.cfg.show_owner);
    owner::want(ui, a, &ids);
}

type MapKey = (u64, u64, u32, u32, u32, i32, i32, i32, i32, i32);

/// The map's last layout, and the per-folder analysis that coloured it.
struct MapCache {
    key: MapKey,
    tiles: Vec<treemap::Tile>,
    mix: Option<(Group, insights::Insights)>,
}

thread_local! {
    static MAP_CACHE: RefCell<Option<MapCache>> = const { RefCell::new(None) };
}

pub(crate) fn refresh_tiles(ui: &AppWindow, a: &App) {
    let Some(t) = &a.tree else {
        ui.set_tiles(model(Vec::new()));
        return;
    };
    let (w, h) = a.map_size;
    let opt = treemap::Options {
        max_depth: a.depth as u8,
        min_area: a.cfg.min_area as f32,
        max_tiles: a.cfg.max_tiles as usize,
        pad: a.cfg.tile_pad as f32,
        gap: a.cfg.tile_gap as f32,
        ..Default::default()
    };
    // The last layout is reused when only colours change (mode, filter,
    // selection): the scan, its edits, the view, the size and options match.
    let key = (
        a.scan_gen,
        // Ages move on: an hour-old layout analysis is redone.
        t.edits() ^ ((now_unix() / 3600) as u64) << 48,
        a.view,
        w.to_bits(),
        h.to_bits(),
        a.depth,
        a.cfg.min_area,
        a.cfg.max_tiles,
        a.cfg.tile_pad,
        a.cfg.tile_gap,
    );
    let cached =
        MAP_CACHE.with_borrow(|c| c.as_ref().filter(|c| c.key == key).map(|c| c.tiles.clone()));
    let tiles = cached.unwrap_or_else(|| {
        let tiles = treemap::layout(t, a.view, w, h, &opt);
        MAP_CACHE.set(Some(MapCache {
            key,
            tiles: tiles.clone(),
            mix: None,
        }));
        tiles
    });
    let is_leaf = |tl: &treemap::Tile| !tl.header && tl.other == 0;

    // On the Age and Kind pages, and when a filter is chosen, folder tiles are
    // coloured by what their files are made of.
    let group = group_for(a.mode);
    let filter = (a.bucket >= 0).then_some(a.bucket as usize);
    let targets: Vec<u32> = tiles
        .iter()
        .filter(|tl| is_leaf(tl) && t.node(tl.node).is_dir())
        .map(|tl| tl.node)
        .collect();
    let mix = match group {
        Some(g) if a.mode != 1 || filter.is_some() => {
            // Also kept with the layout: a filter change needs no new pass.
            let kept = MAP_CACHE.with_borrow_mut(|c| {
                c.as_mut()
                    .filter(|c| c.key == key)
                    .and_then(|c| c.mix.take_if(|m| m.0 == g))
            });
            let found = kept.unwrap_or_else(|| {
                (
                    g,
                    insights::analyze(t, a.view, g, None, &targets, 0, now_unix()),
                )
            });
            Some(found)
        }
        _ => None,
    };
    let target_index: HashMap<u32, usize> =
        targets.iter().enumerate().map(|(i, &n)| (n, i)).collect();

    // Size heat runs from the smallest to the largest tile on screen.
    let (lo, hi) = tiles
        .iter()
        .filter(|tl| is_leaf(tl))
        .map(|tl| t.node(tl.node).size.max(1) as f64)
        .fold((f64::MAX, 1.0f64), |(lo, hi), s| (lo.min(s), hi.max(s)));
    let span = (hi / lo.min(hi)).ln();
    let now = now_unix();

    let items: Vec<TileItem> = tiles
        .iter()
        .map(|tl| {
            let n = t.node(tl.node);
            let (bg, fg, label, sub) = if tl.other > 0 {
                let bg = hex(colors::OTHER_BG);
                (
                    if filter.is_some() {
                        colors::faded(bg)
                    } else {
                        bg
                    },
                    hex(colors::OTHER_FG),
                    format!("{} small items", units::count(tl.other as u64)),
                    String::new(),
                )
            } else if tl.header {
                let (bg, fg) = header_colors(a, tl.top, tl.depth);
                (
                    bg,
                    fg,
                    format!("{} · {}", t.name(tl.node), units::size(n.size)),
                    String::new(),
                )
            } else {
                let mut bg = leaf_color(a, t, tl.node, tl.top, tl.depth);
                if a.mode == 1 {
                    let x = if span > 0.0 {
                        ((n.size.max(1) as f64 / lo).ln() / span) as f32
                    } else {
                        1.0
                    };
                    bg = colors::heat(0.08 + 0.92 * x);
                }
                if let Some((g, ins)) = &mix {
                    // Which group this tile belongs to, and whether it matches the filter.
                    let (own, matches) = if n.is_dir() {
                        let i = target_index.get(&tl.node).copied();
                        let own = i.and_then(|i| ins.dominant(i));
                        let matches = match (filter, i) {
                            (Some(f), Some(i)) => {
                                let b = &ins.target_bytes[i];
                                let total: u64 = b.iter().sum();
                                total > 0 && b[f] * 4 >= total
                            }
                            _ => true,
                        };
                        (own, matches)
                    } else {
                        let own = insights::group_of(t, tl.node, *g, now);
                        (Some(own), filter.is_none_or(|f| f == own))
                    };
                    if a.mode != 1 {
                        bg = match (filter, own) {
                            (Some(f), _) if matches => colors::group_color(a.mode, f),
                            (_, Some(o)) => colors::group_color(a.mode, o),
                            _ => hex(colors::EMPTY_FOLDER),
                        };
                    }
                    if !matches {
                        bg = colors::faded(bg);
                    }
                }
                (
                    bg,
                    colors::fg_for(bg),
                    t.name(tl.node).to_string(),
                    units::size(n.size),
                )
            };
            let r = tl.rect;
            TileItem {
                node: tl.node as i32,
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                bg,
                fg,
                show_label: r.w >= 34.0 && r.h >= 17.0,
                show_sub: !sub.is_empty() && r.w >= 40.0 && r.h >= 34.0,
                label: label.into(),
                sub: sub.into(),
                header: tl.header,
                selected: tl.other == 0 && a.nav.marked.contains(&tl.node),
                other: tl.other > 0,
            }
        })
        .collect();
    ui.set_tiles(model(items));
    // Keep the analysis for the next redraw of this same layout.
    if let Some(m) = mix {
        MAP_CACHE.with_borrow_mut(|c| {
            if let Some(c) = c.as_mut().filter(|c| c.key == key) {
                c.mix = Some(m);
            }
        });
    }
}

/// The breakdown a colour mode shows: 1 size, 2 age, 3 kind.
pub(crate) fn group_for(mode: i32) -> Option<Group> {
    match mode {
        1 => Some(Group::Size),
        2 => Some(Group::Age),
        3 => Some(Group::Kind),
        _ => None,
    }
}

/// Recomputes the breakdown and largest files of the current view.
pub(crate) fn refresh_list(a: &mut App) {
    a.list = match (&a.tree, group_for(a.mode)) {
        (Some(t), Some(g)) => Some(insights::analyze(
            t,
            a.view,
            g,
            (a.bucket >= 0).then_some(a.bucket as usize),
            &[],
            a.cfg.list_files as usize,
            now_unix(),
        )),
        _ => None,
    };
}

pub(crate) fn refresh_buckets(ui: &AppWindow, a: &App) {
    let (Some(ins), Some(g), Some(t)) = (&a.list, group_for(a.mode), &a.tree) else {
        ui.set_buckets(model(Vec::new()));
        return;
    };
    let total = ins.total_bytes().max(1) as f64;
    let items: Vec<BucketItem> = g
        .names()
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let share = ins.bytes[i] as f64 / total;
            BucketItem {
                name: (*name).into(),
                size: units::size(ins.bytes[i]).into(),
                count: format!("{} files", units::short_count(ins.files[i])).into(),
                share: share as f32,
                share_text: units::pct(share).into(),
                swatch: colors::group_color(a.mode, i),
                selected: a.bucket == i as i32,
                empty: ins.files[i] == 0,
            }
        })
        .collect();
    let place = if a.view == ROOT {
        "the drive".to_string()
    } else {
        t.name(a.view).to_string()
    };
    ui.set_buckets_title(
        match g {
            Group::Size => format!("Files in {place} by size"),
            Group::Age => format!("Files in {place} by last change"),
            Group::Kind => format!("Files in {place} by kind"),
        }
        .into(),
    );
    ui.set_buckets(model(items));
}

/// The list on the Size heat, Age and Kind pages: the largest files in the
/// view, or in the chosen group.
pub(crate) fn refresh_list_rows(ui: &AppWindow, a: &App, t: &Tree, ids: &[u32]) {
    let whole = t.node(a.view).size.max(1) as f64;
    let largest = ids.first().map_or(1, |&i| t.node(i).size.max(1)) as f64;
    let base = t.path(a.view);
    let now = now_unix();
    let mut rows: Vec<RowItem> = Vec::with_capacity(ids.len() + 1);
    if has_up_row(a) {
        rows.push(up_row(a, t));
    }
    rows.extend(ids.iter().map(|&id| {
        let n = t.node(id);
        let share = n.size as f64 / whole;
        let path = t.path(id);
        let rel = path
            .strip_prefix(base.as_str())
            .unwrap_or(&path)
            .trim_start_matches('\\')
            .to_string();
        let dot = match group_for(a.mode) {
            Some(Group::Size) => {
                let x = 1.0 - ((largest / n.size.max(1) as f64).log10() / 3.0).min(1.0);
                colors::heat(0.08 + 0.92 * x as f32)
            }
            Some(g) => colors::group_color(a.mode, insights::group_of(t, id, g, now)),
            None => hex(SLATE.leaves[0]),
        };
        RowItem {
            node: id as i32,
            name: rel.into(),
            size: units::size(n.size).into(),
            share: share as f32,
            share_text: units::pct(share).into(),
            files: if n.mtime > 0 {
                units::ago(now - n.mtime as i64)
            } else {
                String::new()
            }
            .into(),
            owner: owner::of(a, id).into(),
            dot,
            dir: false,
            selected: a.nav.marked.contains(&id),
            focus: id == a.selected,
            openable: false,
            up: false,
        }
    }));
    let what = match (group_for(a.mode), a.bucket) {
        (Some(g), b) if b >= 0 => {
            format!("LARGEST FILES · {}", g.names()[b as usize].to_uppercase())
        }
        _ => "LARGEST FILES".to_string(),
    };
    ui.set_name_header(
        if ids.is_empty() {
            format!("{what} · NONE")
        } else {
            format!("{what} · TOP {}", ids.len())
        }
        .into(),
    );
    ui.set_files_header("CHANGED".into());
    update_rows(ui.get_rows(), rows, |m| ui.set_rows(m));
    ui.set_show_owner(a.cfg.show_owner);
    owner::want(ui, a, ids);
}

pub(crate) fn refresh_legend(ui: &AppWindow, a: &App) {
    let items: Vec<LegendItem> = match a.mode {
        0 => {
            // The six largest folders in the view, in size order. (Colours repeat
            // after ten folders, so look folders up by size, not by colour.)
            let mut items: Vec<LegendItem> = Vec::new();
            if let Some(t) = &a.tree {
                for node in t.sorted_children(a.view) {
                    if items.len() == 6 {
                        break;
                    }
                    if let Some(&f) = a.families.get(&node) {
                        items.push(LegendItem {
                            name: t.name(node).into(),
                            swatch: hex(FAMILIES[f].leaves[0]),
                        });
                    }
                }
            }
            items.push(LegendItem {
                name: "Files".into(),
                swatch: hex(SLATE.leaves[0]),
            });
            items
        }
        m => {
            let g = group_for(m).unwrap_or(Group::Kind);
            g.names()
                .iter()
                .enumerate()
                .map(|(i, n)| LegendItem {
                    name: (*n).into(),
                    swatch: colors::group_color(m, i),
                })
                .collect()
        }
    };
    ui.set_legend(model(items));
}

pub(crate) fn refresh_status(ui: &AppWindow, a: &App) {
    let Some(t) = &a.tree else {
        ui.set_status_left("Scanning…".into());
        ui.set_status_right(SharedString::new());
        ui.set_has_selection(false);
        return;
    };
    let live = if a.live.running() {
        format!(
            " · {} {} since the scan",
            units::count(a.live.changes),
            if a.live.changes == 1 {
                "change"
            } else {
                "changes"
            }
        )
    } else {
        String::new()
    };
    let how = if a.from_cache {
        format!(
            "Loaded the scan from {} in {:.1} s",
            units::ago(now_unix() - a.scanned_at),
            a.scan_secs
        )
    } else {
        format!("Scanned in {:.1} s with the {}", a.scan_secs, a.method)
    };
    ui.set_status_left(
        format!(
            "{} · {how} · file data: {} {}{live}",
            units::size(t.node(ROOT).size),
            units::size(t.memory_bytes() as u64),
            if t.is_on_disk() {
                "in the Windows file cache"
            } else {
                "in memory"
            }
        )
        .into(),
    );
    let focus = if a.selected != NONE {
        a.selected
    } else {
        a.view
    };
    let n = t.node(focus);
    let mut s = format!(
        "{} · {}",
        with_volume_root(t.path(focus)),
        units::size(n.size)
    );
    if n.is_dir() {
        s += &format!(" · {} files", units::count(n.files as u64));
    }
    if n.mtime > 0 {
        s += &format!(" · changed {}", units::ago(now_unix() - n.mtime as i64));
    }
    ui.set_status_right(s.into());
    ui.set_has_selection(a.selected != NONE);
}

// ── Search ──────────────────────────────────────────────────────────────

pub(crate) fn run_search(a: &mut App) {
    let text = a.query.trim().to_string();
    let Some(t) = &a.tree else { return };
    if text.chars().count() < a.cfg.search_min.max(1) as usize {
        a.hits = None;
        return;
    }
    // Words, wildcards and filters (see disky_core::search), over every
    // name in parallel.
    let q = disky_core::search::Query::parse(&text, now_unix());
    if !q.unknown.is_empty() {
        a.nav.note = format!(
            "Not understood: {}. Try >1GB, *.iso, ext:mp4,mkv, older:1y, newer:7d, type:folder, kind:video.",
            q.unknown.join(" ")
        );
    }
    if q.is_empty() {
        a.hits = None;
        return;
    }
    a.hits = Some(q.run(t, a.cfg.search_hits as usize));
}
