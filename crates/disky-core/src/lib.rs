//! Disky's engine: scanning, the in-memory file tree and the treemap layout.
//! It has no UI code, so any front end can sit on top of it.

pub mod tree;
pub mod treemap;
pub mod units;
pub mod walk;

#[cfg(windows)]
pub mod mft;
#[cfg(windows)]
pub mod volumes;

pub use tree::{NONE, ROOT, Tree};
