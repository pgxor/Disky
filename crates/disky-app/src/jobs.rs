//! Longer Disk Map actions from the right-click menu: compressing folders
//! with Windows' file compression (`disky_core::compress`), and exporting a
//! folder as a CSV list or an HTML report. Both run off the UI thread; the
//! banner above the map shows how far they've got.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use disky_core::compress::{self, Algorithm};
use disky_core::{NONE, ROOT, Tree, units};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::{App, AppWindow, with_app, with_volume_root};

#[derive(Default)]
pub struct Job {
    /// Set to stop the running compression.
    cancel: Option<Arc<AtomicBool>>,
    timer: Option<Timer>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.cancel.is_some()
    }
}

/// Every file below the `items` (and the files among them), with paths.
fn files_below(t: &Tree, items: &[u32]) -> Vec<(u32, PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack: Vec<u32> = items.to_vec();
    while let Some(n) = stack.pop() {
        let node = t.node(n);
        if node.is_dir() {
            stack.extend(t.children(n));
        } else {
            out.push((n, PathBuf::from(with_volume_root(t.path(n))), node.logical));
        }
    }
    out
}

/// Compresses (`algo` Some) or uncompresses the `items` in the background.
pub fn compress(ui: &AppWindow, a: &mut App, items: &[u32], algo: Option<Algorithm>) {
    if a.job.running() || a.scanning {
        return;
    }
    let Some(t) = &a.tree else { return };
    let items: Vec<u32> = items
        .iter()
        .copied()
        .filter(|&n| crate::map_page::blocked(a, t, n).is_none())
        .collect();
    if items.is_empty() {
        a.nav.note = "Disky doesn't compress Windows, program or protected folders.".into();
        crate::refresh_rows(ui, a);
        return;
    }
    let name = if items.len() == 1 {
        t.name(items[0]).to_string()
    } else {
        format!("{} items", units::count(items.len() as u64))
    };
    let files = files_below(t, &items);
    let total = files.len() as u64;
    let verb = if algo.is_some() {
        "Compressing"
    } else {
        "Uncompressing"
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(AtomicU64::new(0));
    let changed: Arc<Mutex<Vec<(u32, u64)>>> = Arc::default();
    a.job.cancel = Some(cancel.clone());
    let generation = a.scan_gen;

    // The banner shows progress.
    let timer = Timer::default();
    {
        let weak = ui.as_weak();
        let progress = progress.clone();
        let name = name.clone();
        timer.start(TimerMode::Repeated, Duration::from_millis(300), move || {
            let Some(ui) = weak.upgrade() else { return };
            with_app(|a| {
                a.banner = format!(
                    "{verb} {name}: {} of {} files… (right-click to stop)",
                    units::count(progress.load(Ordering::Relaxed)),
                    units::count(total)
                );
                crate::refresh_header(&ui, a);
            });
        });
    }
    a.job.timer = Some(timer);

    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let c = changed.clone();
        let done = move |id: u32, size: u64| c.lock().unwrap().push((id, size));
        let o = compress::run(&files, algo, &cancel, &progress, &done);
        let stopped = cancel.load(Ordering::Relaxed);
        let changed = std::mem::take(&mut *changed.lock().unwrap());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with_app(|a| {
                a.job = Job::default();
                if a.scan_gen == generation
                    && let Some(t) = a.tree.as_mut()
                {
                    for (id, size) in changed {
                        t.set_disk_size(id, size);
                    }
                }
                let saved = o.before.saturating_sub(o.after);
                let grew = o.after.saturating_sub(o.before);
                a.banner = match (algo, o.files) {
                    (_, 0) => format!(
                        "{verb} {name}{}: no file changed (files that are small, already compressed, in use, or don't get smaller are left as they are).",
                        if stopped { " stopped" } else { "" }
                    ),
                    (Some(_), n) => format!(
                        "{}{name}: {} files now take {} instead of {}, saving {}.{}",
                        if stopped { "Stopped. " } else { "Compressed " },
                        units::count(n),
                        units::size(o.after),
                        units::size(o.before),
                        units::size(saved),
                        if o.skipped > 0 {
                            format!(" {} files were left as they were.", units::count(o.skipped))
                        } else {
                            String::new()
                        }
                    ),
                    (None, n) => format!(
                        "{}{name}: {} files take {} more space again.",
                        if stopped { "Stopped. " } else { "Uncompressed " },
                        units::count(n),
                        units::size(grew)
                    ),
                };
                crate::files::refresh_free_space(&ui, a);
                crate::refresh_view(&ui, a);
            });
        });
    });
}

/// Stops a running compression; what's done stays done.
pub fn stop(a: &mut App) {
    if let Some(c) = &a.job.cancel {
        c.store(true, Ordering::Relaxed);
    }
}

// ── Export ──────────────────────────────────────────────────────────────

/// Rows in a CSV export at most.
const MAX_ROWS: usize = 1_000_000;
/// Files smaller than this are left out of a CSV export (folders never are).
const CSV_MIN_FILE: u64 = 1024 * 1024;

/// `Documents\Disky`, where exports go.
fn export_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};
    let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `p` receives a string the shell allocated; freed below.
    let docs = unsafe {
        if SHGetKnownFolderPath(&FOLDERID_Documents, 0, std::ptr::null_mut(), &mut p) >= 0
            && !p.is_null()
        {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            CoTaskMemFree(p.cast());
            Some(PathBuf::from(s))
        } else {
            None
        }
    };
    docs.or_else(|| std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Documents")))
        .map(|d| d.join("Disky"))
}

fn file_name(t: &Tree, n: u32, letter: char, ext: &str) -> String {
    let base = if n == ROOT {
        format!("Drive {letter}")
    } else {
        t.name(n).to_string()
    };
    let clean: String = base
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    let (date, time) = crate::crash::utc_parts();
    format!("{clean} {date} {time}.{ext}")
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn iso(mtime: u32) -> String {
    if mtime == 0 {
        return String::new();
    }
    crate::crash::utc_string(mtime as i64)
}

/// Every folder below `n`, and files of 1 MB and up, largest first per folder.
fn csv(t: &Tree, n: u32) -> String {
    let mut out = String::from(
        "\u{feff}Path,Type,Size on disk (bytes),Size (bytes),Files,Last modified (UTC)\r\n",
    );
    let mut rows = 0;
    let mut stack = vec![n];
    while let Some(i) = stack.pop() {
        if rows >= MAX_ROWS {
            break;
        }
        let node = t.node(i);
        if !node.is_dir() && node.size < CSV_MIN_FILE && i != n {
            continue;
        }
        rows += 1;
        out += &format!(
            "{},{},{},{},{},{}\r\n",
            csv_field(&with_volume_root(t.path(i))),
            if node.is_dir() { "Folder" } else { "File" },
            node.size,
            node.logical,
            node.files,
            iso(node.mtime)
        );
        if node.is_dir() {
            let mut kids = t.sorted_children(i);
            kids.reverse();
            stack.extend(kids);
        }
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A self-contained page: the folders three levels deep with bars, then
/// the 100 largest files.
fn html(t: &Tree, n: u32, title: &str) -> String {
    let whole = t.node(n).size.max(1) as f64;
    let mut body = String::new();
    fn folder(t: &Tree, i: u32, depth: u32, whole: f64, body: &mut String) {
        let node = t.node(i);
        let share = node.size as f64 / whole;
        let label = format!(
            "<span class=n>{}</span><span class=b><i style=\"width:{:.1}%\"></i></span><span class=s>{}</span><span class=p>{}</span>",
            html_escape(t.name(i)),
            share * 100.0,
            units::size(node.size),
            units::pct(share)
        );
        let kids: Vec<u32> = t
            .sorted_children(i)
            .into_iter()
            .filter(|&c| t.node(c).size as f64 / whole >= 0.001)
            .take(50)
            .collect();
        if node.is_dir() && depth < 3 && !kids.is_empty() {
            *body += &format!(
                "<details{}><summary>{label}</summary>",
                if depth == 0 { " open" } else { "" }
            );
            for c in kids {
                folder(t, c, depth + 1, whole, body);
            }
            *body += "</details>";
        } else {
            *body += &format!("<div class=row>{label}</div>");
        }
    }
    for c in t.sorted_children(n).into_iter().take(200) {
        folder(t, c, 0, whole, &mut body);
    }
    // The 100 largest files.
    let mut largest: Vec<u32> = Vec::new();
    let mut stack = vec![n];
    while let Some(i) = stack.pop() {
        for c in t.children(i) {
            if t.node(c).is_dir() {
                stack.push(c);
            } else {
                largest.push(c);
                if largest.len() > 400 {
                    largest.sort_unstable_by_key(|&x| std::cmp::Reverse(t.node(x).size));
                    largest.truncate(100);
                }
            }
        }
    }
    largest.sort_unstable_by_key(|&x| std::cmp::Reverse(t.node(x).size));
    largest.truncate(100);
    let mut files = String::new();
    for f in largest {
        files += &format!(
            "<tr><td>{}</td><td class=r>{}</td><td>{}</td></tr>",
            html_escape(&with_volume_root(t.path(f))),
            units::size(t.node(f).size),
            iso(t.node(f).mtime)
        );
    }
    let root = t.node(n);
    format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>{title}</title>
<meta name="viewport" content="width=device-width,initial-scale=1">
<style>
body{{font:14px/1.45 "Segoe UI",system-ui,sans-serif;margin:24px auto;max-width:1000px;padding:0 16px;color:#1f2330;background:#fff}}
h1{{font-size:22px;margin:0 0 4px}} .sub{{color:#5b6172;margin-bottom:18px}} h2{{font-size:16px;margin:26px 0 8px}}
details,.row{{margin-left:14px}} body>details,body>.row{{margin-left:0}}
summary,.row{{display:grid;grid-template-columns:minmax(0,1fr) 180px 90px 60px;gap:10px;align-items:center;padding:3px 4px;border-bottom:1px solid #eceef3;cursor:default}}
summary{{cursor:pointer}} .row{{padding-left:18px}}
.n{{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}} .s,.p{{text-align:right;font-variant-numeric:tabular-nums}} .p{{color:#5b6172}}
.b{{height:6px;background:#eceef3;border-radius:3px}} .b i{{display:block;height:6px;background:#7c5cff;border-radius:3px}}
table{{border-collapse:collapse;width:100%}} td{{padding:3px 6px;border-bottom:1px solid #eceef3;word-break:break-all}} .r{{text-align:right;white-space:nowrap}}
@media (prefers-color-scheme:dark){{body{{background:#14161c;color:#e6e8ee}} .sub,.p{{color:#9aa0b0}} summary,.row,td{{border-color:#2a2e38}} .b{{background:#2a2e38}}}}
</style></head><body>
<h1>{title}</h1>
<div class="sub">{size} on disk · {files} files · exported by Disky {version} on {date} UTC</div>
{body}
<h2>Largest files</h2>
<table>{rows}</table>
</body></html>
"#,
        title = html_escape(title),
        size = units::size(root.size),
        files = units::count(root.files as u64),
        version = env!("CARGO_PKG_VERSION"),
        date = crate::crash::utc_string(crate::now_unix()),
        rows = files,
    )
}

/// Exports folder `n` as CSV (`html` false) or an HTML report, into
/// Documents\Disky, and shows the file in Explorer.
pub fn export(ui: &AppWindow, a: &mut App, n: u32, html_report: bool) {
    let Some(t) = &a.tree else { return };
    if n == NONE || !t.is_alive(n) {
        return;
    }
    let letter = a.tree_letter;
    let Some(dir) = export_dir() else {
        a.nav.note = "Couldn't find your Documents folder.".into();
        crate::refresh_rows(ui, a);
        return;
    };
    let path = dir.join(file_name(
        t,
        n,
        letter,
        if html_report { "html" } else { "csv" },
    ));
    let title = format!("Disk use of {}", with_volume_root(t.path(n)));
    let text = if html_report {
        html(t, n, &title)
    } else {
        csv(t, n)
    };
    a.nav.note = match write(&path, text.as_bytes()) {
        Ok(()) => {
            crate::files::reveal(&path.to_string_lossy());
            format!("Exported to {}.", path.display())
        }
        Err(e) => format!("Couldn't export: {e}"),
    };
    crate::refresh_rows(ui, a);
}

fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    disky_core::safedel::write_file(path, data)
}
