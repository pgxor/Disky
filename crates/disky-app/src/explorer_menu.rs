//! "Analyze with Disky" in File Explorer's right-click menu, for the portable
//! exe. The installer adds the same entries itself (installer/disky.iss);
//! this writes them for the current user only, under HKCU\Software\Classes.

use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};

/// The places the entry appears: on a folder, inside a folder's empty space,
/// and on a drive.
const KEYS: [&str; 3] = [
    r"Software\Classes\Directory\shell\Disky",
    r"Software\Classes\Directory\Background\shell\Disky",
    r"Software\Classes\Drive\shell\Disky",
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn set(key: &str, name: Option<&str>, value: &str) -> bool {
    let key = wide(key);
    let name = name.map(wide);
    let value = wide(value);
    // SAFETY: all strings are NUL-terminated and outlive the call.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        ) == 0
    }
}

/// The command the menu entry runs now, if Disky's entry is there.
fn command() -> Option<String> {
    let key = wide(&format!(r"{}\command", KEYS[0]));
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `len` bytes.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (r == 0).then(|| {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    })
}

/// Whether this user has the entry, pointing at this copy of Disky.
pub fn is_added() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    command().is_some_and(|c| {
        c.to_lowercase()
            .contains(&exe.to_string_lossy().to_lowercase())
    })
}

/// Adds the entry for this copy of Disky.
pub fn add() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.to_string_lossy();
    KEYS.iter().all(|k| {
        set(k, None, "Analyze with Disky")
            && set(k, Some("Icon"), &format!("\"{exe}\",0"))
            && set(&format!(r"{k}\command"), None, &format!("\"{exe}\" \"%V\""))
    })
}

/// Removes the entry from this user's menu.
pub fn remove() {
    for k in KEYS {
        let k = wide(k);
        // SAFETY: a NUL-terminated key name.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
    }
}
