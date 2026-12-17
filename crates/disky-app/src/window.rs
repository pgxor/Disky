//! Where the window opens: Windows places new windows at a default spot and
//! keeps the size Disky asks for, even when that's bigger than the screen
//! (1440 x 900 at 150% scaling is 2160 x 1350 pixels). This shrinks the
//! window to fit the screen it opened on and centres it there.

use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GW_OWNER, GetWindow, GetWindowRect, IsWindowVisible, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos,
};
use windows_sys::core::BOOL;

/// Share of the screen's free area the window may take at most.
const MAX_SHARE: f32 = 0.92;

/// This thread's visible main window.
fn main_window() -> Option<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
        // SAFETY: plain queries on a window of this thread; `out` points to
        // the HWND below.
        unsafe {
            if IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
                *(out as *mut HWND) = hwnd;
                return 0;
            }
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    // SAFETY: the callback writes only to `found`, which outlives the call.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), (&raw mut found) as LPARAM) };
    (!found.is_null()).then_some(found)
}

/// Shrinks the window to fit its screen if needed, and centres it there.
/// Returns false if the window doesn't exist yet.
pub fn fit_and_center() -> bool {
    let Some(hwnd) = main_window() else {
        return false;
    };
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        rcMonitor: r,
        rcWork: r,
        dwFlags: 0,
    };
    // SAFETY: valid window and out structs.
    let ok = unsafe {
        GetWindowRect(hwnd, &mut r) != 0
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) != 0
    };
    if !ok {
        return true;
    }
    let work = info.rcWork;
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    let w = (r.right - r.left).min((ww as f32 * MAX_SHARE) as i32);
    let h = (r.bottom - r.top).min((wh as f32 * MAX_SHARE) as i32);
    let x = work.left + (ww - w) / 2;
    let y = work.top + (wh - h) / 2;
    // SAFETY: plain call on our own window.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    true
}
