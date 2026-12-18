//! What happens when Disky hits a bug it can't recover from.
//!
//! Release builds abort on a panic (`panic = "abort"`), so without this the
//! window would simply vanish. The hook writes what went wrong, where, and a
//! backtrace to `%LOCALAPPDATA%\Disky\crash.log` (newest first, kept short),
//! then tells the user where to find it before Disky closes.

use std::time::{SystemTime, UNIX_EPOCH};

/// The log is cut to roughly this size, keeping the newest reports.
const KEEP: usize = 64 * 1024;

pub fn install() {
    std::panic::set_hook(Box::new(|info| {
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown error".into());
        let place = info
            .location()
            .map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
        let thread = std::thread::current();
        let report = format!(
            "== Disky {} crashed, {} UTC ==\nThread: {}\nError: {what}\nAt: {place}\n\nBacktrace:\n{}\n\n",
            env!("CARGO_PKG_VERSION"),
            utc_now(),
            thread.name().unwrap_or("worker"),
            std::backtrace::Backtrace::force_capture(),
        );
        let saved = save(&report);
        let issues = format!("{}/issues", env!("CARGO_PKG_REPOSITORY"));
        let text = match saved {
            Some(path) => format!(
                "Disky ran into a problem it can't recover from and has to close.\n\n{what}\n\nThe details were saved to:\n{}\n\nIf it happens again, please report it at {issues} and attach that file.",
                path.display()
            ),
            None => format!(
                "Disky ran into a problem it can't recover from and has to close.\n\n{what}\nAt: {place}\n\nPlease report it at {issues}."
            ),
        };
        crate::admin::show_error("Disky has to close", &text);
    }));
}

/// Puts `report` at the top of the log; returns the log's path.
fn save(report: &str) -> Option<std::path::PathBuf> {
    let path = disky_core::settings::data_dir()?.join("crash.log");
    let old = std::fs::read(&path).unwrap_or_default();
    let mut text = report.as_bytes().to_vec();
    text.extend_from_slice(&old[..old.len().min(KEEP.saturating_sub(text.len()))]);
    disky_core::safedel::write_file(&path, &text).ok()?;
    Some(path)
}

fn utc_now() -> String {
    utc_string(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
    )
}

/// ("2026-12-18", "1032") for now, for file names.
pub fn utc_parts() -> (String, String) {
    let s = utc_now();
    (s[..10].to_string(), s[11..16].replace(':', ""))
}

/// Unix seconds as "2026-12-18 10:32:05" (UTC).
pub fn utc_string(secs: i64) -> String {
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}
