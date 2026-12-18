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
