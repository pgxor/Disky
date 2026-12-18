//! Every setting Disky has, kept in `%LOCALAPPDATA%\Disky\settings.ini`.
//! The app's Settings page edits these; this module only stores them.
//!
//! The file is plain `key = value` lines, one per setting; list settings
//! repeat their key once per item. Unknown keys are ignored and missing ones
//! take their default, so the file can be edited by hand.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    // General
    /// "system", "last" or a drive letter.
    pub start_drive: String,
    pub last_drive: String,
    pub scan_on_start: bool,
    /// Sidebar page shown at start.
    pub start_page: i32,
    pub remember_layout: bool,
    pub sidebar_collapsed: bool,
    pub cards_hidden: bool,
    /// The Disk Map table's width in logical pixels (dragged with the handle).
    pub table_width: i32,

    // Scanning
    /// 0 automatic (NTFS file table, else walk), 1 always walk folders.
    pub scan_method: i32,
    /// Keep scan results in a memory-mapped temp file.
    pub spill: bool,
    /// Folder for that file; empty means the Windows temp folder.
    pub spill_dir: String,
    /// Worker threads for scanning and sweeping; 0 means one per CPU.
    pub threads: i32,
    /// Follow NTFS drives' change journals after a scan.
    pub live_updates: bool,
    /// Keep each NTFS drive's last scan in `%LOCALAPPDATA%\Disky\cache`
    /// and, at the next start, catch it up from the change journal.
    pub scan_cache: bool,

    // Disk Map
    pub map_mode: i32,
    pub map_depth: i32,
    pub max_tiles: i32,
    pub min_area: i32,
    pub tile_gap: i32,
    pub tile_pad: i32,
    pub table_rows: i32,
    pub search_hits: i32,
    pub search_min: i32,
    pub list_files: i32,

    // Files and deleting
    pub files_count: i32,
    pub show_system: bool,
    pub forgotten_age: i32,
    pub forgotten_min: i32,
    /// Folders Disky never deletes from, on any page.
    pub protected: Vec<String>,
    pub delete_permanent: bool,
    pub confirm_delete: bool,
    /// Show who owns each item in the Disk Map table.
    pub show_owner: bool,
    /// "Compress to save space": 0 XPRESS 4K (fastest) … 3 LZX (smallest).
    pub compress_algo: i32,

    // Duplicates
    pub dup_min: i32,
    pub dup_groups: i32,
    pub dup_threads: i32,
    /// Which copy "Select extra copies" keeps: 0 oldest, 1 newest,
    /// 2 shortest path, 3 longest path.
    pub dup_keep: i32,

    // Junk Sweeper
    pub junk_disky: bool,
    pub junk_bleachbit: bool,
    pub junk_winapp2: bool,
    /// After a scan, tick 0 recommended items, 1 everything, 2 nothing.
    pub junk_select: i32,
    pub junk_autoscan: bool,
    pub junk_min_age_hours: i32,
    pub junk_custom: Vec<String>,
    pub junk_hidden: Vec<String>,
    /// Move swept files to the Recycle Bin instead of deleting them.
    pub junk_to_bin: bool,

    // History
    pub hist_record: bool,
    pub hist_keep: i32,
    pub hist_depth: i32,
    pub hist_min_mb: i32,
    pub hist_bars: i32,
    pub hist_min_change_mb: i32,

    // Recycle Bin
    pub bin_badge: bool,

    // Appearance
    /// 0 Windows (KB, 1024), 1 IEC (KiB), 2 SI (kB, 1000).
    pub size_units: i32,
    /// Interface size in percent of Windows' own scaling.
    pub ui_scale: i32,
    /// 0 light, 1 dark, 2 like Windows' app mode.
    pub theme: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            start_drive: "system".into(),
            last_drive: String::new(),
            scan_on_start: true,
            start_page: 0,
            remember_layout: true,
            sidebar_collapsed: false,
            cards_hidden: false,
            table_width: TABLE_WIDTH,
            scan_method: 0,
            spill: true,
            spill_dir: String::new(),
            threads: 0,
            live_updates: true,
            scan_cache: true,
            map_mode: 0,
            map_depth: 3,
            max_tiles: 1500,
            min_area: 140,
            tile_gap: 3,
            tile_pad: 3,
            table_rows: 2000,
            search_hits: 1000,
            search_min: 2,
            list_files: 500,
            files_count: 1000,
            show_system: false,
            forgotten_age: 1,
            forgotten_min: 1,
            protected: Vec::new(),
            delete_permanent: false,
            confirm_delete: true,
            show_owner: false,
            compress_algo: 3,
            dup_min: 0,
            dup_groups: 500,
            dup_threads: 4,
            dup_keep: 0,
            junk_disky: true,
            junk_bleachbit: true,
            junk_winapp2: true,
            junk_select: 0,
            junk_autoscan: true,
            junk_min_age_hours: 0,
            junk_custom: Vec::new(),
            junk_hidden: Vec::new(),
            junk_to_bin: false,
            hist_record: true,
            hist_keep: 100,
            hist_depth: 3,
            hist_min_mb: 10,
            hist_bars: 30,
            hist_min_change_mb: 1,
            bin_badge: true,
            size_units: 0,
            ui_scale: 100,
            theme: 2,
        }
    }
}

/// `%LOCALAPPDATA%\Disky`.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Disky"))
}

pub fn file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.ini"))
}

/// The allowed values of a number setting, smallest first.
pub fn steps(key: &str) -> &'static [i32] {
    match key {
        "threads" => &[0, 1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64],
        "map_depth" | "hist_depth" => &[1, 2, 3, 4, 5, 6],
        "max_tiles" => &[200, 300, 500, 800, 1000, 1500, 2000, 3000, 4000, 5000],
        "min_area" => &[30, 50, 80, 100, 140, 200, 300, 500, 800],
        "tile_gap" => &[0, 1, 2, 3, 4, 5, 6, 8],
        "tile_pad" => &[0, 1, 2, 3, 4, 5, 6, 8],
        "table_rows" => &[200, 500, 1000, 2000, 5000, 10000, 20000, 50000],
        "search_hits" => &[100, 250, 500, 1000, 2500, 5000, 10000, 25000],
        "search_min" => &[1, 2, 3, 4],
        "list_files" => &[100, 250, 500, 1000, 2000, 5000],
        "files_count" => &[100, 250, 500, 1000, 2000, 5000, 10000, 25000],
        "dup_groups" => &[100, 250, 500, 1000, 2000, 5000, 10000],
        "dup_threads" => &[1, 2, 3, 4, 6, 8, 12, 16],
        "junk_min_age_hours" => &[0, 1, 2, 6, 12, 24, 48, 72, 168, 336, 720],
        "hist_keep" => &[10, 25, 50, 100, 200, 500, 1000],
        "hist_min_mb" => &[1, 5, 10, 25, 50, 100, 250, 500, 1000],
        "hist_bars" => &[10, 20, 30, 50, 75, 100],
        "hist_min_change_mb" => &[1, 5, 10, 50, 100, 500, 1000],
        "ui_scale" => &[75, 80, 90, 100, 110, 125, 150, 175, 200],
        _ => &[],
    }
}

impl Settings {
    pub fn flag(&mut self, key: &str) -> Option<&mut bool> {
        Some(match key {
            "scan_on_start" => &mut self.scan_on_start,
            "remember_layout" => &mut self.remember_layout,
            "sidebar_collapsed" => &mut self.sidebar_collapsed,
            "cards_hidden" => &mut self.cards_hidden,
            "spill" => &mut self.spill,
            "show_system" => &mut self.show_system,
            "delete_permanent" => &mut self.delete_permanent,
            "confirm_delete" => &mut self.confirm_delete,
            "junk_disky" => &mut self.junk_disky,
            "junk_bleachbit" => &mut self.junk_bleachbit,
            "junk_winapp2" => &mut self.junk_winapp2,
            "junk_autoscan" => &mut self.junk_autoscan,
            "hist_record" => &mut self.hist_record,
            "bin_badge" => &mut self.bin_badge,
            "live_updates" => &mut self.live_updates,
            "scan_cache" => &mut self.scan_cache,
            "show_owner" => &mut self.show_owner,
            "junk_to_bin" => &mut self.junk_to_bin,
            _ => return None,
        })
    }

    /// Choice and number settings.
    pub fn int(&mut self, key: &str) -> Option<&mut i32> {
        Some(match key {
            "start_page" => &mut self.start_page,
            "scan_method" => &mut self.scan_method,
            "threads" => &mut self.threads,
            "map_mode" => &mut self.map_mode,
            "map_depth" => &mut self.map_depth,
            "table_width" => &mut self.table_width,
            "max_tiles" => &mut self.max_tiles,
            "min_area" => &mut self.min_area,
            "tile_gap" => &mut self.tile_gap,
            "tile_pad" => &mut self.tile_pad,
            "table_rows" => &mut self.table_rows,
            "search_hits" => &mut self.search_hits,
            "search_min" => &mut self.search_min,
            "list_files" => &mut self.list_files,
            "files_count" => &mut self.files_count,
            "forgotten_age" => &mut self.forgotten_age,
            "forgotten_min" => &mut self.forgotten_min,
            "dup_min" => &mut self.dup_min,
            "dup_groups" => &mut self.dup_groups,
            "dup_threads" => &mut self.dup_threads,
            "dup_keep" => &mut self.dup_keep,
            "junk_select" => &mut self.junk_select,
            "junk_min_age_hours" => &mut self.junk_min_age_hours,
            "hist_keep" => &mut self.hist_keep,
            "hist_depth" => &mut self.hist_depth,
            "hist_min_mb" => &mut self.hist_min_mb,
            "hist_bars" => &mut self.hist_bars,
            "hist_min_change_mb" => &mut self.hist_min_change_mb,
            "size_units" => &mut self.size_units,
            "ui_scale" => &mut self.ui_scale,
            "theme" => &mut self.theme,
            "compress_algo" => &mut self.compress_algo,
            _ => return None,
        })
    }

    pub fn list(&mut self, key: &str) -> Option<&mut Vec<String>> {
        Some(match key {
            "protected" => &mut self.protected,
            "junk_custom" => &mut self.junk_custom,
            "junk_hidden" => &mut self.junk_hidden,
            _ => return None,
        })
    }

    pub fn string(&mut self, key: &str) -> Option<&mut String> {
        Some(match key {
            "start_drive" => &mut self.start_drive,
            "last_drive" => &mut self.last_drive,
            "spill_dir" => &mut self.spill_dir,
            _ => return None,
        })
    }

    /// Keeps every value in its allowed range.
    fn clamp(&mut self) {
        self.start_page = if [0, 1, 2, 3, 4, 5, 6, 7, 8].contains(&self.start_page) {
            self.start_page
        } else {
            0
        };
        self.scan_method = self.scan_method.clamp(0, 1);
        self.map_mode = self.map_mode.clamp(0, 3);
        self.forgotten_age = self.forgotten_age.clamp(0, 3);
        self.forgotten_min = self.forgotten_min.clamp(0, 2);
        self.dup_min = self.dup_min.clamp(0, 2);
        self.dup_keep = self.dup_keep.clamp(0, 3);
        self.junk_select = self.junk_select.clamp(0, 2);
        self.size_units = self.size_units.clamp(0, 2);
        self.theme = self.theme.clamp(0, 2);
        self.compress_algo = self.compress_algo.clamp(0, 3);
        self.table_width = self.table_width.clamp(TABLE_WIDTH_MIN, TABLE_WIDTH_MAX);
        for key in [
            "threads",
            "map_depth",
            "max_tiles",
            "min_area",
            "tile_gap",
            "tile_pad",
            "table_rows",
            "search_hits",
            "search_min",
            "list_files",
            "files_count",
            "dup_groups",
            "dup_threads",
            "junk_min_age_hours",
            "hist_keep",
            "hist_depth",
            "hist_min_mb",
            "hist_bars",
            "hist_min_change_mb",
            "ui_scale",
        ] {
            let allowed = steps(key);
            if let Some(v) = self.int(key) {
                // Snap to the nearest allowed value.
                let best = allowed
                    .iter()
                    .copied()
                    .min_by_key(|a| (i64::from(*a) - i64::from(*v)).abs())
                    .unwrap_or(*v);
                *v = best;
            }
        }
    }

    pub fn to_text(&self) -> String {
        let mut s = self.clone();
        let mut out = String::from(
            "; Disky settings. Edit with Disky's Settings page, or by hand while Disky is closed\n\
             ; (or use Settings > Advanced > Reload settings from file).\n\n",
        );
        let mut keys: Vec<&str> = Vec::new();
        keys.extend(STRINGS);
        keys.extend(FLAGS);
        keys.extend(INTS);
        for k in keys {
            if let Some(v) = s.string(k) {
                out += &format!("{k} = {v}\n");
            } else if let Some(v) = s.flag(k) {
                out += &format!("{k} = {}\n", if *v { "true" } else { "false" });
            } else if let Some(v) = s.int(k) {
                out += &format!("{k} = {v}\n");
            }
        }
        for k in LISTS {
            if let Some(items) = s.list(k) {
                for item in items.iter().filter(|i| !i.trim().is_empty()) {
                    out += &format!("{k} = {item}\n");
                }
            }
        }
        out
    }

    pub fn from_text(text: &str) -> Settings {
        let mut s = Settings::default();
        let mut lists_seen: Vec<&str> = Vec::new();
        for line in text.lines() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            if let Some(f) = s.flag(k) {
                *f = matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on");
            } else if let Some(i) = s.int(k) {
                if let Ok(n) = v.parse() {
                    *i = n;
                }
            } else if let Some(st) = s.string(k) {
                *st = v.to_string();
            } else if let Some(key) = LISTS.iter().find(|l| **l == k) {
                if !lists_seen.contains(key) {
                    lists_seen.push(key);
                    s.list(k).unwrap().clear();
                }
                s.list(k).unwrap().push(v.to_string());
            }
        }
        s.clamp();
        s
    }
}

const STRINGS: [&str; 3] = ["start_drive", "last_drive", "spill_dir"];
const FLAGS: [&str; 18] = [
    "scan_on_start",
    "remember_layout",
    "sidebar_collapsed",
    "cards_hidden",
    "spill",
    "show_system",
    "delete_permanent",
    "confirm_delete",
    "junk_disky",
    "junk_bleachbit",
    "junk_winapp2",
    "junk_autoscan",
    "hist_record",
    "bin_badge",
    "live_updates",
    "scan_cache",
    "show_owner",
    "junk_to_bin",
];
/// The Disk Map table's default width in logical pixels, and its limits.
pub const TABLE_WIDTH: i32 = 430;
pub const TABLE_WIDTH_MIN: i32 = 240;
pub const TABLE_WIDTH_MAX: i32 = 3000;

const INTS: [&str; 32] = [
    "table_width",
    "compress_algo",
    "start_page",
    "scan_method",
    "threads",
    "map_mode",
    "map_depth",
    "max_tiles",
    "min_area",
    "tile_gap",
    "tile_pad",
    "table_rows",
    "search_hits",
    "search_min",
    "list_files",
    "files_count",
    "forgotten_age",
    "forgotten_min",
    "dup_min",
    "dup_groups",
    "dup_threads",
    "dup_keep",
    "junk_select",
    "junk_min_age_hours",
    "hist_keep",
    "hist_depth",
    "hist_min_mb",
    "hist_bars",
    "hist_min_change_mb",
    "size_units",
    "ui_scale",
    "theme",
];
const LISTS: [&str; 3] = ["protected", "junk_custom", "junk_hidden"];

/// Reads the settings file; defaults if there is none.
pub fn load() -> Settings {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| Settings::from_text(&t))
        .unwrap_or_default()
}

/// Writes the settings file (a new file, then a rename, never through a
/// link: see `safedel::write_file`).
pub fn save(s: &Settings) -> std::io::Result<()> {
    let Some(f) = file() else {
        return Ok(());
    };
    crate::safedel::write_file(&f, s.to_text().as_bytes())
}

/// Whether `path` (any case) is a protected folder or inside one.
pub fn is_protected(protected: &[String], path: &str) -> bool {
    let p = path.to_lowercase();
    protected.iter().any(|k| {
        let k = k.trim().trim_end_matches('\\').to_lowercase();
        !k.is_empty()
            && (p == k
                || (p.len() > k.len() && p.starts_with(&k) && p.as_bytes()[k.len()] == b'\\'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Settings {
            protected: vec![r"D:\Photos".into(), r"C:\Work".into()],
            junk_custom: vec![r"%LocalAppData%\MyApp\Cache|*|RECURSE".into()],
            max_tiles: 3000,
            confirm_delete: false,
            start_drive: "D".into(),
            ..Settings::default()
        };
        let back = Settings::from_text(&s.to_text());
        assert_eq!(back, s);
    }

    #[test]
    fn snaps_bad_values() {
        let s =
            Settings::from_text("max_tiles = 1234567\nmap_mode = 9\nstart_page = 11\nnonsense\n");
        assert_eq!(s.max_tiles, 5000);
        assert_eq!(s.map_mode, 3);
        assert_eq!(s.start_page, 0);
    }

    #[test]
    fn protected_paths() {
        let p = vec![r"C:\Work\".to_string()];
        assert!(is_protected(&p, r"c:\work"));
        assert!(is_protected(&p, r"C:\Work\a.txt"));
        assert!(!is_protected(&p, r"C:\Workshop\a.txt"));
    }
}
