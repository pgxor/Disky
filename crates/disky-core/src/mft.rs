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
    let total_records = (vol.mft_bytes / vol.record_size as u64) as usize;
    let rs = vol.record_size;

    // A reader thread streams the table in big blocks while this thread parses.
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(3);
    let runs = vol.runs.clone();
    let (cluster, mft_bytes) = (vol.cluster, vol.mft_bytes);
    let reader = thread::spawn(move || -> io::Result<()> {
        let mut left = mft_bytes;
        for (lcn, clusters) in runs {
            let mut run_left = (clusters * cluster).min(left);
            if let Some(lcn) = lcn {
                file.seek(SeekFrom::Start(lcn * cluster))?;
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
        for rec in buf[..whole].chunks_exact_mut(rs) {
            if index < total_records {
                parse_record(rec, index, cluster, &mut recs, &mut names);
            }
            index += 1;
        }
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
    let bps = u16le(&boot, 0x0B) as u64;
    let spc_raw = boot[0x0D];
    let spc = if spc_raw > 0x80 {
        1u64 << (256 - spc_raw as u32)
    } else {
        spc_raw as u64
    };
    let cluster = bps * spc;
    let mft_lcn = u64le(&boot, 0x30);
    let cpr = boot[0x40] as i8;
    let record_size = if cpr > 0 {
        cpr as u64 * cluster
    } else {
        1u64 << (-(cpr as i32))
    } as usize;
    if bps == 0 || cluster == 0 || !(256..=65536).contains(&record_size) {
        return Err(invalid("unexpected NTFS boot sector values"));
    }

    let read_len = record_size.div_ceil(bps as usize) * bps as usize;
    let mut rec0 = vec![0u8; read_len];
    file.seek(SeekFrom::Start(mft_lcn * cluster))?;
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
        if ty == ATTR_END || len < 16 || a + len > used {
            break;
        }
        if ty == ATTR_DATA && rec0[a + 8] != 0 && rec0[a + 9] == 0 {
            let runs = decode_runs(&rec0[a + u16le(rec0, a + 0x20) as usize..a + len]);
            let mft_bytes = u64le(rec0, a + 0x30);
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

fn parse_record(
    rec: &mut [u8],
    index: usize,
    cluster: u64,
    recs: &mut [Rec],
    names: &mut Vec<u16>,
) {
    if &rec[0..4] != b"FILE" || !apply_fixup(rec) {
        return;
    }
    let flags = u16le(rec, 0x16);
    if flags & 1 == 0 {
        return; // deleted / free record
    }
    // An extension record holds overflow attributes of its base record.
    let base = (u64le(rec, 0x20) & 0xFFFF_FFFF_FFFF) as usize;
    let target = if base != 0 { base } else { index };
    if target >= recs.len() {
        return;
    }
    if base == 0 {
        recs[target].flags |= IN_USE | if flags & 2 != 0 { IS_DIR } else { 0 };
    }

    let used = (u32le(rec, 0x18) as usize).min(rec.len());
    let mut a = u16le(rec, 0x14) as usize;
    while a + 16 <= used {
        let ty = u32le(rec, a);
        let len = u32le(rec, a + 4) as usize;
        if ty == ATTR_END || len < 16 || a + len > used {
            break;
        }
        let end = a + len;
        let non_resident = rec[a + 8] != 0;
        match ty {
            ATTR_STANDARD_INFORMATION if !non_resident => {
                let v = a + u16le(rec, a + 0x14) as usize;
                if v + 0x10 <= end {
                    recs[target].mtime = filetime_to_unix(u64le(rec, v + 0x08));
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
                let r = &mut recs[target];
                // Prefer the long Windows name over the 8.3 short name.
                let better =
                    r.namespace == NO_NAME || (r.namespace == NAMESPACE_DOS && ns != NAMESPACE_DOS);
                if better && v + 0x42 + n_len * 2 <= end {
                    r.parent = (u64le(rec, v) & 0xFFFF_FFFF_FFFF).min(NONE as u64 - 1) as u32;
                    r.name_start = names.len() as u32;
                    r.name_len = n_len as u16;
                    r.namespace = ns;
                    for i in 0..n_len {
                        names.push(u16le(rec, v + 0x42 + i * 2));
                    }
                }
            }
            ATTR_DATA => {
                let r = &mut recs[target];
                if !non_resident {
                    // Small file stored inside the MFT record itself.
                    r.logical += u32le(rec, a + 0x10) as u64;
                } else if len >= 0x40 {
                    // Size on disk = the clusters really allocated, summed over
                    // every piece of the stream. The header's "allocated size"
                    // can't be trusted for this: $BadClus:$Bad, for example,
                    // claims the whole volume but is one big sparse hole.
                    let runs_at = a + u16le(rec, a + 0x20) as usize;
                    if runs_at < end {
                        r.size += allocated_clusters(&rec[runs_at..end]) * cluster;
                    }
                    // Only the first piece of a stream carries its length.
                    if u64le(rec, a + 0x10) == 0 {
                        r.logical += u64le(rec, a + 0x30);
                    }
                }
            }
            _ => {}
        }
        a = end;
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
