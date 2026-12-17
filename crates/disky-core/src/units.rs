//! Human-friendly formatting of sizes, counts and ages.

use std::sync::atomic::{AtomicU8, Ordering};

static SIZE_STYLE: AtomicU8 = AtomicU8::new(0);

/// How `size` writes sizes: 0 like Windows Explorer (1024-based, "KB"),
/// 1 IEC (1024-based, "KiB"), 2 SI (1000-based, "kB", as drive makers do).
pub fn set_size_style(style: u8) {
    SIZE_STYLE.store(style.min(2), Ordering::Relaxed);
}

/// "412 GB", "52.1 GB", "6.20 MB", in the style chosen by `set_size_style`.
pub fn size(bytes: u64) -> String {
    const WINDOWS: [&str; 6] = ["bytes", "KB", "MB", "GB", "TB", "PB"];
    const IEC: [&str; 6] = ["bytes", "KiB", "MiB", "GiB", "TiB", "PiB"];
    const SI: [&str; 6] = ["bytes", "kB", "MB", "GB", "TB", "PB"];
    let (base, units) = match SIZE_STYLE.load(Ordering::Relaxed) {
        1 => (1024.0, IEC),
        2 => (1000.0, SI),
        _ => (1024.0, WINDOWS),
    };
    if (bytes as f64) < base {
        return format!("{bytes} bytes");
    }
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= base && i < units.len() - 1 {
        v /= base;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", units[i])
    } else if v >= 10.0 {
        format!("{v:.1} {}", units[i])
    } else {
        format!("{v:.2} {}", units[i])
    }
}

/// 2418306 -> "2,418,306"
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// 1604912 -> "1.6 M", 298441 -> "298 K"
pub fn short_count(n: u64) -> String {
    match n {
        0..=9_999 => count(n),
        10_000..=999_999 => {
            let k = n as f64 / 1000.0;
            if k >= 100.0 {
                format!("{k:.0} K")
            } else {
                format!("{k:.1} K")
            }
        }
        _ => format!("{:.1} M", n as f64 / 1_000_000.0),
    }
}

/// 0.652 -> "65.2%"
pub fn pct(f: f64) -> String {
    let p = f * 100.0;
    if p <= 0.0 {
        "0%".into()
    } else if p < 0.1 {
        "<0.1%".into()
    } else {
        format!("{p:.1}%")
    }
}

/// Seconds ago -> "2 days ago"
pub fn ago(secs: i64) -> String {
    let (n, unit) = match secs {
        i64::MIN..=59 => return "just now".into(),
        60..=3_599 => (secs / 60, "minute"),
        3_600..=86_399 => (secs / 3_600, "hour"),
        86_400..=2_591_999 => (secs / 86_400, "day"),
        2_592_000..=31_535_999 => (secs / 2_592_000, "month"),
        _ => (secs / 31_536_000, "year"),
    };
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(412 * 1024 * 1024 * 1024), "412 GB");
        assert_eq!(size(52 * 1024 * 1024 * 1024 + 100 * 1024 * 1024), "52.1 GB");
        assert_eq!(count(2_418_306), "2,418,306");
        assert_eq!(short_count(1_604_912), "1.6 M");
        assert_eq!(short_count(298_441), "298 K");
        assert_eq!(pct(0.652), "65.2%");
        assert_eq!(ago(2 * 86_400 + 5), "2 days ago");
    }
}
