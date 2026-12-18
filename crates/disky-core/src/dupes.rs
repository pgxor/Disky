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

// ── Hard links ──────────────────────────────────────────────────────────

fn open_checked(path: &str, access: u32, share: u32) -> io::Result<File> {
    use std::os::windows::io::AsRawHandle;
    let f = std::fs::OpenOptions::new()
        .access_mode(access)
        .share_mode(share)
        .open(path)?;
    if !crate::safedel::is_at(f.as_raw_handle() as _, std::path::Path::new(path)) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the file leads somewhere else",
        ));
    }
    Ok(f)
}

/// Replaces the file at `dup` with a hard link to the file at `keep`: both
/// paths keep working and show the same contents, stored once. Returns the
/// space freed (the old copy's size on disk).
///
/// The two are compared byte for byte first, while nobody can write to
/// either, and the link is made from the open `keep` file into the open,
/// checked folder of `dup`, so nothing can be swapped in between. Refused
/// for files on different drives, files that differ, and names that are
/// already the same file.
pub fn link_copy(keep: &str, dup: &str) -> io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Wdk::Storage::FileSystem::{FileLinkInformation, FileLinkInformationEx};
    const FILE_READ_DATA: u32 = 0x1;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    let refuse = |why: &str| Err(io::Error::other(why.to_string()));

    // No write sharing: neither can change while they're compared.
    let mut a = open_checked(
        keep,
        FILE_READ_DATA | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
        0x1,
    )?;
    let mut b = open_checked(dup, FILE_READ_DATA | FILE_READ_ATTRIBUTES, 0x1 | 0x4)?;
    let (ia, ib) = (file_id(&a), file_id(&b));
    match (ia, ib) {
        (Some(x), Some(y)) if x.0 != y.0 => return refuse("they're on different drives"),
        (Some(x), Some(y)) if x == y => return refuse("they're already the same file"),
        (Some(_), Some(_)) => {}
        _ => return refuse("couldn't identify the files"),
    }
    let (la, lb) = (a.metadata()?.len(), b.metadata()?.len());
    if la != lb {
        return refuse("they're no longer the same size");
    }
    let mut x = vec![0u8; BUF];
    let mut y = vec![0u8; BUF];
    loop {
        let n = read_up_to(&mut a, &mut x)?;
        let m = read_up_to(&mut b, &mut y)?;
        if n != m || x[..n] != y[..m] {
            return refuse("their contents differ now");
        }
        if n == 0 {
            break;
        }
    }
    let freed = crate::compress::disk_size(b.as_raw_handle() as _).unwrap_or(lb);

    let dup_path = std::path::Path::new(dup);
    let (Some(dir), Some(name)) = (dup_path.parent(), dup_path.file_name()) else {
        return refuse("not a file path");
    };
    let dir = crate::safedel::open_dir_exact(dir)?;
    let link = |class: i32, flags: u32| {
        let (buf, size) = crate::safedel::name_info(flags, dir.as_raw_handle() as _, name);
        crate::safedel::nt_set(a.as_raw_handle() as _, buf.as_ptr().cast(), size, class)
    };
    // Replace if it exists, with POSIX semantics (the old copy may still be
    // open, by us); then the classic form after closing our handle to it.
    if link(FileLinkInformationEx, 0x1 | 0x2) {
        return Ok(freed);
    }
    drop(b);
    if link(FileLinkInformation, 1) {
        return Ok(freed);
    }
    Err(io::Error::last_os_error())
}

/// BLAKE3 of a whole file (no cloud placeholders).
pub fn hash_file(path: &str, len: u64) -> Option<Hash> {
    let c = Candidate {
        id: 0,
        len,
        path: path.to_string(),
    };
    full(&c, &AtomicU64::new(0), &AtomicBool::new(false))
}

// ── Duplicate folders ───────────────────────────────────────────────────

/// Folders whose whole contents look the same: the same names, structure
/// and file lengths, from the scan alone (no disk reads). Only the
/// outermost of nested matches is kept; each group is two or more folders
/// of `min` bytes or more, largest first. `skip` leaves folders out
/// (Windows and program folders).
pub fn similar_folders(t: &crate::Tree, min: u64, skip: &dyn Fn(u32) -> bool) -> Vec<Vec<u32>> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash as _, Hasher};
    let mut order = Vec::new();
    t.below(crate::ROOT, |i, _| order.push(i));
    // Children before parents.
    let mut sig: HashMap<u32, u64> = HashMap::new();
    for &i in order.iter().rev() {
        let n = t.node(i);
        if !n.is_dir() {
            continue;
        }
        let mut kids: Vec<(String, bool, u64)> = t
            .children(i)
            .map(|c| {
                let cn = t.node(c);
                let v = if cn.is_dir() {
                    sig.get(&c).copied().unwrap_or(0)
                } else {
                    cn.logical
                };
                (t.name(c).to_lowercase(), cn.is_dir(), v)
            })
            .collect();
        kids.sort_unstable();
        let mut h = DefaultHasher::new();
        kids.hash(&mut h);
        sig.insert(i, h.finish());
    }
    let mut by_sig: HashMap<(u64, u64, u32), Vec<u32>> = HashMap::new();
    for (&i, &s) in &sig {
        let n = t.node(i);
        if n.logical >= min && n.files > 0 && !skip(i) && t.is_alive(i) {
            by_sig.entry((s, n.logical, n.files)).or_default().push(i);
        }
    }
    let mut groups: Vec<Vec<u32>> = by_sig.into_values().filter(|g| g.len() > 1).collect();
    // Drop folders whose parent is itself in a group: the parents cover them.
    let grouped: std::collections::HashSet<u32> = groups.iter().flatten().copied().collect();
    for g in &mut groups {
        g.retain(|&f| !grouped.contains(&t.node(f).parent));
        g.sort_unstable();
    }
    groups.retain(|g| g.len() > 1);
    groups.sort_by_key(|g| std::cmp::Reverse(t.node(g[0]).size * (g.len() as u64 - 1)));
    groups
}

/// One file of a candidate folder: its path relative to the folder, its
/// node, full path and length.
#[derive(Clone, Debug)]
pub struct FolderFile {
    pub rel: String,
    pub id: u32,
    pub path: String,
    pub len: u64,
}

/// Splits each group of similar folders (`similar_folders`, with their
/// files) into the folders that really are identical, file by file.
/// `known` gives files already hashed (node -> group number from `find`):
/// two files in the same group are equal without reading them again.
pub fn identical_folders(
    candidates: Vec<Vec<(u32, Vec<FolderFile>)>>,
    known: &HashMap<u32, usize>,
    cancel: &AtomicBool,
) -> Vec<Vec<u32>> {
    #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    enum Key {
        Empty,
        Group(usize),
        Hash(Hash),
    }
    let mut out = Vec::new();
    for group in candidates {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        // Per folder: its files' contents in relative-path order.
        let keyed: Vec<(u32, Option<Vec<Key>>)> = group
            .into_par_iter()
            .map(|(folder, mut files)| {
                files.sort_by(|a, b| a.rel.cmp(&b.rel));
                let keys: Option<Vec<Key>> = files
                    .iter()
                    .map(|f| {
                        if cancel.load(Ordering::Relaxed) {
                            None
                        } else if f.len == 0 {
                            Some(Key::Empty)
                        } else if let Some(&g) = known.get(&f.id) {
                            Some(Key::Group(g))
                        } else {
                            hash_file(&f.path, f.len).map(Key::Hash)
                        }
                    })
                    .collect();
                let names: Vec<String> = files.iter().map(|f| f.rel.to_lowercase()).collect();
                (folder, keys.map(|k| (names, k)))
            })
            .map(|(f, k)| {
                (
                    f,
                    k.map(|(names, keys)| {
                        // Names are part of the key: same contents under
                        // other names isn't the same folder.
                        let mut v = keys;
                        let mut h = blake3::Hasher::new();
                        for n in names {
                            h.update(n.as_bytes());
                            h.update(&[0]);
                        }
                        v.push(Key::Hash(*h.finalize().as_bytes()));
                        v
                    }),
                )
            })
            .collect();
        let mut by_key: HashMap<Vec<Key>, Vec<u32>> = HashMap::new();
        for (folder, keys) in keyed {
            if let Some(k) = keys {
                by_key.entry(k).or_default().push(folder);
            }
        }
        out.extend(by_key.into_values().filter(|g| g.len() > 1));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_identical_copies_only() {
        let dir = crate::test_temp_dir().join(format!("disky-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
        let (k, d, other) = (
            dir.join("keep.bin"),
            dir.join("dup.bin"),
            dir.join("other.bin"),
        );
        std::fs::write(&k, &data).unwrap();
        std::fs::write(&d, &data).unwrap();
        let mut changed = data.clone();
        changed[150_000] ^= 1;
        std::fs::write(&other, &changed).unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();

        assert!(link_copy(&s(&k), &s(&other)).is_err(), "different contents");
        assert_eq!(std::fs::read(&other).unwrap(), changed);
        let freed = link_copy(&s(&k), &s(&d)).unwrap();
        assert!(freed >= 300_000);
        assert_eq!(std::fs::read(&d).unwrap(), data);
        // Now one file with two names.
        let id = |p: &std::path::Path| file_id(&File::open(p).unwrap()).unwrap();
        assert_eq!(id(&k), id(&d));
        assert!(link_copy(&s(&k), &s(&d)).is_err(), "already the same file");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_identical_folders() {
        let dir = crate::test_temp_dir().join(format!("disky-dfolders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // a and b are copies; c has the same names and sizes but one byte differs.
        let files = [("x.bin", vec![1u8; 5000]), ("sub/y.txt", b"hello".to_vec())];
        let mut t = crate::Tree::new("T:");
        let mut folders = Vec::new();
        for (k, name) in ["a", "b", "c"].iter().enumerate() {
            let f = t.add(crate::ROOT, name, true, 0, 0, 0);
            let sub = t.add(f, "sub", true, 0, 0, 0);
            folders.push((f, sub));
            for (rel, data) in &files {
                let mut data = data.clone();
                if k == 2 && rel.ends_with(".bin") {
                    data[10] = 9;
                }
                let p = dir.join(name).join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, &data).unwrap();
            }
        }
        // Nodes are added after the folders, in the same order per folder.
        let mut ids = Vec::new();
        for (k, &(f, sub)) in folders.iter().enumerate() {
            let x = t.add(f, "x.bin", false, 8192, 5000, 1);
            let y = t.add(sub, "y.txt", false, 4096, 5, 1);
            ids.push((k, x, y));
        }
        t.finish();
        let groups = similar_folders(&t, 0, &|_| false);
        assert_eq!(groups.len(), 1, "{groups:?}");
        assert_eq!(groups[0].len(), 3);

        let cands = vec![
            ids.iter()
                .map(|&(k, x, y)| {
                    let base = dir.join(["a", "b", "c"][k]);
                    let ff = |rel: &str, id: u32, len: u64| FolderFile {
                        rel: rel.into(),
                        id,
                        path: base.join(rel).to_string_lossy().into_owned(),
                        len,
                    };
                    (
                        folders[k].0,
                        vec![ff("x.bin", x, 5000), ff(r"sub\y.txt", y, 5)],
                    )
                })
                .collect(),
        ];
        let same = identical_folders(cands, &HashMap::new(), &AtomicBool::new(false));
        assert_eq!(same.len(), 1);
        let mut g = same[0].clone();
        g.sort_unstable();
        assert_eq!(g, vec![folders[0].0, folders[1].0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_copies_but_not_lookalikes_or_hard_links() {
        let dir = crate::test_temp_dir().join(format!("disky-dupes-{}", std::process::id()));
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
