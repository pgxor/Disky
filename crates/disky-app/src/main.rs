// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod colors;
mod dupes_page;
mod files;
mod history_page;
mod junk_page;
mod live;
mod map_page;
mod recycle_page;
mod settings;
mod settings_page;
mod shell;
mod theme;
mod trash;
mod window;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use disky_core::insights::{self, Group, Insights};
use disky_core::volumes::{self, Volume};
use disky_core::{NONE, ROOT, Tree, mft, treemap, units, walk};
use slint::{Color, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use colors::{FAMILIES, SLATE, hex};

slint::include_modules!();

/// Everything the UI shows. Lives on the UI thread only.
struct App {
    volumes: Vec<Volume>,
    vol: usize,
    tree: Option<Tree>,
    /// The folder the map and table are showing.
    view: u32,
    selected: u32,
    mode: i32,
    depth: i32,
    scanning: bool,
    scan_secs: f64,
    method: &'static str,
    banner: String,
    map_size: (f32, f32),
    /// Top-level folder of the view -> colour family.
    families: HashMap<u32, usize>,
    search_gen: u64,
    query: String,
    hits: Option<Vec<u32>>,
    /// The chosen group on the Size heat, Age and Kind pages, or -1 for all.
    bucket: i32,
    /// Breakdown and largest files of the current view, for those pages.
    list: Option<Insights>,

    // The Largest Files and Forgotten Files pages (see files.rs).
    page: i32,
    /// The files listed, largest first.
    files: Vec<u32>,
    /// Listed files inside Windows or program folders: they can't be selected.
    locked: HashSet<u32>,
    checked: HashSet<u32>,
    /// Files moved to the Recycle Bin since the last scan.
    removed: HashSet<u32>,
    forgotten_age: i32,
    forgotten_min: i32,
    show_system: bool,
    deleting: bool,
    files_note: String,
    dupes: dupes_page::Dupes,
    /// The scan History compares the latest with (its time), if one was chosen.
    hist_base: Option<i64>,
    /// The Recycle Bin page's items, largest first.
    bin: Vec<disky_core::recycle::Item>,
    bin_action: recycle_page::Action,
    junk: junk_page::Junk,
    /// Following the change journal after a scan.
    live: live::Live,
    /// Back and forward, the selection and the table's order on the Disk Map.
    nav: map_page::Nav,
    /// Every setting (see settings.rs).
    cfg: settings::Settings,
    settings: settings_page::Page,
}

impl App {
    fn new() -> Self {
        App {
            volumes: Vec::new(),
            vol: 0,
            tree: None,
            view: ROOT,
            selected: NONE,
            mode: 0,
            depth: 3,
            scanning: false,
            scan_secs: 0.0,
            method: "",
            banner: String::new(),
            map_size: (0.0, 0.0),
            families: HashMap::new(),
            search_gen: 0,
            query: String::new(),
            hits: None,
            bucket: -1,
            list: None,
            page: 0,
            files: Vec::new(),
            locked: HashSet::new(),
            checked: HashSet::new(),
            removed: HashSet::new(),
            forgotten_age: 1,
            forgotten_min: 1,
            show_system: false,
            deleting: false,
            files_note: String::new(),
            dupes: dupes_page::Dupes {
                min: 0,
                ..Default::default()
            },
            hist_base: None,
            bin: Vec::new(),
            bin_action: recycle_page::Action::None,
            junk: junk_page::Junk::default(),
            live: live::Live::default(),
            nav: map_page::Nav::default(),
            cfg: settings::Settings::default(),
            settings: settings_page::Page::default(),
        }
    }
}

thread_local! {
    static APP: RefCell<App> = RefCell::new(App::new());
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| f(&mut a.borrow_mut()))
}

pub(crate) fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// Shows `rows` in a list the user clicks. When the row count hasn't
/// changed, the current model is updated row by row instead of replaced:
/// replacing it rebuilds every row, so the second click of a double-click
/// would land on a new row and never count as a double-click.
pub(crate) fn update_rows<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    use slint::Model;
    if let Some(vm) = current.as_any().downcast_ref::<VecModel<T>>()
        && vm.row_count() == rows.len()
    {
        for (i, r) in rows.into_iter().enumerate() {
            if vm.row_data(i).as_ref() != Some(&r) {
                vm.set_row_data(i, r);
            }
        }
        return;
    }
    set(model(rows));
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn main() -> Result<(), slint::PlatformError> {
    // DLLs loaded from here on come from System32 only (see build.rs).
    // SAFETY: a plain flag; no DLL directories are being used.
    unsafe {
        windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(
            windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
    }
    if !admin::is_elevated() {
        admin::show_error(
            "Disky",
            "Disky needs administrator rights to read your drives' file tables.\n\nRight-click Disky and choose \"Run as administrator\".",
        );
        return Ok(());
    }

    let cfg = settings::load();
    settings::before_window(&cfg);
    let ui = AppWindow::new()?;
    let theme = cfg.theme;

    let system_drive = std::env::var("SystemDrive")
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or('C');
    let start_drive = match cfg.start_drive.as_str() {
        "system" => system_drive,
        "last" => cfg.last_drive.chars().next().unwrap_or(system_drive),
        d => d.chars().next().unwrap_or(system_drive),
    }
    .to_ascii_uppercase();
    let (scan_now, start_page) = (cfg.scan_on_start, cfg.start_page);
    with_app(|a| {
        a.settings.at_start = (cfg.threads, cfg.ui_scale);
        a.mode = cfg.map_mode;
        a.depth = cfg.map_depth;
        a.show_system = cfg.show_system;
        a.forgotten_age = cfg.forgotten_age;
        a.forgotten_min = cfg.forgotten_min;
        a.dupes.min = cfg.dup_min;
        ui.set_color_mode(a.mode);
        ui.set_depth(a.depth);
        ui.set_show_system(a.show_system);
        ui.set_forgotten_age(a.forgotten_age);
        ui.set_forgotten_min(a.forgotten_min);
        ui.set_dup_min(a.dupes.min);
        if cfg.remember_layout {
            ui.set_sidebar_collapsed(cfg.sidebar_collapsed);
            ui.set_cards_hidden(cfg.cards_hidden);
            ui.set_table_width(cfg.table_width as f32);
        }
        a.cfg = cfg;
        a.volumes = volumes::list();
        a.vol = a
            .volumes
            .iter()
            .position(|v| v.letter == start_drive)
            .or_else(|| a.volumes.iter().position(|v| v.letter == system_drive))
            .unwrap_or(0);
        if !scan_now {
            a.banner =
                "Scanning at start is turned off in Settings. Press Rescan to scan this drive."
                    .into();
        }
        refresh_volumes(&ui, a);
        refresh_view(&ui, a);
        // Fills in the sidebar's Recycle Bin size.
        recycle_page::badge(&ui, a);
    });

    wire_callbacks(&ui);
    files::wire(&ui);
    dupes_page::wire(&ui);
    history_page::wire(&ui);
    recycle_page::wire(&ui);
    junk_page::wire(&ui);
    settings_page::wire(&ui);

    // Lay the map out again whenever its area changes size.
    let resize_timer = Timer::default();
    {
        let ui_weak = ui.as_weak();
        resize_timer.start(TimerMode::Repeated, Duration::from_millis(120), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let size = (ui.get_map_width(), ui.get_map_height());
            with_app(|a| {
                if (size.0 - a.map_size.0).abs() >= 1.0 || (size.1 - a.map_size.1).abs() >= 1.0 {
                    a.map_size = size;
                    refresh_tiles(&ui, a);
                }
            });
        });
    }

    // Colours: set before the first frame, then the title bar once the
    // window exists. "Like Windows" is checked again every few seconds.
    ui.set_dark(theme::is_dark(theme));
    ui.show()?;
    // The native window may only appear once the event loop runs: place it
    // and colour its title bar as soon as it exists, then stop.
    let place_timer = std::rc::Rc::new(Timer::default());
    {
        let ui_weak = ui.as_weak();
        let me = std::rc::Rc::downgrade(&place_timer);
        let tries = std::cell::Cell::new(0u32);
        place_timer.start(TimerMode::Repeated, Duration::from_millis(15), move || {
            tries.set(tries.get() + 1);
            // Give up after about 3 s.
            if window::fit_and_center() || tries.get() > 200 {
                if let Some(ui) = ui_weak.upgrade() {
                    theme::title_bar(ui.get_dark());
                }
                if let Some(t) = me.upgrade() {
                    t.stop();
                }
            }
        });
    }
    // "Like Windows" follows Windows' app mode.
    let theme_timer = Timer::default();
    {
        let ui_weak = ui.as_weak();
        theme_timer.start(TimerMode::Repeated, Duration::from_secs(3), move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if with_app(|a| a.cfg.theme) == 2 {
                theme::apply(&ui, 2);
            }
        });
    }

    if start_page != 0 {
        ui.set_page(start_page);
    }
    if scan_now {
        start_scan(&ui);
    }
    ui.run()
}

fn wire_callbacks(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_select_volume(move |i| {
        let ui = w.unwrap();
        let changed = with_app(|a| {
            if a.scanning || i < 0 || i as usize >= a.volumes.len() {
                return false;
            }
            a.vol = i as usize;
            a.cfg.last_drive = a.volumes[a.vol].letter.to_string();
            let _ = settings::save(&a.cfg);
            refresh_volumes(&ui, a);
            true
        });
        if changed {
            start_scan(&ui);
        }
    });

    let w = ui.as_weak();
    ui.on_rescan(move || {
        let ui = w.unwrap();
        with_app(|a| {
            a.volumes = volumes::list();
            a.vol = a.vol.min(a.volumes.len().saturating_sub(1));
            refresh_volumes(&ui, a);
        });
        start_scan(&ui);
    });

    let w = ui.as_weak();
    ui.on_go_up(move || {
        let ui = w.unwrap();
        with_app(|a| map_page::go_up(&ui, a));
    });

    let w = ui.as_weak();
    ui.on_go_back(move || {
        let ui = w.unwrap();
        with_app(|a| map_page::step(&ui, a, false));
    });

    let w = ui.as_weak();
    ui.on_go_forward(move || {
        let ui = w.unwrap();
        with_app(|a| map_page::step(&ui, a, true));
    });

    let w = ui.as_weak();
    // A folder (its box, its title or its "small items" tile) zooms in; a file is selected.
    ui.on_tile_clicked(move |node, _header, _other| {
        let ui = w.unwrap();
        with_app(|a| {
            let Some(t) = &a.tree else { return };
            let n = node as u32;
            if !t.is_alive(n) {
                return;
            }
            let zoomable = t.node(n).is_dir() && t.node(n).first_child != NONE && n != a.view;
            if zoomable {
                map_page::go(&ui, a, n);
            } else {
                a.nav.note.clear();
                map_page::select_one(a, n);
                refresh_selection(&ui, a);
                map_page::scroll_to_focus(&ui, a);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_row_clicked(move |node, ctrl, shift| {
        let ui = w.unwrap();
        with_app(|a| map_page::click(&ui, a, node as u32, ctrl, shift));
    });

    let w = ui.as_weak();
    ui.on_row_opened(move |node| {
        let ui = w.unwrap();
        with_app(|a| map_page::opened(&ui, a, node as u32));
    });

    let w = ui.as_weak();
    ui.on_row_menu(move |node, x, y| {
        let ui = w.unwrap();
        with_app(|a| map_page::open_menu(&ui, a, node as u32, x, y));
    });

    let w = ui.as_weak();
    ui.on_menu_chosen(move |id| map_page::menu_chosen(&w.unwrap(), &id));

    let w = ui.as_weak();
    ui.on_sort_clicked(move |k| {
        let ui = w.unwrap();
        with_app(|a| map_page::sort_by(&ui, a, k));
    });

    let w = ui.as_weak();
    ui.on_map_key(move |text, shift, ctrl, alt| {
        let ui = w.unwrap();
        // Delete with "Ask before deleting" off runs the delete itself, so
        // keep this borrow short (see map_page::delete_key).
        with_app(|a| map_page::key(&ui, a, &text, shift, ctrl, alt))
    });

    let w = ui.as_weak();
    ui.on_map_delete(move |permanent| {
        let ui = w.unwrap();
        if with_app(|a| map_page::ask_delete(&ui, a, permanent)) {
            map_page::confirmed(&ui);
        }
    });

    let w = ui.as_weak();
    ui.on_marked_clear(move || {
        let ui = w.unwrap();
        with_app(|a| {
            map_page::clear_marks(a);
            refresh_selection(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_crumb_clicked(move |node| {
        let ui = w.unwrap();
        with_app(|a| {
            if node >= 0 {
                map_page::go(&ui, a, node as u32);
            }
        });
    });

    let w = ui.as_weak();
    ui.on_mode_changed(move |m| {
        let ui = w.unwrap();
        with_app(|a| {
            a.mode = m;
            a.bucket = -1;
            map_page::clear_marks(a);
            refresh_list(a);
            refresh_buckets(&ui, a);
            refresh_rows(&ui, a);
            refresh_tiles(&ui, a);
            refresh_legend(&ui, a);
        });
    });

    // A breakdown row filters the list and highlights matching tiles; a second click clears it.
    let w = ui.as_weak();
    ui.on_bucket_clicked(move |i| {
        let ui = w.unwrap();
        with_app(|a| {
            a.bucket = if a.bucket == i { -1 } else { i };
            map_page::clear_marks(a);
            refresh_list(a);
            refresh_buckets(&ui, a);
            refresh_rows(&ui, a);
            refresh_tiles(&ui, a);
            refresh_status(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_depth_changed(move |d| {
        let ui = w.unwrap();
        with_app(|a| {
            a.depth = d.clamp(1, 6);
            refresh_tiles(&ui, a);
        });
    });

    // Search waits until typing pauses, then scans every name in memory.
    let w = ui.as_weak();
    ui.on_search_changed(move |text| {
        let generation = with_app(|a| {
            a.search_gen += 1;
            a.query = text.to_string();
            a.search_gen
        });
        let w = w.clone();
        Timer::single_shot(Duration::from_millis(180), move || {
            let Some(ui) = w.upgrade() else { return };
            with_app(|a| {
                if a.search_gen != generation {
                    return;
                }
                run_search(a);
                map_page::clear_marks(a);
                refresh_rows(&ui, a);
                refresh_selection(&ui, a);
                map_page::scroll_to_focus(&ui, a);
            });
        });
    });

    let w = ui.as_weak();
    ui.on_show_in_explorer(move || {
        let _ui = w.unwrap();
        with_app(|a| {
            let Some(t) = &a.tree else { return };
            if a.selected == NONE {
                return;
            }
            files::reveal(&with_volume_root(t.path(a.selected)));
        });
    });
}

/// "C:" + "\Users" style paths start with the drive; make sure the root is "C:\".
fn with_volume_root(p: String) -> String {
    if p.len() == 2 && p.ends_with(':') {
        p + "\\"
    } else {
        p
    }
}

// ── Scanning ────────────────────────────────────────────────────────────

pub(crate) fn start_scan(ui: &AppWindow) {
    let Some(vol) = with_app(|a| {
        if a.scanning || a.deleting || a.volumes.is_empty() {
            return None;
        }
        a.scanning = true;
        live::stop(ui, a);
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
        ))
    }) else {
        return;
    };
    let (vol, always_walk, spill, follow) = vol;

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
        // Move the file data out of private memory into a mapped temp file.
        if let Some(dir) = &spill
            && tree.spill_to_disk_in(dir.as_deref()).is_err()
            && dir.is_some()
        {
            // The chosen folder failed (gone, or read-only): use the temp folder.
            let _ = tree.spill_to_disk();
        }
        let secs = started.elapsed().as_secs_f64();
        if !tree.has_records() {
            journal = None;
        }

        let _ = ui_weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.scanning = false;
                if let Some(j) = journal {
                    live::start(&ui, a, j);
                }
                a.tree = Some(tree);
                a.scan_secs = secs;
                a.method = method;
                a.banner = note;
                a.view = ROOT;
                a.selected = NONE;
                map_page::reset(a);
                a.hits = None;
                if a.query.chars().count() >= a.cfg.search_min.max(1) as usize {
                    run_search(a);
                }
                ui.set_scanning(false);
                refresh_view(&ui, a);
                if files::is_files_page(a.page) {
                    files::refresh(&ui, a);
                }
                history_page::record(&ui, a);
            });
        });
    });
}

// ── Refreshing the UI from state ────────────────────────────────────────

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
            ui.set_scan_sub(format!("Read with the {}", a.method).into());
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
fn leaf_color(a: &App, t: &Tree, node: u32, top: u32, depth: u8) -> Color {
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

fn header_colors(a: &App, top: u32, depth: u8) -> (Color, Color) {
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
fn up_row(a: &App, t: &Tree) -> RowItem {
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
    let tiles = treemap::layout(t, a.view, w, h, &opt);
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
        Some(g) if a.mode != 1 || filter.is_some() => Some((
            g,
            insights::analyze(t, a.view, g, None, &targets, 0, now_unix()),
        )),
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
}

/// The breakdown a colour mode shows: 1 size, 2 age, 3 kind.
fn group_for(mode: i32) -> Option<Group> {
    match mode {
        1 => Some(Group::Size),
        2 => Some(Group::Age),
        3 => Some(Group::Kind),
        _ => None,
    }
}

/// Recomputes the breakdown and largest files of the current view.
fn refresh_list(a: &mut App) {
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

fn refresh_buckets(ui: &AppWindow, a: &App) {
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
fn refresh_list_rows(ui: &AppWindow, a: &App, t: &Tree, ids: &[u32]) {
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
}

fn refresh_legend(ui: &AppWindow, a: &App) {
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
    ui.set_status_left(
        format!(
            "Scanned {} in {:.1} s with the {} · file data: {} {}{live}",
            units::size(t.node(ROOT).size),
            a.scan_secs,
            a.method,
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
    let q = a.query.trim().to_string();
    let Some(t) = &a.tree else { return };
    if q.chars().count() < a.cfg.search_min.max(1) as usize {
        a.hits = None;
        return;
    }
    let ascii = q.is_ascii();
    let needle = q.to_lowercase();
    let nb = needle.as_bytes();
    let mut hits: Vec<u32> = (1..t.len() as u32)
        .filter(|&i| {
            // Deleted since the scan.
            if t.node(i).parent == NONE {
                return false;
            }
            let name = t.name(i);
            if ascii {
                name.len() >= nb.len()
                    && name
                        .as_bytes()
                        .windows(nb.len())
                        .any(|w| w.eq_ignore_ascii_case(nb))
            } else {
                name.to_lowercase().contains(&needle)
            }
        })
        .collect();
    hits.retain(|&i| t.is_alive(i));
    hits.sort_unstable_by_key(|&x| std::cmp::Reverse(t.node(x).size));
    hits.truncate(a.cfg.search_hits as usize);
    a.hits = Some(hits);
}
