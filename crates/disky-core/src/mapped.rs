//! A memory-mapped temporary file, mapped copy-on-write.
//!
//! The file is opened with FILE_FLAG_DELETE_ON_CLOSE, so Windows deletes it
//! as soon as Disky closes it, including when the process crashes.
//!
//! Reading costs no private memory: the pages belong to the Windows file
//! cache. Writing to a page (live updates from the change journal) gives
//! the process its own private copy of that one 4 KB page; the file on
//! disk never changes.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_COPY, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_WRITECOPY,
    UnmapViewOfFile,
};

const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;

pub struct MappedFile {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    mapping: HANDLE,
    /// (offset, length with spare room) of each part, in bytes.
    parts: Vec<(usize, usize)>,
    _file: File,
}

// The view lives as long as this value, and is only written through `&mut self`.
unsafe impl Send for MappedFile {}
unsafe impl Sync for MappedFile {}

impl MappedFile {
    /// Writes `parts` one after another (each starting on an 8-byte boundary)
    /// to a new temporary file and maps it. Each part is `(data, spare, fill)`:
    /// `spare` more bytes of `fill` follow the data, room to grow into.
    pub fn create(parts: &[(&[u8], usize, u8)], dir: Option<&std::path::Path>) -> io::Result<Self> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let dir = dir.map_or_else(std::env::temp_dir, std::path::Path::to_path_buf);
        let path = dir.join(format!(
            "disky-{}-{}.tree",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0x1 | 0x4) // read | delete
            .attributes(FILE_ATTRIBUTE_TEMPORARY)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&path)?;

        let mut offsets = Vec::with_capacity(parts.len());
        let mut pos = 0usize;
        {
            let mut w = io::BufWriter::with_capacity(1 << 20, &mut file);
            for &(p, spare, fill) in parts {
                let pad = pos.next_multiple_of(8) - pos;
                w.write_all(&[0u8; 8][..pad])?;
                pos += pad;
                offsets.push((pos, p.len() + spare));
                w.write_all(p)?;
                let block = [fill; 4096];
                let mut left = spare;
                while left > 0 {
                    let n = left.min(block.len());
                    w.write_all(&block[..n])?;
                    left -= n;
                }
                pos += p.len() + spare;
            }
            w.flush()?;
        }
        if pos == 0 {
            return Err(io::Error::other("nothing to map"));
        }
        Self::map(file, offsets)
    }

    /// Maps `file` copy-on-write; `parts` are (offset, length) inside it,
    /// each 8-byte aligned and within the file (checked).
    pub fn map(file: File, parts: Vec<(usize, usize)>) -> io::Result<Self> {
        let len = file.metadata()?.len() as usize;
        if len == 0
            || parts
                .iter()
                .any(|&(off, n)| off % 8 != 0 || off.checked_add(n).is_none_or(|end| end > len))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "parts outside the file",
            ));
        }
        let handle = file.as_raw_handle() as HANDLE;
        let mapping = unsafe {
            CreateFileMappingW(
                handle,
                std::ptr::null(),
                PAGE_WRITECOPY,
                0,
                0,
                std::ptr::null(),
            )
        };
        if mapping.is_null() {
            return Err(io::Error::last_os_error());
        }
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_COPY, 0, 0, 0) };
        if view.Value.is_null() {
            let e = io::Error::last_os_error();
            unsafe { CloseHandle(mapping) };
            return Err(e);
        }
        Ok(MappedFile {
            view,
            mapping,
            parts,
            _file: file,
        })
    }

    /// Part `i`, spare room included.
    pub fn part(&self, i: usize) -> &[u8] {
        let (off, len) = self.parts[i];
        unsafe { std::slice::from_raw_parts(self.view.Value.cast::<u8>().add(off), len) }
    }

    /// Part `i` for writing. Only the pages written to become private memory.
    pub fn part_mut(&mut self, i: usize) -> &mut [u8] {
        let (off, len) = self.parts[i];
        unsafe { std::slice::from_raw_parts_mut(self.view.Value.cast::<u8>().add(off), len) }
    }
}

impl Drop for MappedFile {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.mapping);
        }
        // `_file` closes next, and Windows deletes the file.
    }
}
