//! Disky's engine: scanning, the in-memory file tree and the treemap layout.
//! It has no UI code, so any front end can sit on top of it. Windows only.

#[cfg(windows)]
pub mod cache;
#[cfg(windows)]
pub mod compress;
pub mod history;
pub mod insights;
mod mapped;
pub mod search;
pub mod settings;
pub mod tree;
pub mod treemap;
pub mod units;
pub mod walk;

#[cfg(windows)]
pub mod dupes;
#[cfg(windows)]
pub mod junk;
#[cfg(windows)]
pub mod mft;
#[cfg(windows)]
pub mod recycle;
#[cfg(windows)]
pub mod safedel;
#[cfg(windows)]
pub mod usn;
#[cfg(windows)]
pub mod volumes;

pub use tree::{NONE, ROOT, Tree};

/// The temp folder spelled out in full. `%TEMP%` can be a short name
/// (`C:\Users\RUNNER~1\…`, as on GitHub's runners), which `safedel`'s checks
/// rightly refuse: scans only ever produce full names.
#[cfg(all(test, windows))]
pub(crate) fn test_temp_dir() -> std::path::PathBuf {
    let real = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let real = real.to_string_lossy();
    real.strip_prefix(r"\\?\").unwrap_or(&real).into()
}
