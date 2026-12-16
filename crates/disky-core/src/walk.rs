//! Fallback scanner for drives that aren't NTFS (exFAT and FAT32 USB drives,
//! ReFS). It walks folders on every CPU core at once with rayon.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use rayon::prelude::*;

use crate::tree::{ROOT, Tree};

struct TempFile {
    name: String,
    len: u64,
    mtime: u32,
}

struct TempDir {
    name: String,
    files: Vec<TempFile>,
    dirs: Vec<TempDir>,
}

/// Walks `root` (for example `E:\`). `cluster` is the volume's allocation
/// unit and `expected_bytes` the volume's used space, for progress.
pub fn scan(
    root: &Path,
    root_name: &str,
    cluster: u64,
    expected_bytes: u64,
    progress: &(dyn Fn(f32) + Sync),
) -> Tree {
    let seen = AtomicU64::new(0);
    let ctx = Ctx {
        seen: &seen,
        expected: expected_bytes.max(1),
        progress,
    };
    let top = walk(root.to_path_buf(), String::new(), &ctx);
    let mut tree = Tree::new(root_name);
    let cluster = cluster.max(1);
    add_children(&mut tree, ROOT, top, cluster);
    tree.finish();
    progress(1.0);
    tree
}

struct Ctx<'a> {
    seen: &'a AtomicU64,
    expected: u64,
    progress: &'a (dyn Fn(f32) + Sync),
}

fn walk(path: PathBuf, name: String, ctx: &Ctx) -> TempDir {
    let mut files = Vec::new();
    let mut subdirs = Vec::new();
    let mut bytes = 0u64;
    if let Ok(rd) = fs::read_dir(&path) {
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue; // junctions and links point at data counted elsewhere
            }
            let n = e.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                subdirs.push((e.path(), n));
            } else if let Ok(md) = e.metadata() {
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs().min(u32::MAX as u64) as u32);
                bytes += md.len();
                files.push(TempFile {
                    name: n,
                    len: md.len(),
                    mtime,
                });
            }
        }
    }
    let before = ctx.seen.fetch_add(bytes, Ordering::Relaxed);
    let after = before + bytes;
    // Report roughly every 1%.
    if after * 100 / ctx.expected != before * 100 / ctx.expected {
        (ctx.progress)((after as f64 / ctx.expected as f64).min(0.99) as f32);
    }
    let dirs = subdirs
        .into_par_iter()
        .map(|(p, n)| walk(p, n, ctx))
        .collect();
    TempDir { name, files, dirs }
}

fn add_children(tree: &mut Tree, parent: u32, d: TempDir, cluster: u64) {
    for f in d.files {
        let on_disk = f.len.div_ceil(cluster) * cluster;
        tree.add(parent, &f.name, false, on_disk, f.len, f.mtime);
    }
    for sub in d.dirs {
        let node = tree.add(parent, &sub.name, true, 0, 0, 0);
        add_children(tree, node, sub, cluster);
    }
}
