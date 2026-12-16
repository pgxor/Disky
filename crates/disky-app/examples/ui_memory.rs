//! Measures the UI's own memory: opens the Disky window with no scan data,
//! then closes itself after a few seconds. Pick the renderer with the
//! SLINT_BACKEND environment variable (winit-femtovg, winit-software).
//! Examples don't get the administrator manifest, so this runs unelevated.

slint::include_modules!();

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;
    ui.set_status_left("Memory test".into());
    let w = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_secs(6), move || {
        if let Some(ui) = w.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    });
    ui.run()
}
