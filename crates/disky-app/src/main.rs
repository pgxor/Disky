// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod admin;
mod colors;
mod crash;
mod dupes_page;
mod explorer_menu;
mod files;
mod history_page;
mod jobs;
mod junk_page;
mod live;
mod map_page;
mod owner;
mod recycle_page;
mod scan;
mod settings;
mod settings_page;
mod shell;
mod space_page;
mod theme;
mod trash;
mod view;
mod window;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use disky_core::insights::Insights;
use disky_core::volumes::{self, Volume};
use disky_core::{NONE, ROOT, Tree};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};

use scan::save_cache;
pub(crate) use scan::{open_drive, start_scan};
pub(crate) use view::*;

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
    /// The drive the tree belongs to.
    tree_letter: char,
    /// When that drive was really scanned (an older time for a saved scan).
    scanned_at: i64,
    /// The tree came from the scan cache rather than a scan.
    from_cache: bool,
    /// The journal position the saved scan on disk is up to date with.
    cache_pos: Option<(u64, i64)>,
    /// A folder to show once the scan is in (`Disky.exe D:\Games`).
    open_path: Option<String>,
    /// Counts scans, so a background job can tell its tree was replaced.
    scan_gen: u64,
    /// Compressing in the background (see jobs.rs).
    job: jobs::Job,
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
    /// The Hidden Space page.
    space: space_page::Space,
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
            tree_letter: 'C',
            scanned_at: 0,
            from_cache: false,
            cache_pos: None,
            open_path: None,
            scan_gen: 0,
            job: jobs::Job::default(),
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
            space: space_page::Space::default(),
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
    crash::install();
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
    // `Disky.exe D:\Games` (the Explorer menu uses this): open that folder.
    let open_path = std::env::args_os()
        .nth(1)
        .map(|p| p.to_string_lossy().trim().trim_matches('"').to_string())
        .filter(|p| p.len() >= 2 && p.as_bytes()[0].is_ascii_alphabetic() && &p[1..2] == ":");
    let start_drive = match (&open_path, cfg.start_drive.as_str()) {
        (Some(p), _) => p.chars().next().unwrap_or(system_drive),
        (None, "system") => system_drive,
        (None, "last") => cfg.last_drive.chars().next().unwrap_or(system_drive),
        (None, d) => d.chars().next().unwrap_or(system_drive),
    }
    .to_ascii_uppercase();
    let (scan_now, start_page) = (
        cfg.scan_on_start || open_path.is_some(),
        if open_path.is_some() {
            0
        } else {
            cfg.start_page
        },
    );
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
        a.open_path = open_path;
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
    space_page::wire(&ui);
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
        open_drive(&ui);
    }
    let r = ui.run();
    // Keep what live updates learned for the next start.
    with_app(save_cache);
    r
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
            open_drive(&ui);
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
