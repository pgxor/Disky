//! Scan history: after every scan, the sizes of the drive's folders (three
//! levels deep, 10 MB and up) are saved, so later scans can show what grew.
//!
//! Stored as plain text, one file per drive:
//! ```text
//! DISKY-HISTORY 1
//! @ <unix time> <used> <total> <files> <folders>
//! <size>\t<folder path without the drive, e.g. Users\me>
//! ```
//! Windows paths can't contain tabs or line breaks, so no escaping is needed.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;

use crate::{ROOT, Tree};

const HEADER: &str = "DISKY-HISTORY 1";
/// Folders smaller than this aren't saved.
pub const MIN_FOLDER: u64 = 10 << 20;
const MAX_DEPTH: usize = 3;
/// The most scans kept per drive.
pub const KEEP: usize = 100;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub time: i64,
    pub used: u64,
    pub total: u64,
    pub files: u64,
    pub dirs: u64,
    /// Folder path (without the drive) and size on disk.
    pub folders: Vec<(String, u64)>,
}

/// Records the folders of a finished scan.
pub fn snapshot(t: &Tree, time: i64, used: u64, total: u64) -> Snapshot {
    snapshot_with(t, time, used, total, MAX_DEPTH, MIN_FOLDER)
}

/// Like `snapshot`, recording folders down to `max_depth` levels that are at
/// least `min_folder` bytes.
pub fn snapshot_with(
    t: &Tree,
    time: i64,
    used: u64,
    total: u64,
    max_depth: usize,
    min_folder: u64,
) -> Snapshot {
    let mut folders = Vec::new();
    let mut stack: Vec<(u32, String, usize)> = vec![(ROOT, String::new(), 0)];
    while let Some((node, path, depth)) = stack.pop() {
        if depth == max_depth {
            continue;
        }
        for c in t.children(node) {
            let n = t.node(c);
            if !n.is_dir() || n.size < min_folder {
                continue;
            }
            let p = if path.is_empty() {
                t.name(c).to_string()
            } else {
                format!("{path}\\{}", t.name(c))
            };
            folders.push((p.clone(), n.size));
            stack.push((c, p, depth + 1));
        }
    }
    folders.sort();
    Snapshot {
        time,
        used,
        total,
        files: t.total_files,
        dirs: t.total_dirs,
        folders,
    }
}

fn write_one(out: &mut impl Write, s: &Snapshot) -> io::Result<()> {
    writeln!(
        out,
        "@ {} {} {} {} {}",
        s.time, s.used, s.total, s.files, s.dirs
    )?;
    for (p, size) in &s.folders {
        writeln!(out, "{size}\t{p}")?;
    }
    Ok(())
}

/// Every saved scan of a drive, oldest first. A missing or damaged file gives
/// what could be read.
pub fn load(file: &Path) -> Vec<Snapshot> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Vec::new();
    }
    let mut out: Vec<Snapshot> = Vec::new();
    for line in lines {
        if let Some(rest) = line.strip_prefix("@ ") {
            let v: Vec<i64> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
            if v.len() == 5 {
                out.push(Snapshot {
                    time: v[0],
                    used: v[1] as u64,
                    total: v[2] as u64,
                    files: v[3] as u64,
                    dirs: v[4] as u64,
                    folders: Vec::new(),
                });
            }
        } else if let (Some(s), Some((size, path))) = (out.last_mut(), line.split_once('\t'))
            && let Ok(size) = size.parse()
        {
            s.folders.push((path.to_string(), size));
        }
    }
    out
}

/// Adds a scan to a drive's history, dropping the oldest beyond `KEEP`.
pub fn append(file: &Path, s: &Snapshot) -> io::Result<()> {
    append_keep(file, s, KEEP)
}

/// Adds a scan to a drive's history, keeping the latest `keep` scans.
pub fn append_keep(file: &Path, s: &Snapshot, keep: usize) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut all = load(file);
    all.push(s.clone());
    let skip = all.len().saturating_sub(keep.max(1));
    // Write a new file, then replace the old one, so a crash can't leave half a file.
    let tmp = file.with_extension("tmp");
    {
        let mut out = io::BufWriter::new(std::fs::File::create(&tmp)?);
        writeln!(out, "{HEADER}")?;
        for s in &all[skip..] {
            write_one(&mut out, s)?;
        }
        out.flush()?;
    }
    std::fs::rename(&tmp, file)
}

/// One folder's change between two scans. `None` means under 10 MB (or gone).
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub before: Option<u64>,
    pub after: Option<u64>,
}

impl Change {
    pub fn delta(&self) -> i64 {
        self.after.unwrap_or(0) as i64 - self.before.unwrap_or(0) as i64
    }
}

/// Folders that changed by at least `min_change` bytes, biggest change first.
/// A folder is left out when one of its subfolders explains nearly all (90%)
/// of its change, so the list points at the folder that actually grew.
pub fn compare(old: &Snapshot, new: &Snapshot, min_change: u64) -> Vec<Change> {
    let before: HashMap<&str, u64> = old.folders.iter().map(|(p, s)| (p.as_str(), *s)).collect();
    let after: HashMap<&str, u64> = new.folders.iter().map(|(p, s)| (p.as_str(), *s)).collect();
    let mut paths: Vec<&str> = before.keys().chain(after.keys()).copied().collect();
    paths.sort_unstable();
    paths.dedup();
    let changes: Vec<Change> = paths
        .into_iter()
        .map(|p| Change {
            path: p.to_string(),
            before: before.get(p).copied(),
            after: after.get(p).copied(),
        })
        .filter(|c| c.delta().unsigned_abs() >= min_change)
        .collect();

    let delta_of: HashMap<&str, i64> = changes
        .iter()
        .map(|c| (c.path.as_str(), c.delta()))
        .collect();
    let explained = |c: &Change| {
        let d = c.delta();
        let prefix = format!("{}\\", c.path);
        delta_of.iter().any(|(p, &cd)| {
            p.starts_with(&prefix)
                && !p[prefix.len()..].contains('\\')
                && cd.signum() == d.signum()
                && cd.unsigned_abs() * 10 >= d.unsigned_abs() * 9
        })
    };
    let mut out: Vec<Change> = changes.iter().filter(|c| !explained(c)).cloned().collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.delta().unsigned_abs()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn snap(time: i64, folders: &[(&str, u64)]) -> Snapshot {
        Snapshot {
            time,
            used: 100,
            total: 200,
            files: 3,
            dirs: 2,
            folders: folders.iter().map(|(p, s)| (p.to_string(), *s)).collect(),
        }
    }

    #[test]
    fn saves_loads_and_trims() {
        let file = std::env::temp_dir().join(format!("disky-history-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let a = snap(1, &[("Users", 50 * MB), (r"Users\me", 40 * MB)]);
        let b = snap(2, &[("Users", 60 * MB)]);
        append(&file, &a).unwrap();
        append(&file, &b).unwrap();
        assert_eq!(load(&file), vec![a, b.clone()]);
        for i in 0..KEEP as i64 {
            append(&file, &snap(10 + i, &[])).unwrap();
        }
        let all = load(&file);
        assert_eq!(all.len(), KEEP);
        assert_eq!(all[0].time, 10);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn points_at_the_folder_that_grew() {
        let old = snap(
            1,
            &[
                ("Users", 100 * MB),
                (r"Users\me", 80 * MB),
                ("Games", 500 * MB),
            ],
        );
        let new = snap(
            2,
            &[
                ("Users", 300 * MB),
                (r"Users\me", 280 * MB),
                (r"Users\me\Videos", 200 * MB),
                ("Tools", 30 * MB),
            ],
        );
        let c = compare(&old, &new, MB);
        let paths: Vec<&str> = c.iter().map(|c| c.path.as_str()).collect();
        // Users and Users\me are explained by Videos; Games went away.
        assert_eq!(paths, vec!["Games", r"Users\me\Videos", "Tools"]);
        assert_eq!(c[0].delta(), -(500 * MB as i64));
        assert_eq!(c[1].before, None);
    }
}
