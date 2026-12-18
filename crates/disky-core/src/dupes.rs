//! Finding files with identical contents.
//!
//! Files are compared in three rounds, and each round only reads what the one
//! before couldn't rule out:
//! 1. Same exact length (from the scan, no disk reads).
//! 2. Same fingerprint of the first and last 64 KB.
//! 3. Same BLAKE3 hash of the whole file.
//!
//! Hard links (one file with several names) are recognised by their NTFS file
//! ID and counted once, since deleting one frees nothing.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;

/// A file that might have duplicates.
#[derive(Clone, Debug)]
pub struct Candidate {
    /// Its node in the tree.
    pub id: u32,
    /// Exact length in bytes.
    pub len: u64,
    pub path: String,
}

const EDGE: u64 = 64 * 1024;
const BUF: usize = 256 * 1024;
/// Files are read by a few threads at once: enough to keep an SSD busy
/// without flooding a hard disk.
const READERS: usize = 4;

type Hash = [u8; 32];

/// Files whose contents aren't on this disk: OneDrive "online-only" and
/// other cloud placeholders, and offline files. Reading one would make
/// Windows download all of it, so they are never compared.
const NOT_LOCAL: u32 = 0x0040_0000 // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    | 0x0004_0000 // FILE_ATTRIBUTE_RECALL_ON_OPEN
    | 0x1000; // FILE_ATTRIBUTE_OFFLINE

fn open(path: &str) -> io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    const FILE_SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
    const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)?;
    // Opening doesn't download a placeholder; reading would.
    if f.metadata()?.file_attributes() & NOT_LOCAL != 0 {
        return Err(io::Error::other(
            "cloud placeholder: contents not on this disk",
        ));
    }
    Ok(f)
}

/// The volume serial number and file index together name the file itself,
/// whichever of its names was used to open it.
fn file_id(f: &File) -> Option<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) };
    (ok != 0).then_some({
        (
            info.dwVolumeSerialNumber,
            (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64,
        )
    })
}

fn read_up_to(f: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// Fingerprint of the first and last 64 KB, plus the file's identity.
fn edges(c: &Candidate) -> Option<(Hash, (u32, u64))> {
    let mut f = open(&c.path).ok()?;
    let id = file_id(&f)?;
    let mut h = blake3::Hasher::new();
    // Files up to 128 KB are read whole, so this fingerprint is their full hash.
    let first = if c.len <= 2 * EDGE { 2 * EDGE } else { EDGE };
    let mut buf = vec![0u8; first as usize];
    let n = read_up_to(&mut f, &mut buf).ok()?;
    h.update(&buf[..n]);
    if c.len > 2 * EDGE {
        f.seek(SeekFrom::End(-(EDGE as i64))).ok()?;
        let n = read_up_to(&mut f, &mut buf[..EDGE as usize]).ok()?;
        h.update(&buf[..n]);
    }
    Some((*h.finalize().as_bytes(), id))
}

fn full(c: &Candidate, done: &AtomicU64, cancel: &AtomicBool) -> Option<Hash> {
    let mut f = open(&c.path).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; BUF];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        done.fetch_add(n as u64, Ordering::Relaxed);
    }
    Some(*h.finalize().as_bytes())
}

/// Splits `items` into groups with the same key, keeping groups of two or more.
fn regroup<K: std::hash::Hash + Eq>(items: Vec<(K, Candidate)>) -> Vec<Vec<Candidate>> {
    let mut map: HashMap<K, Vec<Candidate>> = HashMap::new();
    for (k, c) in items {
        map.entry(k).or_default().push(c);
    }
    map.into_values().filter(|g| g.len() > 1).collect()
}

/// Groups of identical files, largest waste first. `progress` gets 0..1.
/// Returns early, with what it has, when `cancel` is set.
pub fn find(
    candidates: Vec<Candidate>,
    progress: &(dyn Fn(f32) + Sync),
    cancel: &AtomicBool,
) -> Vec<Vec<Candidate>> {
    find_with(candidates, READERS, progress, cancel)
}

/// Like `find`, reading with `readers` threads at once.
pub fn find_with(
    candidates: Vec<Candidate>,
    readers: usize,
    progress: &(dyn Fn(f32) + Sync),
    cancel: &AtomicBool,
) -> Vec<Vec<Candidate>> {
    let pool = match rayon::ThreadPoolBuilder::new()
        .num_threads(readers.clamp(1, 64))
        .build()
    {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };

    // Round 1: same length.
    let by_len = regroup(candidates.into_iter().map(|c| (c.len, c)).collect());

    // Round 2: same edges; one name per physical file.
    let flat: Vec<Candidate> = by_len.into_iter().flatten().collect();
    let total = flat.len().max(1) as f32;
    let seen = AtomicU64::new(0);
    let edged: Vec<(Hash, (u32, u64), Candidate)> = pool.install(|| {
        flat.into_par_iter()
            .filter_map(|c| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let r = edges(&c);
                let k = seen.fetch_add(1, Ordering::Relaxed) + 1;
                if k.is_multiple_of(64) {
                    progress(0.25 * k as f32 / total);
                }
                r.map(|(h, id)| (h, id, c))
            })
            .collect()
    });
    let mut unique_ids = std::collections::HashSet::new();
    let by_edges = regroup(
        edged
            .into_iter()
            .filter(|(_, id, _)| unique_ids.insert(*id))
            .map(|(h, _, c)| ((c.len, h), c))
            .collect(),
    );
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }

    // Round 3: same full hash. Small files were already read whole in round 2.
    let to_read: u64 = by_edges
        .iter()
        .flatten()
        .filter(|c| c.len > 2 * EDGE)
        .map(|c| c.len)
        .sum::<u64>()
        .max(1);
    let done = AtomicU64::new(0);
    let flat: Vec<Candidate> = by_edges.into_iter().flatten().collect();
    let hashed: Vec<((u64, Hash), Candidate)> = pool.install(|| {
        flat.into_par_iter()
            .filter_map(|c| {
                let h = if c.len > 2 * EDGE {
                    let h = full(&c, &done, cancel)?;
                    progress(0.25 + 0.75 * done.load(Ordering::Relaxed) as f32 / to_read as f32);
                    h
                } else {
                    // The edge fingerprint covered the whole file.
                    edges(&c)?.0
                };
                Some(((c.len, h), c))
            })
            .collect()
    });
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let mut groups = regroup(hashed);
    for g in &mut groups {
        g.sort_by(|a, b| a.path.cmp(&b.path));
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g[0].len * (g.len() as u64 - 1)));
    progress(1.0);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_copies_but_not_lookalikes_or_hard_links() {
        let dir = std::env::temp_dir().join(format!("disky-dupes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let big: Vec<u8> = (0..400_000u32).map(|i| (i % 251) as u8).collect();
        let mut middle_differs = big.clone();
        middle_differs[200_000] ^= 1;
        let write = |name: &str, data: &[u8]| {
            let p = dir.join(name);
            std::fs::write(&p, data).unwrap();
            p.to_string_lossy().into_owned()
        };
        let files = [
            write("a.bin", &big),
            write("b.bin", &big),
            write("c.bin", &middle_differs),
            write("small1.txt", b"hello"),
            write("small2.txt", b"hello"),
            write("other.txt", b"world"),
        ];
        let link = dir.join("a-link.bin");
        std::fs::hard_link(&files[0], &link).unwrap();
        let mut cands: Vec<Candidate> = files
            .iter()
            .enumerate()
            .map(|(i, p)| Candidate {
                id: i as u32,
                len: std::fs::metadata(p).unwrap().len(),
                path: p.clone(),
            })
            .collect();
        cands.push(Candidate {
            id: 99,
            len: big.len() as u64,
            path: link.to_string_lossy().into_owned(),
        });

        let groups = find(cands, &|_| {}, &AtomicBool::new(false));
        let mut ids: Vec<Vec<u32>> = groups
            .iter()
            .map(|g| {
                let mut v: Vec<u32> = g.iter().map(|c| c.id).collect();
                v.sort();
                v
            })
            .collect();
        ids.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        // a and b (the hard link to a counts once; c differs in the middle), and the two hellos.
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[1], vec![3, 4]);
        assert_eq!(ids[0].len(), 2);
        assert!(ids[0].contains(&1));
    }
}
