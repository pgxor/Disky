//! Each NTFS drive's last scan, kept in `%LOCALAPPDATA%\Disky\cache\<letter>.tree`
//! so the next start shows it at once and catches up from the change journal
//! (`usn::Journal::resume`) instead of reading the whole file table again.
//!
//! The file holds a header, then the tree's nodes, names and MFT record table
//! exactly as they lie in memory, with room after the nodes and names for live
//! changes; `load` maps it copy-on-write like `Tree::spill_to_disk`, so a
//! loaded tree costs no more memory than a scanned one, and the file itself
//! never changes while it's open.
//!
//! Programs without administrator rights can write to `%LOCALAPPDATA%`, so a
//! loaded file is trusted for nothing: `Tree::from_mapped` checks every link,
//! and writes go through `safedel::write_with`.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;

use crate::mapped::MappedFile;
use crate::tree::{Node, Tree};

const MAGIC: &[u8; 8] = b"DISKYTR\x01";
/// Everything before the first part; keeps the parts page aligned.
const HEADER: usize = 4096;

/// Where a saved scan stands in the drive's change journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub journal_id: u64,
    /// Changes from here on are not in the saved tree yet.
    pub next_usn: i64,
    /// When the drive was scanned (Unix seconds).
    pub scanned: i64,
    /// How long that scan took, in milliseconds.
    pub scan_ms: u64,
}

/// `%LOCALAPPDATA%\Disky\cache`.
pub fn dir() -> Option<PathBuf> {
    crate::settings::data_dir().map(|d| d.join("cache"))
}

pub fn path(letter: char) -> Option<PathBuf> {
    dir().map(|d| d.join(format!("{}.tree", letter.to_ascii_uppercase())))
}

/// Deletes drive `letter`'s saved scan, if there is one.
pub fn remove(letter: char) {
    if let Some(p) = path(letter) {
        crate::safedel::delete_exact(&p);
    }
}

/// Deletes every saved scan.
pub fn remove_all() {
    for l in 'A'..='Z' {
        remove(l);
    }
}

fn bytes<T>(v: &[T]) -> &[u8] {
    // SAFETY: only called with Node (repr(C), padding explicit and
    // initialised) and u32 slices.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), size_of_val(v)) }
}

/// Saves `tree` as drive `letter`'s scan, replacing the last one (also
/// while that one is loaded: the open file just stops having a name).
pub fn save(tree: &Tree, letter: char, info: &Info) -> io::Result<()> {
    let path = path(letter).ok_or_else(|| io::Error::other("no LOCALAPPDATA"))?;
    let raw = tree.raw();
    let mut extra: Vec<u8> = Vec::with_capacity(raw.extra.len() * 16);
    for (&rec, &node) in raw.extra {
        extra.extend_from_slice(&rec.to_le_bytes());
        extra.extend_from_slice(&node.to_le_bytes());
        extra.extend_from_slice(&0u32.to_le_bytes());
    }
    // Room for live changes, as in `Tree::spill_to_disk`.
    let node_bytes = bytes(raw.nodes);
    let spare_nodes = (raw.nodes.len() / 16).max(1 << 16) * size_of::<Node>();
    let spare_names = (raw.names.len() / 16).max(1 << 20);
    let parts: [(&[u8], usize); 4] = [
        (node_bytes, spare_nodes),
        (raw.names.as_bytes(), spare_names),
        (bytes(raw.records), 0),
        (&extra, 0),
    ];
    let mut table = Vec::new();
    let mut pos = HEADER;
    for (data, spare) in parts {
        pos = pos.next_multiple_of(8);
        table.push((pos, data.len() + spare));
        pos += data.len() + spare;
    }

    let mut h = Vec::with_capacity(HEADER);
    h.extend_from_slice(MAGIC);
    for v in [
        letter as u64,
        info.journal_id,
        info.next_usn as u64,
        info.scanned as u64,
        info.scan_ms,
        tree.total_files,
        tree.total_dirs,
        raw.ordered as u64,
        raw.nodes.len() as u64,
        raw.names.len() as u64,
        raw.records.len() as u64,
        raw.extra.len() as u64,
    ] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    for &(off, len) in &table {
        h.extend_from_slice(&(off as u64).to_le_bytes());
        h.extend_from_slice(&(len as u64).to_le_bytes());
    }
    h.resize(HEADER, 0);

    crate::safedel::write_with(&path, |f| {
        let mut w = BufWriter::with_capacity(1 << 20, f);
        w.write_all(&h)?;
        let mut at = HEADER;
        let zeros = [0u8; 4096];
        for ((data, spare), &(off, _)) in parts.iter().zip(&table) {
            w.write_all(&zeros[..off - at])?;
            w.write_all(data)?;
            let mut left = *spare;
            while left > 0 {
                let n = left.min(zeros.len());
                w.write_all(&zeros[..n])?;
                left -= n;
            }
            at = off + data.len() + spare;
        }
        w.flush()
    })
}

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the saved scan is damaged")
}

/// Loads drive `letter`'s saved scan. Fails if there is none, or if it's
/// damaged or doesn't belong to that drive letter.
pub fn load(letter: char) -> io::Result<(Tree, Info)> {
    let path = path(letter).ok_or_else(|| io::Error::other("no LOCALAPPDATA"))?;
    // No write sharing: nobody can change the file while it's mapped.
    let mut file: File = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x4)
        .open(&path)?;
    let mut h = vec![0u8; HEADER];
    file.read_exact(&mut h)?;
    if &h[..8] != MAGIC {
        return Err(bad());
    }
    let mut at = 8;
    let mut next = || {
        let v = u64::from_le_bytes(h[at..at + 8].try_into().unwrap());
        at += 8;
        v
    };
    let (l, journal_id, next_usn, scanned, scan_ms) = (next(), next(), next(), next(), next());
    let (files, dirs, ordered) = (next(), next(), next());
    let lens = (next(), next(), next(), next());
    let mut parts = Vec::with_capacity(4);
    for _ in 0..4 {
        let (off, len) = (next(), next());
        parts.push((
            usize::try_from(off).map_err(|_| bad())?,
            usize::try_from(len).map_err(|_| bad())?,
        ));
    }
    if l != letter.to_ascii_uppercase() as u64 || parts.iter().any(|&(off, _)| off < HEADER) {
        return Err(bad());
    }
    let to = |v: u64| usize::try_from(v).map_err(|_| bad());
    let lens = (to(lens.0)?, to(lens.1)?, to(lens.2)?, to(lens.3)?);
    if lens.3.checked_mul(16).is_none_or(|n| n > parts[3].1) {
        return Err(bad());
    }
    let m = MappedFile::map(file, parts)?;
    let mut extra = HashMap::with_capacity(lens.3);
    for c in m.part(3)[..lens.3 * 16].as_chunks::<16>().0 {
        let rec = u64::from_le_bytes(c[..8].try_into().unwrap());
        let node = u32::from_le_bytes(c[8..12].try_into().unwrap());
        extra.insert(rec, node);
    }
    let tree = Tree::from_mapped(
        m,
        (lens.0, lens.1, lens.2),
        extra,
        (files, dirs),
        ordered != 0,
    )
    .ok_or_else(bad)?;
    Ok((
        tree,
        Info {
            journal_id,
            next_usn: next_usn as i64,
            scanned: scanned as i64,
            scan_ms,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NONE, ROOT};

    // Uses the real cache folder, under a letter no drive has.
    const L: char = '[';

    fn tree() -> Tree {
        let mut t = Tree::new("[:");
        let users = t.add(ROOT, "Users", true, 0, 0, 10);
        t.add(users, "ä.bin", false, 4096, 4000, 50);
        t.add(ROOT, "pagefile.sys", false, 100, 100, 5);
        t.finish();
        t.set_records(vec![NONE, ROOT, users, users + 1, users + 2]);
        t
    }

    #[test]
    fn saves_loads_and_refuses_damage() {
        let t = tree();
        let info = Info {
            journal_id: 7,
            next_usn: 1234,
            scanned: 99,
            scan_ms: 5,
        };
        save(&t, L, &info).unwrap();
        let (mut back, got) = load(L).unwrap();
        assert_eq!(got, info);
        assert_eq!(back.len(), t.len());
        assert_eq!(back.path(2), t.path(2));
        assert_eq!(back.node(ROOT).size, t.node(ROOT).size);
        assert_eq!(back.record_node(3), Some(2));
        // The loaded tree takes live changes, without touching the file.
        assert!(back.live_upsert(9, 2, "new.txt", false, 10, 10, 1).unwrap());
        assert_eq!(
            back.record_node(9).map(|n| back.path(n)).unwrap(),
            r"[:\Users\new.txt"
        );
        // Saving over it while it's loaded works.
        save(&back, L, &info).unwrap();
        drop(back);
        let (back, _) = load(L).unwrap();
        assert!(back.record_node(9).is_some());
        drop(back);

        // Damage: a parent loop, a link past the end, bad UTF-8. Each must
        // be refused, never panic or hang.
        let p = path(L).unwrap();
        let good = std::fs::read(&p).unwrap();
        let node_at = HEADER;
        let field = |n: usize, off: usize| node_at + n * size_of::<Node>() + off;
        let names_off = u64::from_le_bytes(good[8 + 14 * 8..8 + 15 * 8].try_into().unwrap());
        type Damage<'a> = Box<dyn Fn(&mut Vec<u8>) + 'a>;
        let cases: Vec<Damage> = vec![
            // Users' parent = its own child.
            Box::new(|f| f[field(1, 16)..field(1, 20)].copy_from_slice(&2u32.to_le_bytes())),
            // A first child far past the end.
            Box::new(|f| f[field(1, 20)..field(1, 24)].copy_from_slice(&9999u32.to_le_bytes())),
            // A sibling loop: a.bin's next is itself.
            Box::new(|f| f[field(2, 24)..field(2, 28)].copy_from_slice(&2u32.to_le_bytes())),
            Box::new(|f| f[names_off as usize] = 0xFF),
            Box::new(|f| f.truncate(5000)),
            Box::new(|f| f[0] = b'X'),
        ];
        for (k, damage) in cases.iter().enumerate() {
            let mut f = good.clone();
            damage(&mut f);
            crate::safedel::write_file(&p, &f).unwrap();
            assert!(load(L).is_err(), "damage {k} was accepted");
        }
        remove(L);
        assert!(load(L).is_err());
    }
}
