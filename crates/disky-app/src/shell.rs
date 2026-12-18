//! Small Windows shell actions for the right-click menu: opening an item,
//! its Properties window, and copying text.

use std::os::windows::process::CommandExt;

use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Shell::{SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW;

/// Clipboard format for UTF-16 text.
const CF_UNICODETEXT: u32 = 13;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// File Explorer, by its full path. A bare "explorer.exe" is looked for in
/// Disky's own folder first, and a program planted beside a portable
/// Disky.exe (in Downloads, say) would then run as administrator.
pub fn explorer() -> std::process::Command {
    let win = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    std::process::Command::new(std::path::PathBuf::from(win).join("explorer.exe"))
}

/// Opens a file with its usual program, or a folder in File Explorer.
/// It goes through Explorer, so the program runs with the user's normal
/// rights, not Disky's administrator rights.
pub fn open(path: &str) {
    let _ = explorer().raw_arg(format!("\"{path}\"")).spawn();
}

/// Shows Windows' Properties window for `path`.
pub fn properties(path: &str) {
    let verb = wide("properties");
    let file = wide(path);
    unsafe {
        // The shell needs COM on this thread; a second call is harmless.
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_INVOKEIDLIST;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.nShow = SW_SHOW;
        ShellExecuteExW(&mut info);
    }
}

/// Puts `text` on the clipboard. Returns whether it worked.
pub fn copy(text: &str) -> bool {
    let data: Vec<u16> = wide(text);
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let bytes = data.len() * 2;
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !mem.is_null() {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                GlobalUnlock(mem);
                // The clipboard owns the memory from here on.
                ok = !SetClipboardData(CF_UNICODETEXT, mem).is_null();
            }
        }
        CloseClipboard();
        ok
    }
}
