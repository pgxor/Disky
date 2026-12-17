//! A read-only, memory-mapped temporary file.
//!
//! The file is opened with FILE_FLAG_DELETE_ON_CLOSE, so Windows deletes it
//! as soon as Disky closes it, including when the process crashes.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY,
    UnmapViewOfFile,
};

const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;

pub struct MappedFile {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    mapping: HANDLE,
    /// (offset, length) of each part, in bytes.
    parts: Vec<(usize, usize)>,
    _file: File,
}

// The view is read-only and lives as long as this value.
unsafe impl Send for MappedFile {}
unsafe impl Sync for MappedFile {}

impl MappedFile {
    /// Writes `parts` one after another (each starting on an 8-byte boundary)
    /// to a new temporary file and maps it.
    pub fn create(parts: &[&[u8]], dir: Option<&std::path::Path>) -> io::Result<Self> {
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
            for p in parts {
                let pad = pos.next_multiple_of(8) - pos;
                w.write_all(&[0u8; 8][..pad])?;
                pos += pad;
                offsets.push((pos, p.len()));
                w.write_all(p)?;
                pos += p.len();
            }
            w.flush()?;
        }
        if pos == 0 {
            return Err(io::Error::other("nothing to map"));
        }

        let handle = file.as_raw_handle() as HANDLE;
        let mapping = unsafe {
            CreateFileMappingW(
                handle,
                std::ptr::null(),
                PAGE_READONLY,
                0,
                0,
                std::ptr::null(),
            )
        };
        if mapping.is_null() {
            return Err(io::Error::last_os_error());
        }
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0) };
        if view.Value.is_null() {
            let e = io::Error::last_os_error();
            unsafe { CloseHandle(mapping) };
            return Err(e);
        }
        Ok(MappedFile {
            view,
            mapping,
            parts: offsets,
            _file: file,
        })
    }

    pub fn part(&self, i: usize) -> &[u8] {
        let (off, len) = self.parts[i];
        unsafe { std::slice::from_raw_parts(self.view.Value.cast::<u8>().add(off), len) }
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
