//! Moving files to the Recycle Bin, the only place Disky changes the disk.

use std::path::Path;

use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, SHFILEOPSTRUCTW,
    SHFileOperationW,
};

/// Moves `paths` to the Recycle Bin with Windows' own progress window.
/// Disky has already asked the user, so Windows doesn't ask again, except
/// when a file is too big for the Recycle Bin and would be deleted for good.
/// Returns, for each path, whether it was moved. A path that no longer
/// exists is left out (Windows cancels the whole batch if one is missing)
/// and reported as not moved.
/// With `permanent` the files are deleted for good instead (Settings >
/// Files & deleting > Delete permanently).
pub fn remove(paths: &[String], permanent: bool) -> Vec<bool> {
    let existing: Vec<&String> = paths
        .iter()
        .filter(|p| Path::new(p).exists() && disky_core::safedel::same_place(p))
        .collect();
    if existing.is_empty() {
        return vec![false; paths.len()];
    }
    // A list of paths, each ending in a NUL, with one more NUL at the end.
    let mut from: Vec<u16> = Vec::new();
    for p in &existing {
        from.extend(p.encode_utf16());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: if permanent {
            FOF_NOCONFIRMATION as u16
        } else {
            (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING) as u16
        },
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    unsafe { SHFileOperationW(&mut op) };
    // The return code doesn't say which files failed, so look.
    paths
        .iter()
        .map(|p| existing.contains(&p) && !Path::new(p).exists())
        .collect()
}
