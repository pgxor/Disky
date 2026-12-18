//! Deleting a file or empty folder only if it is exactly where Disky found it.
//!
//! Disky runs as administrator, and cleans folders that programs without
//! administrator rights can write to (`%TEMP%`, caches). Between finding a
//! file and deleting it, such a program could swap a folder on the way for a
//! junction to, say, `C:\Windows\System32`; a delete by path would follow it.
//! So the item is opened first, without following a link in its own place,
//! and Windows is asked where the opened item really is. Only if that is the
//! expected path is it deleted, through the same handle, so nothing can be
//! swapped in between.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, DELETE, FILE_ATTRIBUTE_READONLY, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES, FileBasicInfo,
    FileDispositionInfo, FileDispositionInfoEx, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW, OPEN_EXISTING, SetFileInformationByHandle,
};

/// Read, write and delete sharing: don't get in other programs' way.
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;

/// `p` without the `\\?\` prefix, lower case, for comparing.
fn plain(p: &str) -> String {
    p.strip_prefix(r"\\?\").unwrap_or(p).to_lowercase()
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle this module opened.
        unsafe { CloseHandle(self.0) };
    }
}

/// Where Windows says the opened item is.
fn final_path(h: HANDLE) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: the buffer is valid for its length.
        let n =
            unsafe { GetFinalPathNameByHandleW(h, buf.as_mut_ptr(), buf.len() as u32, 0) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            return Some(String::from_utf16_lossy(&buf[..n]));
        }
        // Too small: `n` is the size needed.
        buf.resize(n + 1, 0);
    }
}

fn set<T>(h: HANDLE, class: i32, info: &T) -> bool {
    // SAFETY: `info` is the struct for `class`, valid for its size.
    unsafe {
        SetFileInformationByHandle(h, class, (info as *const T).cast(), size_of::<T>() as u32) != 0
    }
}

/// Deletes the file, or the folder if it's empty, at `path`, only if it is
/// really there and not reached through a link. Returns whether it went.
pub fn delete_exact(path: &Path) -> bool {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a valid, NUL-terminated path.
    let h = unsafe {
        CreateFileW(
            wide.as_ptr(),
            DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
            SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            // A link in the item's own place is opened, not followed;
            // folders need backup semantics to be opened at all.
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return false;
    }
    let h = Handle(h);
    // A folder on the way was swapped for a link: refuse.
    match final_path(h.0) {
        Some(real) if plain(&real) == plain(&path.to_string_lossy()) => {}
        _ => return false,
    }
    // Windows 10 1809 and later: delete now, read-only or not.
    let ex = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    };
    if set(h.0, FileDispositionInfoEx, &ex) {
        return true;
    }
    // Older Windows: clear read-only on this same handle, then delete on close.
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: the out struct matches the class.
    let got = unsafe {
        GetFileInformationByHandleEx(
            h.0,
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ) != 0
    };
    if got && basic.FileAttributes & FILE_ATTRIBUTE_READONLY != 0 {
        basic.FileAttributes &= !FILE_ATTRIBUTE_READONLY;
        // Zero times mean "leave unchanged".
        basic.CreationTime = 0;
        basic.LastAccessTime = 0;
        basic.LastWriteTime = 0;
        basic.ChangeTime = 0;
        set(h.0, FileBasicInfo, &basic);
    }
    set(
        h.0,
        FileDispositionInfo,
        &FILE_DISPOSITION_INFO { DeleteFile: 1 },
    )
}

/// Whether `path` still leads where the scan saw it. Scanned paths never go
/// through links, so if the folder holding it now really lives elsewhere, a
/// folder on the way was swapped for a junction since: Disky, running as
/// administrator, must not delete what that points at. (The item itself may
/// be a link; deleting a link removes only the link.)
pub fn same_place(path: &str) -> bool {
    let p = Path::new(path.trim_end_matches('\\'));
    let Some(parent) = p.parent() else {
        return false;
    };
    let Ok(real) = std::fs::canonicalize(parent) else {
        return false;
    };
    let real = real.to_string_lossy();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    let want = parent.to_string_lossy();
    real.trim_end_matches('\\').to_lowercase() == want.trim_end_matches('\\').to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sees_a_folder_swapped_for_a_junction() {
        let root = std::env::temp_dir().join(format!("disky-trash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("f.txt"), "x").unwrap();
        std::fs::write(b.join("f.txt"), "x").unwrap();
        let f = a.join("f.txt").to_string_lossy().into_owned();
        assert!(same_place(&f));
        std::fs::remove_dir_all(&a).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&a)
            .arg(&b)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            assert!(!same_place(&f));
            // The junction itself is fine to delete.
            assert!(same_place(&a.to_string_lossy()));
        }
        std::fs::remove_dir(&a).ok();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn deletes_files_and_empty_folders_but_not_through_a_junction() {
        let root = std::env::temp_dir().join(format!("disky-safedel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let real = root.join("real");
        let victim = root.join("victim");
        fs::create_dir_all(&real).unwrap();
        fs::create_dir_all(&victim).unwrap();
        fs::write(real.join("a.tmp"), "a").unwrap();
        fs::write(victim.join("a.tmp"), "keep me").unwrap();

        // Read-only files go too.
        let ro = real.join("ro.tmp");
        fs::write(&ro, "r").unwrap();
        let mut p = fs::metadata(&ro).unwrap().permissions();
        p.set_readonly(true);
        fs::set_permissions(&ro, p).unwrap();
        assert!(delete_exact(&ro));
        assert!(!ro.exists());

        // A full folder stays; an empty one goes.
        assert!(!delete_exact(&real));
        assert!(delete_exact(&real.join("a.tmp")));
        assert!(delete_exact(&real));
        assert!(!real.exists());

        // Now "real" is a junction to "victim": a delete of real\a.tmp
        // would reach victim\a.tmp by path, and must be refused.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&real)
            .arg(&victim)
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            assert!(!delete_exact(&real.join("a.tmp")));
            assert_eq!(fs::read_to_string(victim.join("a.tmp")).unwrap(), "keep me");
            // The junction itself can go; what it points to stays.
            assert!(delete_exact(&real));
            assert!(victim.join("a.tmp").exists());
        } else {
            eprintln!("skipped the junction part: mklink /J failed");
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
