//! Lists the computer's drives with their size, free space and file system.

use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDiskFreeSpaceW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

#[derive(Clone, Debug)]
pub struct Volume {
    pub letter: char,
    pub label: String,
    /// "NTFS", "exFAT", "FAT32", "ReFS"…
    pub fs: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
    /// Allocation unit size in bytes.
    pub cluster: u64,
}

impl Volume {
    pub fn root(&self) -> String {
        format!("{}:\\", self.letter)
    }

    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    /// "Windows (C:)", or "Local Disk (C:)" when it has no label.
    pub fn title(&self) -> String {
        let label = if !self.label.is_empty() {
            self.label.as_str()
        } else if self.removable {
            "USB Drive"
        } else {
            "Local Disk"
        };
        format!("{label} ({}:)", self.letter)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Fixed and removable drives that have media in them.
pub fn list() -> Vec<Volume> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = wide(&format!("{letter}:\\"));
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        let mut label = [0u16; 261];
        let mut fs = [0u16; 261];
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                label.as_mut_ptr(),
                label.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                fs.len() as u32,
            )
        };
        if ok == 0 {
            continue; // e.g. a card reader with no card
        }
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) };
        let (mut spc, mut bps, mut fc, mut tc) = (0u32, 0u32, 0u32, 0u32);
        unsafe { GetDiskFreeSpaceW(root.as_ptr(), &mut spc, &mut bps, &mut fc, &mut tc) };
        out.push(Volume {
            letter,
            label: from_wide(&label),
            fs: from_wide(&fs),
            total,
            free,
            removable: kind == DRIVE_REMOVABLE,
            cluster: (spc as u64 * bps as u64).max(512),
        });
    }
    out
}
