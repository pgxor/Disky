//! Following an NTFS drive's change journal (the USN journal).
//!
//! NTFS logs every file created, changed, renamed or deleted. `Journal::open`
//! notes where the log is before a scan starts; `Journal::read` then returns
//! what changed since, so the tree can be kept current without rescanning
//! (`Tree::live_upsert` and `Tree::live_remove`). Changes made while the scan
//! was running are replayed too; applying them twice is harmless.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_DESCRIPTOR, FILE_STANDARD_INFO,
    FileBasicInfo, FileIdType, FileStandardInfo, GetFileInformationByHandleEx, OpenFileById,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0,
    USN_REASON_FILE_DELETE,
};

const FILE_READ_ATTRIBUTES: u32 = 0x80;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// The record number part of a file reference (the rest is a sequence number).
const RECORD_MASK: u64 = 0x0000_FFFF_FFFF_FFFF;
/// Records read per call at most, so one busy moment can't take much memory.
const MAX_RECORDS: usize = 100_000;

/// One file or folder that changed, in its final state.
#[derive(Debug, Clone)]
pub enum Change {
    /// Deleted (or no longer exists).
    Gone { record: u64 },
    /// Created, changed, renamed or moved.
    Upsert {
        record: u64,
        parent: u64,
        name: String,
        dir: bool,
        size: u64,
        logical: u64,
        mtime: u32,
    },
}

/// The latest record of a file in one read: (position, reason bits,
/// parent reference, name, attributes).
type Seen = (usize, u32, u64, String, u32);

pub struct Journal {
    volume: File,
    /// The root folder, to open files by their ID.
    root: File,
    id: u64,
    next: i64,
}

fn ioctl(h: HANDLE, code: u32, input: &[u8], output: &mut [u8]) -> io::Result<usize> {
    let mut got = 0u32;
    // SAFETY: the buffers are valid for their lengths.
    let ok = unsafe {
        DeviceIoControl(
            h,
            code,
            input.as_ptr().cast(),
            input.len() as u32,
            output.as_mut_ptr().cast(),
            output.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(got as usize)
    }
}

fn filetime_to_unix(ft: i64) -> u32 {
    ((ft.max(0) as u64) / 10_000_000)
        .saturating_sub(11_644_473_600)
        .min(u32::MAX as u64) as u32
}

impl Journal {
    /// Starts following drive `letter` from now. Fails if the drive has no
    /// active journal (it's not NTFS, or the journal is turned off).
    pub fn open(letter: char) -> io::Result<Journal> {
        let volume = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2 | 0x4)
            .open(format!(r"\\.\{letter}:"))?;
        let root = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2 | 0x4)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(format!(r"{letter}:\"))?;
        let mut out = [0u8; size_of::<USN_JOURNAL_DATA_V0>()];
        ioctl(
            volume.as_raw_handle() as HANDLE,
            FSCTL_QUERY_USN_JOURNAL,
            &[],
            &mut out,
        )?;
        // SAFETY: the buffer holds a USN_JOURNAL_DATA_V0.
        let data: USN_JOURNAL_DATA_V0 = unsafe { std::ptr::read_unaligned(out.as_ptr().cast()) };
        Ok(Journal {
            volume,
            root,
            id: data.UsnJournalID,
            next: data.NextUsn,
        })
    }

    /// Everything that changed since the last call (or since `open`). An
    /// error means the journal can't be followed any more (it was deleted,
    /// or changes were dropped from it before they were read): rescan.
    pub fn read(&mut self) -> io::Result<Vec<Change>> {
        // Latest state per record: (last position, reason bits, parent, name, attributes).
        let mut latest: HashMap<u64, Seen> = HashMap::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut seen = 0usize;
        loop {
            let req = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: self.next,
                ReasonMask: u32::MAX,
                // One record per file each time a program closes it, with
                // everything that happened while it was open.
                ReturnOnlyOnClose: 1,
                Timeout: 0,
                BytesToWaitFor: 0,
                UsnJournalID: self.id,
            };
            // SAFETY: a plain struct viewed as bytes.
            let input = unsafe {
                std::slice::from_raw_parts(
                    (&raw const req).cast::<u8>(),
                    size_of::<READ_USN_JOURNAL_DATA_V0>(),
                )
            };
            let got = ioctl(
                self.volume.as_raw_handle() as HANDLE,
                FSCTL_READ_USN_JOURNAL,
                input,
                &mut buf,
            )?;
            if got < 8 {
                break;
            }
            let next = i64::from_le_bytes(buf[..8].try_into().unwrap());
            let mut pos = 8;
            while pos + 60 <= got {
                let b = &buf[pos..got];
                let len = u32::from_le_bytes(b[0..4].try_into().unwrap()) as usize;
                if len < 60 || len > b.len() {
                    break;
                }
                let major = u16::from_le_bytes(b[4..6].try_into().unwrap());
                if major == 2 {
                    let frn = u64::from_le_bytes(b[8..16].try_into().unwrap());
                    let parent = u64::from_le_bytes(b[16..24].try_into().unwrap());
                    let reason = u32::from_le_bytes(b[40..44].try_into().unwrap());
                    let attrs = u32::from_le_bytes(b[52..56].try_into().unwrap());
                    let nlen = u16::from_le_bytes(b[56..58].try_into().unwrap()) as usize;
                    let noff = u16::from_le_bytes(b[58..60].try_into().unwrap()) as usize;
                    if noff + nlen <= len {
                        let units: Vec<u16> = b[noff..noff + nlen]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_le_bytes(*c))
                            .collect();
                        let name = String::from_utf16_lossy(&units);
                        seen += 1;
                        latest.insert(frn, (seen, reason, parent, name, attrs));
                    }
                }
                pos += len;
            }
            let done = next == self.next;
            self.next = next;
            if done || seen >= MAX_RECORDS {
                break;
            }
        }

        let mut order: Vec<(u64, Seen)> = latest.into_iter().collect();
        order.sort_unstable_by_key(|(_, v)| v.0);
        let mut out = Vec::with_capacity(order.len());
        for (frn, (_, reason, parent, name, attrs)) in order {
            let record = frn & RECORD_MASK;
            if reason & USN_REASON_FILE_DELETE != 0 {
                out.push(Change::Gone { record });
                continue;
            }
            let dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
            match self.stat(frn) {
                Some((size, logical, mtime)) => out.push(Change::Upsert {
                    record,
                    parent: parent & RECORD_MASK,
                    name,
                    dir,
                    size,
                    logical,
                    mtime,
                }),
                // Already gone again (or a newer file took its record).
                None => out.push(Change::Gone { record }),
            }
        }
        Ok(out)
    }

    /// Size on disk, length and last-write time of a file, by its ID.
    fn stat(&self, frn: u64) -> Option<(u64, u64, u32)> {
        let mut id = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: FileIdType,
            ..Default::default()
        };
        id.Anonymous.FileId = frn as i64;
        // SAFETY: valid descriptor and volume handle; the handle is closed below.
        let h = unsafe {
            OpenFileById(
                self.root.as_raw_handle() as HANDLE,
                &id,
                FILE_READ_ATTRIBUTES,
                0x1 | 0x2 | 0x4,
                std::ptr::null(),
                FILE_FLAG_BACKUP_SEMANTICS,
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_null() {
            return None;
        }
        let mut std_info = FILE_STANDARD_INFO::default();
        let mut basic = FILE_BASIC_INFO::default();
        // SAFETY: the out structs match the requested classes.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                h,
                FileStandardInfo,
                (&raw mut std_info).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            ) != 0
                && GetFileInformationByHandleEx(
                    h,
                    FileBasicInfo,
                    (&raw mut basic).cast(),
                    size_of::<FILE_BASIC_INFO>() as u32,
                ) != 0
        };
        // SAFETY: we opened it.
        unsafe { CloseHandle(h) };
        if !ok || std_info.DeletePending != 0 {
            return None;
        }
        Some((
            std_info.AllocationSize.max(0) as u64,
            std_info.EndOfFile.max(0) as u64,
            filetime_to_unix(basic.LastWriteTime),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs administrator rights, so it only reports when it can't run.
    #[test]
    fn sees_a_new_file() {
        let temp = std::env::temp_dir();
        let Some(letter) = temp.to_str().and_then(|s| s.chars().next()) else {
            return;
        };
        let Ok(mut j) = Journal::open(letter) else {
            eprintln!("skipped: no access to the change journal (not elevated?)");
            return;
        };
        let path = temp.join(format!("disky-usn-test-{}.bin", std::process::id()));
        std::fs::write(&path, vec![7u8; 10_000]).unwrap();
        let changes = j.read().unwrap();
        std::fs::remove_file(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(changes.iter().any(|c| matches!(c,
            Change::Upsert { name: n, logical: 10_000, dir: false, .. } if *n == name)));
        let gone = j.read().unwrap();
        assert!(gone.iter().any(|c| matches!(c, Change::Gone { .. })));
    }
}
