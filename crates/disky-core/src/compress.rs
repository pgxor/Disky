//! Compressing files in place with Windows' own file compression (WOF, the
//! kind `compact /exe` and CompactOS use): files keep their names, sizes
//! and contents, read back transparently, and take less space on disk.
//! Good for folders that are mostly read: programs, games, old projects.
//! Windows undoes it by itself for a file that a program writes to.
//!
//! Each file is opened, checked to be really where it was expected (like
//! `safedel`: no link on the way), and compressed through that handle.
//! A file that doesn't get smaller is left uncompressed.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_SPARSE_FILE, FILE_BASIC_INFO, FILE_COMPRESSION_INFO, FILE_READ_ATTRIBUTES,
    FILE_READ_DATA, FILE_STANDARD_INFO, FILE_WRITE_ATTRIBUTES, FileBasicInfo, FileCompressionInfo,
    FileStandardInfo, GetFileInformationByHandleEx, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    FILE_PROVIDER_EXTERNAL_INFO_V1, FSCTL_DELETE_EXTERNAL_BACKING, FSCTL_GET_EXTERNAL_BACKING,
    FSCTL_SET_EXTERNAL_BACKING, WOF_EXTERNAL_INFO,
};

/// Compression strength, fastest first. LZX packs best and is slowest to
/// compress; reading back is fast for all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Xpress4k,
    Xpress8k,
    Xpress16k,
    Lzx,
}

impl Algorithm {
    pub fn from_index(i: i32) -> Self {
        match i {
            0 => Self::Xpress4k,
            1 => Self::Xpress8k,
            2 => Self::Xpress16k,
            _ => Self::Lzx,
        }
    }

    fn code(self) -> u32 {
        // FILE_PROVIDER_COMPRESSION_*.
        match self {
            Self::Xpress4k => 0,
            Self::Lzx => 1,
            Self::Xpress8k => 2,
            Self::Xpress16k => 3,
        }
    }
}

/// Files this small can't get smaller on disk (a cluster is 4 KB).
const MIN_LEN: u64 = 8 * 1024;
/// Already compressed: compressing again only costs time.
const PACKED: &[&str] = &[
    "7z", "aac", "avi", "avif", "br", "bz2", "cab", "flac", "gif", "gz", "heic", "jpeg", "jpg",
    "jxl", "lz", "lz4", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "msi", "msu", "ogg", "opus",
    "png", "rar", "tgz", "webm", "webp", "wim", "esd", "xz", "zip", "zst", "vhdx", "iso",
];

/// The outcome for one file, or a whole run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub files: u64,
    /// Size on disk before and after, of the files changed.
    pub before: u64,
    pub after: u64,
    /// Skipped: in use, too small, already compressed, or moved.
    pub skipped: u64,
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle this module opened.
        unsafe { CloseHandle(self.0) };
    }
}

/// Size on disk of the open file `h`: the compressed size for compressed
/// and sparse files (what Explorer calls "Size on disk"), otherwise the
/// space allocated.
pub(crate) fn disk_size(h: HANDLE) -> Option<u64> {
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
    if !ok {
        return None;
    }
    let special =
        FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_REPARSE_POINT;
    if basic.FileAttributes & special != 0 {
        let mut c = FILE_COMPRESSION_INFO::default();
        // SAFETY: as above.
        let got = unsafe {
            GetFileInformationByHandleEx(
                h,
                FileCompressionInfo,
                (&raw mut c).cast(),
                size_of::<FILE_COMPRESSION_INFO>() as u32,
            ) != 0
        };
        if got {
            // Never more than the allocation, rounded up to whole clusters.
            let alloc = std_info.AllocationSize.max(0) as u64;
            let packed = c.CompressedFileSize.max(0) as u64;
            return Some(if alloc > 0 { packed.min(alloc) } else { packed });
        }
    }
    Some(std_info.AllocationSize.max(0) as u64)
}

fn open(path: &Path) -> Option<Handle> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a valid, NUL-terminated path. Read sharing only: nobody
    // writes to the file while it's being compressed. Opened normally:
    // with FILE_FLAG_OPEN_REPARSE_POINT the compression layer steps aside,
    // and a compressed file looks plain. A link followed on the way is
    // still caught below, as the file then really lies somewhere else.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            // No write access: opening a compressed file for writing makes
            // Windows uncompress it on the spot.
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
            0x1,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return None;
    }
    let h = Handle(h);
    crate::safedel::is_at(h.0, path).then_some(h)
}

fn ioctl(h: HANDLE, code: u32, input: &[u8]) -> bool {
    let mut got = 0u32;
    // SAFETY: the input buffer is valid for its length; no output.
    unsafe {
        DeviceIoControl(
            h,
            code,
            input.as_ptr().cast(),
            input.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut got,
            std::ptr::null_mut(),
        ) != 0
    }
}

/// Whether the file is already compressed this way (Windows hides that
/// from its attributes).
fn is_wof(h: HANDLE) -> bool {
    let mut out = [0u8; 64];
    let mut got = 0u32;
    // SAFETY: the output buffer is valid for its length.
    unsafe {
        DeviceIoControl(
            h,
            FSCTL_GET_EXTERNAL_BACKING,
            std::ptr::null(),
            0,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        ) != 0
    }
}

/// Compresses one file (`len` is its length, from the scan). Returns the
/// outcome for it: changed, or skipped.
pub fn compress_file(path: &Path, len: u64, algo: Algorithm) -> Outcome {
    let skip = Outcome {
        skipped: 1,
        ..Default::default()
    };
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    if len < MIN_LEN || ext.is_some_and(|e| PACKED.contains(&e.as_str())) {
        return skip;
    }
    let Some(h) = open(path) else { return skip };
    let Some(before) = disk_size(h.0) else {
        return skip;
    };
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: the out struct matches the class.
    unsafe {
        GetFileInformationByHandleEx(
            h.0,
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    // Already compressed (either kind), sparse, or a link: leave it.
    if basic.FileAttributes
        & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_REPARSE_POINT)
        != 0
        || is_wof(h.0)
    {
        return skip;
    }
    let wof = WOF_EXTERNAL_INFO {
        Version: 1,
        Provider: 2, // WOF_PROVIDER_FILE
    };
    let file = FILE_PROVIDER_EXTERNAL_INFO_V1 {
        Version: 1,
        Algorithm: algo.code(),
        Flags: 0,
    };
    let mut input = Vec::with_capacity(20);
    for v in [
        wof.Version,
        wof.Provider,
        file.Version,
        file.Algorithm,
        file.Flags,
    ] {
        input.extend_from_slice(&v.to_le_bytes());
    }
    if !ioctl(h.0, FSCTL_SET_EXTERNAL_BACKING, &input) {
        return skip;
    }
    let after = disk_size(h.0).unwrap_or(before);
    if after >= before {
        // Nothing gained: keep it plain, so reading it costs nothing extra.
        ioctl(h.0, FSCTL_DELETE_EXTERNAL_BACKING, &[]);
        return skip;
    }
    Outcome {
        files: 1,
        before,
        after,
        skipped: 0,
    }
}

/// Undoes `compress_file`: the file is stored plainly again.
pub fn uncompress_file(path: &Path) -> Outcome {
    let skip = Outcome {
        skipped: 1,
        ..Default::default()
    };
    let Some(h) = open(path) else { return skip };
    let Some(before) = disk_size(h.0) else {
        return skip;
    };
    if !ioctl(h.0, FSCTL_DELETE_EXTERNAL_BACKING, &[]) {
        return skip;
    }
    Outcome {
        files: 1,
        before,
        after: disk_size(h.0).unwrap_or(before),
        skipped: 0,
    }
}

/// Compresses (or uncompresses) every `(id, path, length)` in parallel,
/// calling `done(id, new size on disk)` for each file changed. Stops early
/// when `cancel` is set. `progress` counts files handled so far.
pub fn run(
    files: &[(u32, std::path::PathBuf, u64)],
    algo: Option<Algorithm>,
    cancel: &AtomicBool,
    progress: &AtomicU64,
    done: &(dyn Fn(u32, u64) + Sync),
) -> Outcome {
    let total = std::sync::Mutex::new(Outcome::default());
    files.par_iter().for_each(|(id, path, len)| {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let o = match algo {
            Some(a) => compress_file(path, *len, a),
            None => uncompress_file(path),
        };
        if o.files > 0 {
            done(*id, o.after);
        }
        progress.fetch_add(1, Ordering::Relaxed);
        let mut t = total.lock().unwrap();
        t.files += o.files;
        t.before += o.before;
        t.after += o.after;
        t.skipped += o.skipped;
    });
    total.into_inner().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compresses_and_uncompresses_in_place() {
        let dir = std::env::temp_dir().join(format!("disky-compress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Very compressible: 1 MB of repeating text.
        let text: Vec<u8> = b"Disky compresses this line again and again. "
            .iter()
            .copied()
            .cycle()
            .take(1 << 20)
            .collect();
        let f = dir.join("big.txt");
        std::fs::write(&f, &text).unwrap();
        let tiny = dir.join("tiny.txt");
        std::fs::write(&tiny, b"small").unwrap();

        let o = compress_file(&f, text.len() as u64, Algorithm::Xpress4k);
        if o.files == 0 {
            // WOF needs NTFS and the wof driver; some test machines lack it.
            eprintln!("skipped: compression not available here");
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        assert!(o.after < o.before / 4, "{o:?}");
        // Same contents, same length.
        assert_eq!(std::fs::read(&f).unwrap(), text);
        // Too small to bother; compressed again is skipped.
        assert_eq!(compress_file(&tiny, 5, Algorithm::Lzx).skipped, 1);
        assert_eq!(
            compress_file(&f, text.len() as u64, Algorithm::Lzx).skipped,
            1
        );

        let back = uncompress_file(&f);
        assert_eq!(back.files, 1);
        assert!(back.after > back.before);
        assert_eq!(std::fs::read(&f).unwrap(), text);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
