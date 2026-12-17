//! Breakdowns of a folder's files by size class, age or kind, the largest
//! files in each group, and which group each map tile is mostly made of.
//!
//! Everything comes from one forward pass over the nodes. That works because a
//! node's parent always has a lower index than the node itself, so a node's
//! "is it inside the view, and in which tile" answer is known from its parent's
//! by the time the node is reached.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::tree::Tree;

/// The most groups any `Group` has.
pub const MAX_GROUPS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Size classes, largest first.
    Size,
    /// Age since last change, newest first.
    Age,
    /// File kind by extension.
    Kind,
}

const GB: u64 = 1 << 30;
const MB: u64 = 1 << 20;

/// Lower bounds of the size classes, largest first.
pub const SIZE_FLOORS: [u64; 5] = [GB, 100 * MB, 10 * MB, MB, 0];
pub const SIZE_NAMES: [&str; 5] = [
    "Over 1 GB",
    "100 MB – 1 GB",
    "10 – 100 MB",
    "1 – 10 MB",
    "Under 1 MB",
];

/// Upper bounds, in days, of the age groups.
pub const AGE_DAYS: [i64; 6] = [7, 30, 182, 365, 1095, i64::MAX];
pub const AGE_NAMES: [&str; 6] = [
    "This week",
    "This month",
    "Last 6 months",
    "This year",
    "1 – 3 years",
    "Older",
];

pub const KIND_NAMES: [&str; 8] = [
    "Video",
    "Images",
    "Audio",
    "Documents",
    "Archives",
    "Apps & libraries",
    "Disk images & data",
    "Other",
];

impl Group {
    pub fn len(self) -> usize {
        match self {
            Group::Size => SIZE_NAMES.len(),
            Group::Age => AGE_NAMES.len(),
            Group::Kind => KIND_NAMES.len(),
        }
    }

    pub fn is_empty(self) -> bool {
        false
    }

    pub fn names(self) -> &'static [&'static str] {
        match self {
            Group::Size => &SIZE_NAMES,
            Group::Age => &AGE_NAMES,
            Group::Kind => &KIND_NAMES,
        }
    }
}

pub fn size_class(bytes: u64) -> usize {
    SIZE_FLOORS.iter().position(|&f| bytes >= f).unwrap_or(4)
}

/// Age group of a modification time. An unknown time (0) counts as "Older".
pub fn age_group(mtime: u32, now: i64) -> usize {
    if mtime == 0 {
        return AGE_DAYS.len() - 1;
    }
    let days = (now - mtime as i64) / 86_400;
    AGE_DAYS.iter().position(|&d| days <= d).unwrap_or(5)
}

/// Kind of a file, from its extension (an index into `KIND_NAMES`).
pub fn kind_of(name: &str) -> usize {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return 7;
    };
    if ext.is_empty() || ext.len() > 6 {
        return 7;
    }
    let mut buf = [0u8; 6];
    let lower = &mut buf[..ext.len()];
    lower.copy_from_slice(ext.as_bytes());
    lower.make_ascii_lowercase();
    match &*lower {
        b"mp4" | b"mkv" | b"mov" | b"avi" | b"wmv" | b"webm" | b"m4v" | b"flv" | b"mts"
        | b"m2ts" => 0,
        b"jpg" | b"jpeg" | b"png" | b"gif" | b"webp" | b"heic" | b"bmp" | b"tif" | b"tiff"
        | b"raw" | b"cr2" | b"cr3" | b"nef" | b"arw" | b"dng" | b"psd" | b"svg" | b"avif" => 1,
        b"mp3" | b"wav" | b"flac" | b"aac" | b"ogg" | b"m4a" | b"wma" | b"opus" => 2,
        b"pdf" | b"doc" | b"docx" | b"xls" | b"xlsx" | b"ppt" | b"pptx" | b"txt" | b"md"
        | b"rtf" | b"odt" | b"csv" | b"epub" => 3,
        b"zip" | b"rar" | b"7z" | b"tar" | b"gz" | b"xz" | b"bz2" | b"iso" | b"cab" | b"zst"
        | b"tgz" => 4,
        b"exe" | b"dll" | b"sys" | b"msi" | b"msix" | b"appx" | b"so" | b"lib" | b"pdb"
        | b"node" | b"jar" | b"pyd" => 5,
        b"vhd" | b"vhdx" | b"vmdk" | b"vdi" | b"qcow2" | b"img" | b"pak" | b"bin" | b"dat"
        | b"db" | b"sqlite" | b"ldf" | b"mdf" | b"edb" | b"pst" | b"ost" | b"etl" | b"log"
        | b"dmp" => 6,
        _ => 7,
    }
}

/// The group a single file belongs to.
pub fn group_of(t: &Tree, node: u32, group: Group, now: i64) -> usize {
    let n = t.node(node);
    match group {
        Group::Size => size_class(n.size),
        Group::Age => age_group(n.mtime, now),
        Group::Kind => kind_of(t.name(node)),
    }
}

#[derive(Debug, Default)]
pub struct Insights {
    /// Bytes on disk in each group, over every file inside the view.
    pub bytes: [u64; MAX_GROUPS],
    /// Number of files in each group.
    pub files: [u64; MAX_GROUPS],
    /// For each target folder, its bytes in each group.
    pub target_bytes: Vec<[u64; MAX_GROUPS]>,
    /// The largest files that pass the filter, largest first.
    pub top: Vec<u32>,
}

impl Insights {
    pub fn total_bytes(&self) -> u64 {
        self.bytes.iter().sum()
    }

    /// The group holding most of a target folder's bytes, if it has any files.
    pub fn dominant(&self, target: usize) -> Option<usize> {
        let b = self.target_bytes.get(target)?;
        let (i, &max) = b.iter().enumerate().max_by_key(|x| *x.1)?;
        (max > 0).then_some(i)
    }
}

/// Analyses every file under `view`.
///
/// - `filter`: only files in this group go into `top`.
/// - `targets`: folders (inside the view, not nested in each other) whose
///   bytes are also counted per group, for colouring map tiles.
/// - `max_top`: how many of the largest files to keep.
pub fn analyze(
    t: &Tree,
    view: u32,
    group: Group,
    filter: Option<usize>,
    targets: &[u32],
    max_top: usize,
    now: i64,
) -> Insights {
    // slot[i - view] says where node i is: OUTSIDE the view, inside but in
    // no target, or in target k. Targets are marked before the pass. Nodes
    // before `view` can't be inside it, since parents come before children.
    const OUTSIDE: u32 = u32::MAX;
    const NO_TARGET: u32 = u32::MAX - 1;
    const MARK: u32 = 1 << 31;

    let mut out = Insights {
        target_bytes: vec![[0; MAX_GROUPS]; targets.len()],
        ..Default::default()
    };
    let nodes = t.all();
    let len = nodes.len() as u32;
    if view >= len {
        return out;
    }
    // After live moves, children can come before parents: index from 0.
    let base = if t.is_ordered() { view } else { 0 };
    let mut slot = vec![OUTSIDE; (len - base) as usize];
    for (k, &n) in targets.iter().enumerate() {
        if n >= base && n < len {
            slot[(n - base) as usize] = k as u32 | MARK;
        }
    }
    let resolve = |s: u32, inherited: u32| {
        if s & MARK != 0 && s != OUTSIDE && s != NO_TARGET {
            s & !MARK
        } else {
            inherited
        }
    };
    let v = (view - base) as usize;
    slot[v] = resolve(slot[v], NO_TARGET);

    let mut heap: BinaryHeap<Reverse<(u64, u32)>> =
        BinaryHeap::with_capacity(max_top.min(1 << 16) + 1);
    let mut visit = |i: u32, s: u32, out: &mut Insights| {
        let n = &nodes[i as usize];
        let g = match group {
            Group::Size => size_class(n.size),
            Group::Age => age_group(n.mtime, now),
            Group::Kind => kind_of(t.name(i)),
        };
        out.bytes[g] += n.size;
        out.files[g] += 1;
        if s != NO_TARGET {
            out.target_bytes[s as usize][g] += n.size;
        }
        if max_top > 0 && filter.is_none_or(|f| f == g) {
            if heap.len() < max_top {
                heap.push(Reverse((n.size, i)));
            } else if heap.peek().is_some_and(|m| (n.size, i) > m.0) {
                heap.pop();
                heap.push(Reverse((n.size, i)));
            }
        }
    };

    if !nodes[view as usize].is_dir() {
        visit(view, slot[v], &mut out);
    }
    t.below(view, |i, n| {
        let p = n.parent;
        if p < base || p == crate::NONE {
            return;
        }
        let ps = slot[(p - base) as usize];
        if ps == OUTSIDE {
            return;
        }
        if n.is_dir() {
            let own = &mut slot[(i - base) as usize];
            *own = resolve(*own, ps);
        } else {
            visit(i, ps, &mut out);
        }
    });

    let mut top: Vec<(u64, u32)> = heap.into_iter().map(|Reverse(x)| x).collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    out.top = top.into_iter().map(|x| x.1).collect();
    out
}

/// Result of `find_files`.
#[derive(Debug, Default)]
pub struct Found {
    /// The largest matching files, largest first.
    pub top: Vec<u32>,
    /// Every matching file, not only the ones in `top`.
    pub files: u64,
    pub bytes: u64,
}

/// Finds the largest files under `view` that `keep` accepts, leaving out
/// everything inside the `skip` folders. One forward pass, like `analyze`.
pub fn find_files(
    t: &Tree,
    view: u32,
    skip: &[u32],
    max_top: usize,
    keep: impl Fn(u32, &crate::tree::Node) -> bool,
) -> Found {
    const OUTSIDE: u8 = 0;
    const INSIDE: u8 = 1;
    const SKIPPED: u8 = 2;
    let mut out = Found::default();
    let nodes = t.all();
    let len = nodes.len() as u32;
    if view >= len {
        return out;
    }
    let base = if t.is_ordered() { view } else { 0 };
    let mut state = vec![OUTSIDE; (len - base) as usize];
    for &n in skip {
        if n >= base && n < len {
            state[(n - base) as usize] = SKIPPED;
        }
    }
    let v = (view - base) as usize;
    if state[v] == OUTSIDE {
        state[v] = INSIDE;
    }
    let mut heap: BinaryHeap<Reverse<(u64, u32)>> =
        BinaryHeap::with_capacity(max_top.min(1 << 16) + 1);
    t.below(view, |i, n| {
        let p = n.parent;
        if p < base || p == crate::NONE {
            return;
        }
        let ps = state[(p - base) as usize];
        let own = &mut state[(i - base) as usize];
        if ps != INSIDE {
            *own = if ps == SKIPPED { SKIPPED } else { OUTSIDE };
            return;
        }
        if *own == SKIPPED {
            return;
        }
        *own = INSIDE;
        if n.is_dir() || !keep(i, n) {
            return;
        }
        out.files += 1;
        out.bytes += n.size;
        if heap.len() < max_top {
            heap.push(Reverse((n.size, i)));
        } else if heap.peek().is_some_and(|m| (n.size, i) > m.0) {
            heap.pop();
            heap.push(Reverse((n.size, i)));
        }
    });
    let mut top: Vec<(u64, u32)> = heap.into_iter().map(|Reverse(x)| x).collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    out.top = top.into_iter().map(|x| x.1).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ROOT;

    const NOW: i64 = 2_000_000_000;
    const DAY: u32 = 86_400;

    #[test]
    fn finds_old_large_files_outside_skipped_folders() {
        let mut t = Tree::new("C:");
        let now = NOW as u32;
        let win = t.add(ROOT, "Windows", true, 0, 0, 0);
        t.add(win, "old.dll", false, 500 * MB, 0, now - 900 * DAY);
        let users = t.add(ROOT, "Users", true, 0, 0, 0);
        let old = t.add(users, "old.zip", false, 200 * MB, 0, now - 900 * DAY);
        t.add(users, "new.zip", false, 900 * MB, 0, now - DAY);
        t.add(users, "tiny.txt", false, 10, 0, now - 900 * DAY);
        t.finish();
        let cutoff = now - 365 * DAY;
        let f = find_files(&t, ROOT, &[win], 10, |_, n| {
            n.mtime > 0 && n.mtime < cutoff && n.size >= MB
        });
        assert_eq!(f.top, vec![old]);
        assert_eq!(f.files, 1);
        assert_eq!(f.bytes, 200 * MB);
        let all = find_files(&t, ROOT, &[], 2, |_, _| true);
        assert_eq!(all.files, 4);
        assert_eq!(all.top.len(), 2);
    }

    #[test]
    fn classifies() {
        assert_eq!(kind_of("movie.MKV"), 0);
        assert_eq!(kind_of("setup.exe"), 5);
        assert_eq!(kind_of("README"), 7);
        assert_eq!(kind_of("archive.tar.gz"), 4);
        assert_eq!(size_class(2 * GB), 0);
        assert_eq!(size_class(5 * MB), 3);
        assert_eq!(size_class(10), 4);
        assert_eq!(age_group(NOW as u32 - DAY, NOW), 0);
        assert_eq!(age_group(NOW as u32 - 400 * DAY, NOW), 4);
        assert_eq!(age_group(0, NOW), 5);
    }

    #[test]
    fn counts_groups_targets_and_largest_files() {
        let mut t = Tree::new("C:");
        let now = NOW as u32;
        let media = t.add(ROOT, "Media", true, 0, 0, 0);
        let films = t.add(media, "Films", true, 0, 0, 0);
        let film = t.add(films, "a.mp4", false, 3 * GB, 0, now - 900 * DAY);
        let photo = t.add(films, "poster.jpg", false, 2 * MB, 0, now - DAY);
        let apps = t.add(ROOT, "Apps", true, 0, 0, 0);
        let app = t.add(apps, "tool.exe", false, 50 * MB, 0, now - 10 * DAY);
        let outside = t.add(ROOT, "huge.iso", false, 9 * GB, 0, now);
        t.finish();

        // Kind, inside Media, with Films as a tile.
        let k = analyze(&t, media, Group::Kind, None, &[films], 10, NOW);
        assert_eq!(k.bytes[0], 3 * GB);
        assert_eq!(k.files[1], 1);
        assert_eq!(k.total_bytes(), 3 * GB + 2 * MB);
        assert_eq!(k.dominant(0), Some(0));
        assert_eq!(k.top, vec![film, photo]);

        // Age over the whole drive, filtered to "1 – 3 years".
        let a = analyze(&t, ROOT, Group::Age, Some(4), &[apps], 10, NOW);
        assert_eq!(a.top, vec![film]);
        assert_eq!(a.dominant(0), Some(1));
        assert_eq!(a.files.iter().sum::<u64>(), 4);

        // Size: the largest file first, the limit respected.
        let s = analyze(&t, ROOT, Group::Size, None, &[], 2, NOW);
        assert_eq!(s.top, vec![outside, film]);
        assert_eq!(s.files[0], 2);
        assert!(!s.top.contains(&app));
    }
}
