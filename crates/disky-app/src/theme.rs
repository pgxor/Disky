//! Light and dark mode: the `Theme` colours in app.slint, the standard
//! widgets' palette, and the window's title bar.

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::EnumThreadWindows;
use windows_sys::core::BOOL;

use crate::AppWindow;

/// DWMWA_USE_IMMERSIVE_DARK_MODE (Windows 10 20H1 and later).
const DARK_TITLE_BAR: u32 = 20;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Whether Windows' "app mode" is dark.
pub fn windows_is_dark() -> bool {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut value = 1u32;
    let mut size = 4u32;
    // SAFETY: valid strings and a 4-byte output buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    r == 0 && value == 0
}

/// The Settings choice (0 light, 1 dark, 2 like Windows) as dark or not.
pub fn is_dark(choice: i32) -> bool {
    match choice {
        0 => false,
        1 => true,
        _ => windows_is_dark(),
    }
}

/// Switches the colours if they differ from `choice`.
pub fn apply(ui: &AppWindow, choice: i32) {
    let dark = is_dark(choice);
    if ui.get_dark() != dark {
        ui.set_dark(dark);
        title_bar(dark);
    }
}

/// Makes the title bars of this thread's windows dark or light.
pub fn title_bar(dark: bool) {
    unsafe extern "system" fn each(hwnd: HWND, dark: LPARAM) -> BOOL {
        let value: BOOL = dark as BOOL;
        // SAFETY: a window of this thread and a 4-byte value.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DARK_TITLE_BAR,
                (&raw const value).cast(),
                size_of::<BOOL>() as u32,
            )
        };
        1
    }
    // SAFETY: the callback only uses its arguments.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), dark as LPARAM) };
}
