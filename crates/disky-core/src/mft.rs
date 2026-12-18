//! Fast NTFS scanning by reading the Master File Table (MFT) directly.
//!
//! Instead of asking Windows for each folder's contents, which costs one
//! system call per folder, this reads the volume's whole file table
//! sequentially in large blocks and parses every record. This is how the
//! fastest disk analyzers work, and it needs administrator rights.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::mpsc;
use std::thread;

use crate::tree::{NONE, ROOT, Tree};

/// Bytes read from disk per block.
const CHUNK: usize = 8 << 20;
/// MFT record number of the volume's root folder.
const ROOT_RECORD: usize = 5;
/// Marks a record whose name we have not seen yet.
const NO_NAME: u8 = 255;
const IN_USE: u8 = 1;
const IS_DIR: u8 = 2;

const ATTR_STANDARD_INFORMATION: u32 = 0x10;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
const ATTR_END: u32 = 0xFFFF_FFFF;
/// The smallest attribute: its common header (resident form).
const ATTR_MIN: usize = 0x18;
/// A non-resident attribute's header, up to the run list.
const NONRES_MIN: usize = 0x40;
/// Filename namespace used only for old 8.3 short names.
const NAMESPACE_DOS: u8 = 2;

#[inline]
fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
#[inline]
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
#[inline]
fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Windows FILETIME (100 ns ticks since 1601) to Unix seconds.
#[inline]
fn filetime_to_unix(ft: u64) -> u32 {
    (ft / 10_000_000)
        .saturating_sub(11_644_473_600)
        .min(u32::MAX as u64) as u32
}

/// What we keep per MFT record while scanning: 32 bytes.
#[derive(Clone, Copy)]
struct Rec {
    size: u64,
    logical: u64,
    parent: u32,
    name_start: u32,
    mtime: u32,
    name_len: u16,
    namespace: u8,
    flags: u8,
}

const EMPTY: Rec = Rec {
    size: 0,
    logical: 0,
    parent: NONE,
    name_start: 0,
    mtime: 0,
    name_len: 0,
    namespace: NO_NAME,
    flags: 0,
};

struct Volume {
    cluster: u64,
    record_size: usize,
    /// (first cluster or None for a sparse run, length in clusters)
    runs: Vec<(Option<u64>, u64)>,
    mft_bytes: u64,
}

/// Scans an NTFS volume, for example `scan('C', &|fraction| ...)`.
pub fn scan(letter: char, progress: &(dyn Fn(f32) + Sync)) -> io::Result<Tree> {
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2 | 0x4) // read | write | delete
        .open(format!(r"\\.\{letter}:"))?;
    let vol = read_layout(&mut file)?;
    // Node numbers are u32, and NONE is reserved.
    let total_records = (vol.mft_bytes / vol.record_size as u64).min(NONE as u64 - 1) as usize;
    let rs = vol.record_size;

    // A reader thread streams the table in big blocks while this thread parses.
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(3);
    let runs = vol.runs.clone();
    let (cluster, mft_bytes) = (vol.cluster, vol.mft_bytes);
    let reader = thread::spawn(move || -> io::Result<()> {
        let mut left = mft_bytes;
        for (lcn, clusters) in runs {
            let mut run_left = clusters.saturating_mul(cluster).min(left);
            if let Some(lcn) = lcn {
                let at = lcn
                    .checked_mul(cluster)
                    .ok_or_else(|| invalid("$MFT run out of range"))?;
                file.seek(SeekFrom::Start(at))?;
            }
            while run_left > 0 {
                let n = run_left.min(CHUNK as u64) as usize;
                let mut buf = vec![0u8; n];
                if lcn.is_some() {
                    file.read_exact(&mut buf)?;
                }
                run_left -= n as u64;
                left -= n as u64;
                if tx.send(buf).is_err() {
                    return Ok(());
                }
            }
            if left == 0 {
                break;
            }
        }
        Ok(())
    });

    let mut recs = vec![EMPTY; total_records];
    let mut names: Vec<u16> = Vec::with_capacity(total_records * 14);
    let mut carry: Vec<u8> = Vec::new();
    let mut index = 0usize;
    let mut done = 0u64;
    for chunk in rx {
        done += chunk.len() as u64;
        let mut buf = if carry.is_empty() {
            chunk
        } else {
            let mut c = std::mem::take(&mut carry);
            c.extend_from_slice(&chunk);
            c
        };
        let whole = buf.len() / rs * rs;
        parse_block(&mut buf[..whole], index, rs, cluster, &mut recs, &mut names);
        index += whole / rs;
        carry = buf[whole..].to_vec();
        progress((done as f64 / mft_bytes as f64) as f32 * 0.95);
    }
    reader
        .join()
        .map_err(|_| io::Error::other("MFT reader thread panicked"))??;

    let tree = build_tree(letter, &recs, &names);
    progress(1.0);
    Ok(tree)
}

/// Reads the boot sector and record 0 ($MFT itself) to find where the table is.
fn read_layout(file: &mut File) -> io::Result<Volume> {
    let mut boot = vec![0u8; 4096];
    file.read_exact(&mut boot)?;
    if &boot[3..11] != b"NTFS    " {
        return Err(invalid("not an NTFS volume"));
    }
    let bad = || invalid("unexpected NTFS boot sector values");
    let bps = u16le(&boot, 0x0B) as u64;
    if !(256..=4096).contains(&bps) {
        return Err(bad());
    }
    let spc_raw = boot[0x0D];
    // Values over 0x80 are a power of two: 2^(256 - value). Clusters are at most 2 MB.
    let spc = if spc_raw > 0x80 {
        1u64.checked_shl(256 - spc_raw as u32).ok_or_else(bad)?
    } else {
        spc_raw as u64
    };
    let cluster = bps * spc;
    if cluster == 0 || cluster > 2 << 20 {
        return Err(bad());
    }
    let volume_bytes = u64le(&boot, 0x28).saturating_mul(bps);
    let mft_lcn = u64le(&boot, 0x30);
    let cpr = boot[0x40] as i8;
    let record_size = if cpr > 0 {
        cpr as u64 * cluster
    } else {
        1u64.checked_shl(-(cpr as i32) as u32).ok_or_else(bad)?
    } as usize;
    if !(256..=65536).contains(&record_size) {
        return Err(bad());
    }

    let read_len = record_size.div_ceil(bps as usize) * bps as usize;
    let mut rec0 = vec![0u8; read_len];
    file.seek(SeekFrom::Start(
        mft_lcn.checked_mul(cluster).ok_or_else(bad)?,
    ))?;
    file.read_exact(&mut rec0)?;
    let rec0 = &mut rec0[..record_size];
    if &rec0[0..4] != b"FILE" || !apply_fixup(rec0) {
        return Err(invalid("cannot read the $MFT record"));
    }

    let used = (u32le(rec0, 0x18) as usize).min(record_size);
    let mut a = u16le(rec0, 0x14) as usize;
    while a + 16 <= used {
        let ty = u32le(rec0, a);
        let len = u32le(rec0, a + 4) as usize;
        if ty == ATTR_END || len < ATTR_MIN || a + len > used {
            break;
        }
        if ty == ATTR_DATA && rec0[a + 8] != 0 && rec0[a + 9] == 0 && len >= NONRES_MIN {
            let runs_at = a + u16le(rec0, a + 0x20) as usize;
            if runs_at >= a + len {
                break;
            }
            let runs = decode_runs(&rec0[runs_at..a + len]);
            let mft_bytes = u64le(rec0, a + 0x30);
            // A damaged length must not make the scan allocate without limit.
            if mft_bytes == 0 || (volume_bytes > 0 && mft_bytes > volume_bytes) {
                return Err(invalid("$MFT size out of range"));
            }
            return Ok(Volume {
                cluster,
                record_size,
                runs,
                mft_bytes,
            });
        }
        a += len;
    }
    Err(invalid("$MFT has no data attribute"))
}

/// Decodes an NTFS run list into (start cluster, length) pairs.
fn decode_runs(b: &[u8]) -> Vec<(Option<u64>, u64)> {
    let mut out = Vec::new();
    let (mut p, mut lcn) = (0usize, 0i64);
    while p < b.len() && b[p] != 0 {
        let len_sz = (b[p] & 0x0F) as usize;
        let off_sz = (b[p] >> 4) as usize;
        p += 1;
        if p + len_sz + off_sz > b.len() || len_sz == 0 || len_sz > 8 || off_sz > 8 {
            break;
        }
        let mut len = 0u64;
        for i in 0..len_sz {
            len |= (b[p + i] as u64) << (8 * i);
        }
        p += len_sz;
        if off_sz == 0 {
            out.push((None, len));
        } else {
            let mut off = 0i64;
            for i in 0..off_sz {
                off |= (b[p + i] as i64) << (8 * i);
            }
            // Sign-extend.
            let shift = 64 - 8 * off_sz as u32;
            off = (off << shift) >> shift;
            lcn += off;
            out.push((Some(lcn as u64), len));
        }
        p += off_sz;
    }
    out
}

/// Undoes NTFS's "update sequence" protection on a record. Returns false for
/// a damaged or half-written record.
fn apply_fixup(rec: &mut [u8]) -> bool {
    let rs = rec.len();
    let uo = u16le(rec, 4) as usize;
    let uc = u16le(rec, 6) as usize;
    if uc < 2 || uo + uc * 2 > rs {
        return false;
    }
    let (u0, u1) = (rec[uo], rec[uo + 1]);
    for i in 1..uc {
        let end = i * 512;
        if end > rs {
            break;
        }
        if rec[end - 2] != u0 || rec[end - 1] != u1 {
            return false;
        }
        rec[end - 2] = rec[uo + 2 * i];
        rec[end - 1] = rec[uo + 2 * i + 1];
    }
    true
}

/// Clusters actually stored on disk for a run list (sparse runs don't count).
fn allocated_clusters(b: &[u8]) -> u64 {
    let (mut p, mut total) = (0usize, 0u64);
    while p < b.len() && b[p] != 0 {
        let len_sz = (b[p] & 0x0F) as usize;
        let off_sz = (b[p] >> 4) as usize;
        p += 1;
        if p + len_sz + off_sz > b.len() || len_sz == 0 || len_sz > 8 || off_sz > 8 {
            break;
        }
        if off_sz != 0 {
            let mut len = 0u64;
            for i in 0..len_sz {
                len |= (b[p + i] as u64) << (8 * i);
            }
            total += len;
        }
        p += len_sz + off_sz;
    }
    total
}

/// What one record says about its file (or, for an extension record, about
/// its base record's file). Records parse independently into these on worker
/// threads; `merge` then applies them in record order.
#[derive(Clone, Copy)]
struct Found {
    target: u32,
    /// Flags for a base record (`IN_USE`, `IS_DIR`); 0 for an extension.
    flags: u8,
    has_mtime: bool,
    mtime: u32,
    /// The best name in this record: namespace (`NO_NAME` if none), parent,
    /// and its place in the worker's own names buffer.
    namespace: u8,
    parent: u32,
    name_start: u32,
    name_len: u16,
    size: u64,
    logical: u64,
}

/// Parses one record into `out`, its name into `names`. False for a free,
/// damaged or out-of-range record.
fn parse_one(
    rec: &mut [u8],
    index: usize,
    cluster: u64,
    total: usize,
    out: &mut Found,
    names: &mut Vec<u16>,
) -> bool {
    // Cheap checks first: most unused records stop here, before the fixups.
    if &rec[0..4] != b"FILE" || u16le(rec, 0x16) & 1 == 0 || !apply_fixup(rec) {
        return false;
    }
    let flags = u16le(rec, 0x16);
    // An extension record holds overflow attributes of its base record.
    let base = (u64le(rec, 0x20) & 0xFFFF_FFFF_FFFF) as usize;
    let target = if base != 0 { base } else { index };
    if target >= total {
        return false;
    }
    *out = Found {
        target: target as u32,
        flags: if base == 0 {
            IN_USE | if flags & 2 != 0 { IS_DIR } else { 0 }
        } else {
            0
        },
        has_mtime: false,
        mtime: 0,
        namespace: NO_NAME,
        parent: NONE,
        name_start: 0,
        name_len: 0,
        size: 0,
        logical: 0,
    };

    let used = (u32le(rec, 0x18) as usize).min(rec.len());
    let mut a = u16le(rec, 0x14) as usize;
    while a + 16 <= used {
        let ty = u32le(rec, a);
        let len = u32le(rec, a + 4) as usize;
        // Every attribute has at least its 0x18-byte header; reading a
        // shorter one would run past the record on a damaged table.
        if ty == ATTR_END || len < ATTR_MIN || a + len > used {
            break;
        }
        let end = a + len;
        let non_resident = rec[a + 8] != 0;
        match ty {
            ATTR_STANDARD_INFORMATION if !non_resident => {
                let v = a + u16le(rec, a + 0x14) as usize;
                if v + 0x10 <= end {
                    out.mtime = filetime_to_unix(u64le(rec, v + 0x08));
                    out.has_mtime = true;
                }
            }
            ATTR_FILE_NAME if !non_resident => {
                let v = a + u16le(rec, a + 0x14) as usize;
                if v + 0x42 > end {
                    a = end;
                    continue;
                }
                let n_len = rec[v + 0x40] as usize;
                let ns = rec[v + 0x41];
                // Prefer the long Windows name over the 8.3 short name.
                if better(out.namespace, ns) && v + 0x42 + n_len * 2 <= end {
                    out.parent = (u64le(rec, v) & 0xFFFF_FFFF_FFFF).min(NONE as u64 - 1) as u32;
                    out.name_start = names.len() as u32;
                    out.name_len = n_len as u16;
                    out.namespace = ns;
                    for i in 0..n_len {
                        names.push(u16le(rec, v + 0x42 + i * 2));
                    }
                }
            }
            ATTR_DATA => {
                if !non_resident {
                    // Small file stored inside the MFT record itself.
                    out.logical += u32le(rec, a + 0x10) as u64;
                } else if len >= NONRES_MIN {
                    // Size on disk = the clusters really allocated, summed over
                    // every piece of the stream. The header's "allocated size"
                    // can't be trusted for this: $BadClus:$Bad, for example,
                    // claims the whole volume but is one big sparse hole.
                    let runs_at = a + u16le(rec, a + 0x20) as usize;
                    if runs_at < end {
                        out.size += allocated_clusters(&rec[runs_at..end]) * cluster;
                    }
                    // Only the first piece of a stream carries its length.
                    if u64le(rec, a + 0x10) == 0 {
                        out.logical += u64le(rec, a + 0x30);
                    }
                }
            }
            _ => {}
        }
        a = end;
    }
    true
}

/// Whether a name in namespace `new` should replace the one in `current`.
#[inline]
fn better(current: u8, new: u8) -> bool {
    current == NO_NAME || (current == NAMESPACE_DOS && new != NAMESPACE_DOS)
}

/// Applies one parsed record; `local` is the names buffer `f` points into.
fn merge(f: &Found, local: &[u16], recs: &mut [Rec], names: &mut Vec<u16>) {
    let r = &mut recs[f.target as usize];
    r.flags |= f.flags;
    if f.has_mtime {
        r.mtime = f.mtime;
    }
    if f.namespace != NO_NAME && better(r.namespace, f.namespace) {
        r.parent = f.parent;
        r.name_start = names.len() as u32;
        r.name_len = f.name_len;
        r.namespace = f.namespace;
        let s = f.name_start as usize;
        names.extend_from_slice(&local[s..s + f.name_len as usize]);
    }
    r.size += f.size;
    r.logical += f.logical;
}

/// Parses and applies one record (the tests' way in).
#[cfg(test)]
fn parse_record(
    rec: &mut [u8],
    index: usize,
    cluster: u64,
    recs: &mut [Rec],
    names: &mut Vec<u16>,
) {
    let mut f = Found {
        target: 0,
        flags: 0,
        has_mtime: false,
        mtime: 0,
        namespace: NO_NAME,
        parent: NONE,
        name_start: 0,
        name_len: 0,
        size: 0,
        logical: 0,
    };
    let mut local = Vec::new();
    if parse_one(rec, index, cluster, recs.len(), &mut f, &mut local) {
        merge(&f, &local, recs, names);
    }
}

/// Parses a block of whole records on all cores, then applies them in order.
fn parse_block(
    buf: &mut [u8],
    first: usize,
    rs: usize,
    cluster: u64,
    recs: &mut [Rec],
    names: &mut Vec<u16>,
) {
    use rayon::prelude::*;
    /// Records per task: enough work to be worth a thread hop.
    const PER_TASK: usize = 512;
    let total = recs.len();
    let parts: Vec<(Vec<Found>, Vec<u16>)> = buf
        .par_chunks_mut(rs * PER_TASK)
        .enumerate()
        .map(|(t, part)| {
            let mut found = Vec::with_capacity(part.len() / rs);
            let mut local = Vec::with_capacity(part.len() / rs * 12);
            for (k, rec) in part.chunks_exact_mut(rs).enumerate() {
                let index = first + t * PER_TASK + k;
                if index >= total {
                    break;
                }
                let mut f = Found {
                    target: 0,
                    flags: 0,
                    has_mtime: false,
                    mtime: 0,
                    namespace: NO_NAME,
                    parent: NONE,
                    name_start: 0,
                    name_len: 0,
                    size: 0,
                    logical: 0,
                };
                if parse_one(rec, index, cluster, total, &mut f, &mut local) {
                    found.push(f);
                }
            }
            (found, local)
        })
        .collect();
    for (found, local) in &parts {
        for f in found {
            merge(f, local, recs, names);
        }
    }
}

/// Links the records into a tree by walking down from the root folder, so
/// only files actually reachable from the root are included.
fn build_tree(letter: char, recs: &[Rec], names: &[u16]) -> Tree {
    let n = recs.len();
    let mut first = vec![NONE; n];
    let mut next = vec![NONE; n];
    let mut count = 0usize;
    for (i, r) in recs.iter().enumerate() {
        if i == ROOT_RECORD || r.flags & IN_USE == 0 || r.namespace == NO_NAME {
            continue;
        }
        let p = r.parent as usize;
        if p >= n || recs[p].flags & (IN_USE | IS_DIR) != (IN_USE | IS_DIR) {
            continue;
        }
        next[i] = first[p];
        first[p] = i as u32;
        count += 1;
    }

    let mut tree = Tree::with_capacity(&format!("{letter}:"), count + 1, names.len() + count);
    if ROOT_RECORD >= n {
        tree.finish();
        return tree;
    }
    // Record number to node, for live updates from the change journal.
    let mut records = vec![NONE; n];
    records[ROOT_RECORD] = ROOT;
    let mut stack: Vec<(u32, u32)> = Vec::new();
    let mut c = first[ROOT_RECORD];
    while c != NONE {
        stack.push((c, ROOT));
        c = next[c as usize];
    }
    while let Some((ri, parent)) = stack.pop() {
        let r = &recs[ri as usize];
        let name = &names[r.name_start as usize..r.name_start as usize + r.name_len as usize];
        let dir = r.flags & IS_DIR != 0;
        let node = tree.add_utf16(parent, name, dir, r.size, r.logical, r.mtime);
        records[ri as usize] = node;
        if dir {
            let mut c = first[ri as usize];
            while c != NONE {
                stack.push((c, node));
                c = next[c as usize];
            }
        }
    }
    tree.finish();
    tree.set_records(records);
    tree
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record that ends right after a 16-byte attribute header used to
    /// read past its end. Damaged records must be skipped, never panic.
    #[test]
    fn damaged_records_dont_panic() {
        let rs = 1024;
        let mut seed = 0x1234_5678_u64;
        let mut recs = vec![EMPTY; 64];
        let mut names = Vec::new();
        for i in 0..20_000 {
            let mut rec = vec![0u8; rs];
            rec[0..4].copy_from_slice(b"FILE");
            // A valid fixup array, so parsing gets past it.
            rec[4..6].copy_from_slice(&0x30u16.to_le_bytes());
            rec[6..8].copy_from_slice(&3u16.to_le_bytes());
            rec[0x16] = 1;
            for b in rec.iter_mut().skip(0x38) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *b = seed as u8;
            }
            // Attributes start near the end on some records.
            let first = if i % 3 == 0 { rs - 16 - (i % 40) } else { 0x38 };
            rec[0x14..0x16].copy_from_slice(&(first as u16).to_le_bytes());
            rec[0x18..0x1C].copy_from_slice(&(rs as u32).to_le_bytes());
            rec[0x20..0x28].fill(0);
            for k in 1..3 {
                rec[k * 512 - 2] = rec[0x30];
                rec[k * 512 - 1] = rec[0x31];
            }
            parse_record(&mut rec, i % 64, 4096, &mut recs, &mut names);
        }
        // The exact case: a 16-byte attribute ending the record, for each kind read.
        for ty in [ATTR_STANDARD_INFORMATION, ATTR_FILE_NAME, ATTR_DATA] {
            let mut rec = vec![0u8; rs];
            rec[0..4].copy_from_slice(b"FILE");
            rec[4..6].copy_from_slice(&0x30u16.to_le_bytes());
            rec[6..8].copy_from_slice(&3u16.to_le_bytes());
            rec[0x16] = 1;
            let a = rs - 16;
            rec[0x14..0x16].copy_from_slice(&(a as u16).to_le_bytes());
            rec[0x18..0x1C].copy_from_slice(&(rs as u32).to_le_bytes());
            rec[a..a + 4].copy_from_slice(&ty.to_le_bytes());
            rec[a + 4..a + 8].copy_from_slice(&16u32.to_le_bytes());
            // The fixup check reads the record's last two bytes.
            rec[0x30] = rec[510];
            rec[0x31] = rec[511];
            rec[1022] = rec[0x30];
            rec[1023] = rec[0x31];
            parse_record(&mut rec, 0, 4096, &mut recs, &mut names);
        }
    }

    /// A valid record: in use (a folder if `dir`), extension of `base` if
    /// non-zero, with a timestamp, the given names and a resident data size.
    fn make_record(base: u64, dir: bool, names: &[(u64, u8, &str)], data: u32) -> Vec<u8> {
        let rs = 1024;
        let mut rec = vec![0u8; rs];
        rec[0..4].copy_from_slice(b"FILE");
        rec[4..6].copy_from_slice(&0x30u16.to_le_bytes());
        rec[6..8].copy_from_slice(&3u16.to_le_bytes());
        rec[0x14..0x16].copy_from_slice(&0x38u16.to_le_bytes());
        rec[0x16..0x18].copy_from_slice(&(1u16 | if dir { 2 } else { 0 }).to_le_bytes());
        rec[0x18..0x1C].copy_from_slice(&(rs as u32).to_le_bytes());
        rec[0x20..0x28].copy_from_slice(&base.to_le_bytes());
        let mut a = 0x38;
        let mut attr = |rec: &mut Vec<u8>, ty: u32, value: &[u8]| {
            let len = (0x18 + value.len()).next_multiple_of(8);
            rec[a..a + 4].copy_from_slice(&ty.to_le_bytes());
            rec[a + 4..a + 8].copy_from_slice(&(len as u32).to_le_bytes());
            rec[a + 0x10..a + 0x14].copy_from_slice(&(value.len() as u32).to_le_bytes());
            rec[a + 0x14..a + 0x16].copy_from_slice(&0x18u16.to_le_bytes());
            rec[a + 0x18..a + 0x18 + value.len()].copy_from_slice(value);
            a += len;
        };
        if base == 0 {
            let mut si = vec![0u8; 0x30];
            si[8..16].copy_from_slice(&133_000_000_000_000_000u64.to_le_bytes());
            attr(&mut rec, ATTR_STANDARD_INFORMATION, &si);
        }
        for (parent, ns, name) in names {
            let units: Vec<u16> = name.encode_utf16().collect();
            let mut v = vec![0u8; 0x42 + units.len() * 2];
            v[0..8].copy_from_slice(&parent.to_le_bytes());
            v[0x40] = units.len() as u8;
            v[0x41] = *ns;
            for (i, u) in units.iter().enumerate() {
                v[0x42 + i * 2..0x44 + i * 2].copy_from_slice(&u.to_le_bytes());
            }
            attr(&mut rec, ATTR_FILE_NAME, &v);
        }
        attr(&mut rec, ATTR_DATA, &vec![1u8; data as usize]);
        rec[a..a + 4].copy_from_slice(&ATTR_END.to_le_bytes());
        // The update sequence: the last two bytes of each sector move to the
        // array, and the sequence number takes their place.
        rec[0x30..0x32].copy_from_slice(&[0xAB, 0xCD]);
        for k in 1..3 {
            let end = k * 512;
            rec[0x30 + 2 * k] = rec[end - 2];
            rec[0x31 + 2 * k] = rec[end - 1];
            rec[end - 2] = 0xAB;
            rec[end - 1] = 0xCD;
        }
        rec
    }

    /// Parsing on all cores gives what parsing one record at a time does.
    #[test]
    fn parallel_parse_matches_sequential() {
        let rs = 1024;
        let n = 5000;
        let mut table = Vec::with_capacity(n * rs);
        for i in 0..n {
            let rec = match i {
                0..=15 => make_record(0, i == 5, &[(5, 1, "sys")], 0),
                // Every 97th record is an extension of an earlier one, adding a
                // long name after a short one, and more data.
                i if i % 97 == 0 => {
                    make_record(i as u64 - 40, false, &[(5, 1, "LongName.txt")], 300)
                }
                // Every 13th has an 8.3 name first, then the long one.
                i if i % 13 == 0 => make_record(
                    0,
                    false,
                    &[
                        (5, NAMESPACE_DOS, "FILE~1.TXT"),
                        (5, 1, &format!("file {i}.txt")),
                    ],
                    i as u32 % 600,
                ),
                // Every 7th is free.
                i if i % 7 == 0 => vec![0u8; rs],
                i if i % 11 == 0 => make_record(0, true, &[(5, 1, &format!("dir {i}"))], 0),
                // Every 89th only has a short name; its extension may add a long one.
                i if i % 89 == 0 => make_record(0, false, &[(5, NAMESPACE_DOS, "SHORT~1")], 10),
                i => make_record(0, false, &[(5, 1, &format!("f{i}"))], i as u32 % 700),
            };
            table.extend(rec);
        }
        // Damage a few, which must be skipped the same way.
        for i in [100usize, 2001, 4999] {
            table[i * rs + 511] ^= 0xFF;
        }

        let mut seq_recs = vec![EMPTY; n];
        let mut seq_names = Vec::new();
        let mut copy = table.clone();
        for (i, rec) in copy.chunks_exact_mut(rs).enumerate() {
            parse_record(rec, i, 4096, &mut seq_recs, &mut seq_names);
        }
        let mut par_recs = vec![EMPTY; n];
        let mut par_names = Vec::new();
        // In two blocks, like two reads from disk.
        let (a, b) = table.split_at_mut(1700 * rs);
        parse_block(a, 0, rs, 4096, &mut par_recs, &mut par_names);
        parse_block(b, 1700, rs, 4096, &mut par_recs, &mut par_names);

        let name = |r: &Rec, names: &[u16]| {
            String::from_utf16_lossy(
                &names[r.name_start as usize..r.name_start as usize + r.name_len as usize],
            )
        };
        let mut used = 0;
        for i in 0..n {
            let (x, y) = (&seq_recs[i], &par_recs[i]);
            assert_eq!(
                (x.size, x.logical, x.parent, x.mtime, x.namespace, x.flags),
                (y.size, y.logical, y.parent, y.mtime, y.namespace, y.flags),
                "record {i}"
            );
            assert_eq!(name(x, &seq_names), name(y, &par_names), "record {i}");
            used += (x.flags & IN_USE != 0) as usize;
        }
        assert!(used > 4000);
        assert!(name(&par_recs[13 * 3], &par_names).starts_with("file "));
        assert_eq!(seq_recs[100].flags, 0);
    }

    #[test]
    fn decodes_run_lists() {
        // 0x21: 1-byte length, 2-byte offset. Then a negative relative offset.
        let runs = decode_runs(&[0x21, 0x10, 0x00, 0x01, 0x21, 0x08, 0x00, 0xFF, 0x00]);
        assert_eq!(runs, vec![(Some(0x100), 0x10), (Some(0x100 - 0x100), 0x08)]);
    }

    #[test]
    fn sparse_runs_take_no_space() {
        // 16 real clusters, then a 4-byte-length sparse run of 0x1000000 clusters
        // (like $BadClus:$Bad), then 8 real clusters.
        let runs = [
            0x21, 0x10, 0x00, 0x01, 0x04, 0x00, 0x00, 0x00, 0x01, 0x21, 0x08, 0x00, 0x02, 0x00,
        ];
        assert_eq!(allocated_clusters(&runs), 0x10 + 0x08);
    }
}
