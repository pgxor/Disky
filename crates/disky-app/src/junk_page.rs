//! The Junk Sweeper page: caches, temporary files, logs and crash dumps from
//! Windows and installed programs, measured and then deleted on request.
//!
//! The rules (Disky's, BleachBit's and Winapp2's) are parsed on a worker
//! thread for each scan or clean and dropped afterwards. Only the found items
//! stay in memory.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use disky_core::junk::{self, Env, GROUPS, Group};
use disky_core::{units, volumes};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::{App, AppWindow, JunkRow, ListRow, model, with_app};

pub const PAGE: i32 = 5;

/// A rule that found something.
pub struct Item {
    rule: u32,
    name: String,
    group: Group,
    recommended: bool,
    warning: Option<String>,
    files: u64,
    bytes: u64,
    place: String,
}

#[derive(Default)]
pub struct Junk {
    /// Scanning or cleaning.
    pub running: bool,
    cleaning: bool,
    cancel: Option<Arc<AtomicBool>>,
    /// None until a scan has finished.
    items: Option<Vec<Item>>,
    detected: u32,
    /// Ticked rules.
    selected: HashSet<u32>,
    /// Groups folded shut, by index in `GROUPS`.
    collapsed: HashSet<usize>,
    /// Polls the worker's progress.
    timer: Option<Timer>,
    /// The running scan was stopped because Settings changed the rules.
    stale: bool,
}

/// The rule choices from Settings, copied for a worker thread.
struct RuleSet {
    disky: bool,
    bleachbit: bool,
    winapp2: bool,
    custom: String,
    /// The user's rules file (`junk::user_rules_file`), if there is one.
    file: String,
    /// Clean into the Recycle Bin instead of deleting.
    to_bin: bool,
    keep: Vec<String>,
    min_age: u64,
    hidden: Vec<String>,
    select: i32,
}

impl RuleSet {
    fn of(a: &App) -> RuleSet {
        let c = &a.cfg;
        RuleSet {
            disky: c.junk_disky,
            bleachbit: c.junk_bleachbit,
            winapp2: c.junk_winapp2,
            custom: junk::custom_rules_text(&c.junk_custom),
            file: read_rules_file(),
            to_bin: c.junk_to_bin,
            keep: c.protected.clone(),
            min_age: c.junk_min_age_hours.max(0) as u64 * 3600,
            hidden: c
                .junk_hidden
                .iter()
                .map(|h| h.trim().to_lowercase())
                .collect(),
            select: c.junk_select,
        }
    }

    /// The rules, in the same order every time for the same settings, so a
    /// clean finds the rules the scan numbered.
    fn rules(&self) -> Vec<junk::Rule<'_>> {
        let mut r = junk::rules_from(self.disky, self.bleachbit, self.winapp2);
        r.extend(junk::parse(&self.custom, junk::Source::Custom));
        r.extend(junk::parse(&self.file, junk::Source::Custom));
        r
    }

    fn env(&self) -> Env {
        Env::current()
            .with_keep(&self.keep)
            .with_min_age(self.min_age)
    }
}

/// The user's rules file, at most 4 MB of it.
fn read_rules_file() -> String {
    use std::io::Read;
    let Some(p) = junk::user_rules_file() else {
        return String::new();
    };
    let mut buf = Vec::new();
    if let Ok(f) = std::fs::File::open(p) {
        let _ = f.take(4 << 20).read_to_end(&mut buf);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Opens the user's rules file in its editor, creating it with examples first.
pub fn open_rules_file() {
    let Some(p) = junk::user_rules_file() else {
        return;
    };
    if !p.exists() {
        let _ = disky_core::safedel::write_file(&p, junk::USER_RULES_TEMPLATE.as_bytes());
    }
    crate::shell::open(&p.to_string_lossy());
}

/// "Show files": the files one item would clean, largest first.
fn preview(ui: &AppWindow, id: i32) {
    let Some((set, name)) = with_app(|a| {
        let item = a
            .junk
            .items
            .iter()
            .flatten()
            .find(|i| i.rule as i32 == id)?;
        Some((RuleSet::of(a), item.name.clone()))
    }) else {
        return;
    };
    ui.set_list_title(name.clone().into());
    ui.set_list_sub("Looking…".into());
    ui.set_list_rows(model(Vec::new()));
    ui.set_list_open(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let rules = set.rules();
        let env = set.env();
        let mut files = rules
            .get(id as usize)
            .map(|r| junk::files_of(r, &env, &AtomicBool::new(false)))
            .unwrap_or_default();
        drop(rules);
        files.sort_unstable_by_key(|f| std::cmp::Reverse(f.1));
        let (count, bytes) = (files.len(), files.iter().map(|f| f.1).sum::<u64>());
        const SHOWN: usize = 1000;
        let rows: Vec<ListRow> = files
            .iter()
            .take(SHOWN)
            .map(|(p, len)| ListRow {
                name: p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .into(),
                detail: p
                    .parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .into(),
                size: units::size(*len).into(),
            })
            .collect();
        let sub = format!(
            "{} files, {}{}. Cleaning removes these{}; files in use are skipped.",
            units::count(count as u64),
            units::size(bytes),
            if count > SHOWN {
                format!(" (the largest {} are listed)", units::count(SHOWN as u64))
            } else {
                String::new()
            },
            if set.to_bin {
                " to the Recycle Bin"
            } else {
                " for good"
            }
        );
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if ui.get_list_open() && ui.get_list_title().as_str() == name {
                ui.set_list_sub(sub.into());
                ui.set_list_rows(model(rows));
            }
        });
    });
}

/// Moves the files of rules `which` to the Recycle Bin.
fn clean_to_bin(
    rules: &[junk::Rule],
    which: &[u32],
    env: &Env,
    done: &AtomicU32,
    cancel: &AtomicBool,
) -> junk::Cleaned {
    let mut c = junk::Cleaned::default();
    let mut seen = HashSet::new();
    for &i in which {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(r) = rules.get(i as usize) else {
            continue;
        };
        let files: Vec<(String, u64)> = junk::files_of(r, env, cancel)
            .into_iter()
            .map(|(p, l)| (p.to_string_lossy().into_owned(), l))
            .filter(|(p, _)| seen.insert(p.to_lowercase()))
            .collect();
        for chunk in files.chunks(200) {
            let paths: Vec<String> = chunk.iter().map(|f| f.0.clone()).collect();
            for (ok, (_, len)) in crate::trash::remove(&paths, false).into_iter().zip(chunk) {
                if ok {
                    c.files += 1;
                    c.bytes += len;
                } else {
                    c.failed += 1;
                }
            }
        }
        done.fetch_add(1, Ordering::Relaxed);
    }
    c
}

/// A junk setting changed: earlier results no longer match the rules.
pub fn invalidate(a: &mut App) {
    if a.junk.cleaning {
        return;
    }
    if let Some(c) = &a.junk.cancel {
        c.store(true, Ordering::Relaxed);
        a.junk.stale = true;
    }
    a.junk.items = None;
    a.junk.selected.clear();
}

fn selected_items(a: &App) -> Vec<&Item> {
    a.junk
        .items
        .iter()
        .flatten()
        .filter(|i| a.junk.selected.contains(&i.rule))
        .collect()
}

pub fn push(ui: &AppWindow, a: &App) {
    let j = &a.junk;
    ui.set_junk_running(j.running);
    ui.set_junk_scanned(j.items.is_some());
    ui.set_files_note(a.files_note.as_str().into());

    let Some(items) = &j.items else {
        ui.set_junk_rows(model(Vec::new()));
        ui.set_junk_sub(
            if j.running || a.cfg.junk_autoscan {
                "Finds caches, temporary files, logs and crash dumps that Windows and your programs can do without."
            } else {
                "Finds caches, temporary files, logs and crash dumps that Windows and your programs can do without. Press Scan now to look."
            }
            .into(),
        );
        ui.set_junk_selection(Default::default());
        ui.set_junk_any(false);
        ui.set_junk_all(false);
        ui.set_junk_clean_text("Clean".into());
        return;
    };

    let total: u64 = items.iter().map(|i| i.bytes).sum();
    ui.set_junk_sub(
        if items.is_empty() {
            format!(
                "Nothing to clean. Checked Windows and {} installed programs.",
                units::count(j.detected as u64)
            )
        } else {
            format!(
                "{} in {} items from Windows and {} installed programs. Ticked items are safe to remove; the others hold things you may want, such as cookies, history or settings.",
                units::size(total),
                units::count(items.len() as u64),
                units::count(j.detected as u64)
            )
        }
        .into(),
    );

    let mut rows: Vec<JunkRow> = Vec::new();
    for (gi, g) in GROUPS.iter().enumerate() {
        let mut members: Vec<&Item> = items.iter().filter(|i| i.group == *g).collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by_key(|i| std::cmp::Reverse(i.bytes));
        let bytes: u64 = members.iter().map(|i| i.bytes).sum();
        let files: u64 = members.iter().map(|i| i.files).sum();
        let ticked = members
            .iter()
            .filter(|i| j.selected.contains(&i.rule))
            .count();
        let collapsed = j.collapsed.contains(&gi);
        rows.push(JunkRow {
            header: true,
            id: gi as i32,
            name: g.name().into(),
            note: format!(
                "{} {}",
                members.len(),
                if members.len() == 1 { "item" } else { "items" }
            )
            .into(),
            warn: false,
            place: Default::default(),
            files: units::count(files).into(),
            size: units::size(bytes).into(),
            checked: ticked == members.len(),
            partial: ticked > 0 && ticked < members.len(),
            collapsed,
        });
        if collapsed {
            continue;
        }
        for i in members {
            let (note, warn) = match &i.warning {
                Some(w) => (w.clone(), true),
                None if !i.recommended => (
                    "May remove personal data, settings or files needed later".to_string(),
                    false,
                ),
                None => (String::new(), false),
            };
            rows.push(JunkRow {
                header: false,
                id: i.rule as i32,
                name: i.name.as_str().into(),
                note: note.into(),
                warn,
                place: i.place.as_str().into(),
                files: units::count(i.files).into(),
                size: units::size(i.bytes).into(),
                checked: j.selected.contains(&i.rule),
                partial: false,
                collapsed: false,
            });
        }
    }
    crate::update_rows(ui.get_junk_rows(), rows, |m| ui.set_junk_rows(m));

    let sel = selected_items(a);
    let sel_bytes: u64 = sel.iter().map(|i| i.bytes).sum();
    ui.set_junk_selection(
        if sel.is_empty() {
            "Nothing selected. Tick the items to clean.".to_string()
        } else {
            format!(
                "{} of {} items selected · {} in {} files",
                units::count(sel.len() as u64),
                units::count(items.len() as u64),
                units::size(sel_bytes),
                units::count(sel.iter().map(|i| i.files).sum())
            )
        }
        .into(),
    );
    ui.set_junk_any(!sel.is_empty());
    ui.set_junk_all(!items.is_empty() && sel.len() == items.len());
    ui.set_junk_clean_text(
        if j.cleaning {
            "Cleaning…".to_string()
        } else if sel.is_empty() {
            "Clean".to_string()
        } else {
            format!("Clean {}", units::size(sel_bytes))
        }
        .into(),
    );
}

/// Shows the worker's progress until it finishes. The worker sets `total`
/// once it knows it.
fn watch(ui: &AppWindow, a: &mut App, done: Arc<AtomicU32>, total: Arc<AtomicU32>) {
    ui.set_junk_progress(0.0);
    let timer = Timer::default();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(100), move || {
        if let Some(ui) = weak.upgrade() {
            let t = total.load(Ordering::Relaxed);
            let p = if t == 0 {
                0.0
            } else {
                done.load(Ordering::Relaxed) as f32 / t as f32
            };
            ui.set_junk_progress(p.min(1.0));
        }
    });
    a.junk.timer = Some(timer);
}

/// Measures everything the rules would clean, on a worker thread.
pub fn start_scan(ui: &AppWindow) {
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicU32::new(0));
    let total = Arc::new(AtomicU32::new(0));
    let started = with_app(|a| {
        if a.junk.running {
            return None;
        }
        a.junk.running = true;
        a.junk.cleaning = false;
        a.junk.cancel = Some(cancel.clone());
        ui.set_junk_progress_text(
            "Checking which programs are installed and measuring their junk…".into(),
        );
        watch(ui, a, done.clone(), total.clone());
        push(ui, a);
        Some(RuleSet::of(a))
    });
    let Some(set) = started else {
        return;
    };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let rules = set.rules();
        total.store(rules.len() as u32, Ordering::Relaxed);
        let env = set.env();
        let scan = junk::scan(&rules, &env, &done, &cancel);
        let hidden = &set.hidden;
        let items: Vec<Item> = scan
            .found
            .into_iter()
            .filter(|f| {
                hidden.is_empty() || !hidden.contains(&rules[f.rule as usize].name.to_lowercase())
            })
            .map(|f| {
                let r = &rules[f.rule as usize];
                Item {
                    rule: f.rule,
                    name: r.name.to_string(),
                    group: r.group,
                    recommended: r.recommended,
                    warning: r.warning.map(str::to_string),
                    files: f.files,
                    bytes: f.bytes,
                    place: f.place,
                }
            })
            .collect();
        drop(rules);
        let cancelled = cancel.load(Ordering::Relaxed);
        let detected = scan.detected;
        let select = set.select;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                let j = &mut a.junk;
                j.running = false;
                j.cancel = None;
                j.timer = None;
                let stale = std::mem::take(&mut j.stale);
                if cancelled {
                    if stale {
                        // Settings changed mid-scan; scan again if the page is open.
                        if a.page == PAGE {
                            let ui2 = ui.clone_strong();
                            slint::Timer::single_shot(Duration::ZERO, move || start_scan(&ui2));
                        }
                    } else {
                        a.files_note = "Scan stopped.".into();
                    }
                } else {
                    // Keep earlier choices; new items start as recommended.
                    let before: HashSet<u32> = j.items.iter().flatten().map(|i| i.rule).collect();
                    j.selected = items
                        .iter()
                        .filter(|i| {
                            if before.contains(&i.rule) {
                                j.selected.contains(&i.rule)
                            } else {
                                match select {
                                    1 => true,
                                    2 => false,
                                    _ => i.recommended,
                                }
                            }
                        })
                        .map(|i| i.rule)
                        .collect();
                    j.items = Some(items);
                    j.detected = detected;
                }
                push(&ui, a);
            });
        });
    });
}

/// Deletes the selected items' files, then scans again.
fn clean(ui: &AppWindow) {
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicU32::new(0));
    let which = with_app(|a| {
        if a.junk.running {
            return None;
        }
        let which: Vec<u32> = selected_items(a).iter().map(|i| i.rule).collect();
        if which.is_empty() {
            return None;
        }
        a.junk.running = true;
        a.junk.cleaning = true;
        a.junk.cancel = Some(cancel.clone());
        a.files_note.clear();
        ui.set_junk_progress_text("Deleting junk files…".into());
        watch(
            ui,
            a,
            done.clone(),
            Arc::new(AtomicU32::new(which.len() as u32)),
        );
        push(ui, a);
        Some((which, RuleSet::of(a)))
    });
    let Some((which, set)) = which else { return };
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let rules = set.rules();
        let env = set.env();
        let c = if set.to_bin {
            clean_to_bin(&rules, &which, &env, &done, &cancel)
        } else {
            junk::clean(&rules, &which, &env, &done, &cancel)
        };
        drop(rules);
        let stopped = cancel.load(Ordering::Relaxed);
        let mut note = if set.to_bin {
            format!(
                "{}Moved {} files ({}) to the Recycle Bin. Empty it to free the space.",
                if stopped { "Stopped. " } else { "" },
                units::count(c.files),
                units::size(c.bytes)
            )
        } else {
            format!(
                "{}Freed {} by deleting {} files.",
                if stopped { "Stopped. " } else { "" },
                units::size(c.bytes),
                units::count(c.files)
            )
        };
        if c.failed > 0 {
            note += &format!(
                " {} files were in use and were left alone; close the programs using them (often a web browser) and clean again.",
                units::count(c.failed)
            );
        }
        note += " Rescan the drive to update the Disk Map.";
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.junk.running = false;
                a.junk.cleaning = false;
                a.junk.cancel = None;
                a.junk.timer = None;
                a.files_note = note;
                // Free space changed.
                let letter = a.volumes.get(a.vol).map(|v| v.letter);
                a.volumes = volumes::list();
                a.vol = a
                    .volumes
                    .iter()
                    .position(|v| Some(v.letter) == letter)
                    .unwrap_or(0);
                crate::refresh_volumes(&ui, a);
                crate::refresh_header(&ui, a);
            });
            // Measure again, so the list shows what's left.
            start_scan(&ui);
        });
    });
}

/// The page was opened: scan the first time.
pub fn first_scan(ui: &AppWindow) {
    let needed = with_app(|a| a.junk.items.is_none() && !a.junk.running && a.cfg.junk_autoscan);
    if needed {
        start_scan(ui);
    }
}

/// The confirmation dialog's button was pressed.
pub fn confirmed(ui: &AppWindow) {
    clean(ui);
}

fn ask(ui: &AppWindow) {
    let text = with_app(|a| {
        if a.junk.running {
            return None;
        }
        let mut sel = selected_items(a);
        if sel.is_empty() {
            return None;
        }
        sel.sort_by_key(|i| std::cmp::Reverse(i.bytes));
        let bytes: u64 = sel.iter().map(|i| i.bytes).sum();
        let mut text = if a.cfg.junk_to_bin {
            format!(
                "This moves {} of junk files to the Recycle Bin (Settings > Junk Sweeper). Files that programs have open are skipped.\n",
                units::size(bytes)
            )
        } else {
            format!(
                "This permanently deletes {} of junk files; they don't go to the Recycle Bin. Files that programs have open are skipped.\n",
                units::size(bytes)
            )
        };
        for i in sel.iter().take(5) {
            text += &format!("\n• {}  ({})", i.name, units::size(i.bytes));
        }
        if sel.len() > 5 {
            text += &format!("\n• and {} more", units::count(sel.len() as u64 - 5));
        }
        let personal: Vec<&str> = sel
            .iter()
            .filter(|i| !i.recommended || i.warning.is_some())
            .map(|i| i.name.as_str())
            .collect();
        if !personal.is_empty() {
            text += &format!(
                "\n\nIncludes {} {} that may remove personal data or settings: {}{}",
                personal.len(),
                if personal.len() == 1 { "item" } else { "items" },
                personal
                    .iter()
                    .take(4)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", "),
                if personal.len() > 4 { ", …" } else { "" }
            );
        }
        Some((
            format!(
                "Clean {} {}?",
                units::count(sel.len() as u64),
                if sel.len() == 1 { "item" } else { "items" }
            ),
            text,
        ))
    });
    let Some((title, text)) = text else { return };
    ui.set_confirm_title(title.into());
    ui.set_confirm_text(text.into());
    ui.set_confirm_button("Clean".into());
    ui.set_confirm_open(true);
}

pub fn wire(ui: &AppWindow) {
    let w = ui.as_weak();
    ui.on_junk_scan(move || {
        let ui = w.unwrap();
        with_app(|a| a.files_note.clear());
        start_scan(&ui);
    });

    let w = ui.as_weak();
    ui.on_junk_cancel(move || {
        let ui = w.unwrap();
        with_app(|a| {
            if let Some(c) = &a.junk.cancel {
                c.store(true, Ordering::Relaxed);
            }
            ui.set_junk_progress_text("Stopping…".into());
        });
    });

    let w = ui.as_weak();
    ui.on_junk_toggled(move |id| {
        let ui = w.unwrap();
        with_app(|a| {
            if a.junk.running || id < 0 {
                return;
            }
            let id = id as u32;
            if !a.junk.selected.remove(&id) {
                a.junk.selected.insert(id);
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_junk_group_toggled(move |gi| {
        let ui = w.unwrap();
        with_app(|a| {
            let Some(g) = GROUPS.get(gi as usize).copied() else {
                return;
            };
            if a.junk.running {
                return;
            }
            let ids: Vec<u32> = a
                .junk
                .items
                .iter()
                .flatten()
                .filter(|i| i.group == g)
                .map(|i| i.rule)
                .collect();
            let all = ids.iter().all(|i| a.junk.selected.contains(i));
            for id in ids {
                if all {
                    a.junk.selected.remove(&id);
                } else {
                    a.junk.selected.insert(id);
                }
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_junk_group_folded(move |gi| {
        let ui = w.unwrap();
        with_app(|a| {
            let gi = gi as usize;
            if !a.junk.collapsed.remove(&gi) {
                a.junk.collapsed.insert(gi);
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_junk_check_all(move |on| {
        let ui = w.unwrap();
        with_app(|a| {
            if a.junk.running {
                return;
            }
            a.junk.selected.clear();
            if on {
                let ids: Vec<u32> = a.junk.items.iter().flatten().map(|i| i.rule).collect();
                a.junk.selected.extend(ids);
            }
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_junk_recommended(move || {
        let ui = w.unwrap();
        with_app(|a| {
            if a.junk.running {
                return;
            }
            let ids: Vec<u32> = a
                .junk
                .items
                .iter()
                .flatten()
                .filter(|i| i.recommended)
                .map(|i| i.rule)
                .collect();
            a.junk.selected = ids.into_iter().collect();
            push(&ui, a);
        });
    });

    let w = ui.as_weak();
    ui.on_junk_clean(move || ask(&w.unwrap()));

    let w = ui.as_weak();
    ui.on_junk_preview(move |id| preview(&w.unwrap(), id));

    ui.on_junk_open(move |id| {
        let place = with_app(|a| {
            a.junk
                .items
                .iter()
                .flatten()
                .find(|i| i.rule as i32 == id)
                .map(|i| i.place.clone())
        });
        if let Some(p) = place.filter(|p| !p.is_empty()) {
            let _ = crate::shell::explorer().arg(p).spawn();
        }
    });
}
