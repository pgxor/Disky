//! Applying settings that must be in place before the window opens. The
//! settings themselves live in `disky_core::settings`.

pub use disky_core::settings::*;

/// Things that must happen before the window opens: size units, interface
/// scale and the worker thread count.
pub fn before_window(s: &Settings) {
    disky_core::units::set_size_style(s.size_units as u8);
    if s.ui_scale != 100 {
        // SAFETY: plain call; returns the system DPI.
        let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() }.max(96);
        let factor = dpi as f32 / 96.0 * s.ui_scale as f32 / 100.0;
        // SAFETY: nothing else is running yet, so no thread reads the environment.
        unsafe { std::env::set_var("SLINT_SCALE_FACTOR", format!("{factor:.3}")) };
    }
    if s.threads > 0 {
        let _ = rayon::ThreadPoolBuilder::new()
            .num_threads(s.threads as usize)
            .build_global();
    }
}
