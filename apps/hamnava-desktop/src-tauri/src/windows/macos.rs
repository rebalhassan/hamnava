//! What macOS needs beyond Tauri's window builder: the app's activation
//! policy, and overlays that show on every Space and over fullscreen apps.

/// Sets the app-wide window behaviour. Call before the first window is built.
///
/// As an accessory app Hamnava has no Dock icon and no menu bar.
pub fn configure_app(app: &tauri::AppHandle) {
    if let Err(err) = app.set_activation_policy(tauri::ActivationPolicy::Accessory) {
        tracing::warn!(%err, "could not make Hamnava an accessory app");
    }
}

/// Sets the overlay behaviour of one freshly built window.
pub fn configure_overlay(window: &tauri::WebviewWindow) {
    if let Err(err) = window.set_visible_on_all_workspaces(true) {
        tracing::warn!(%err, window = window.label(), "could not show the overlay on every Space");
    }
    // What tao does not do: above the menu bar, over fullscreen apps, and still
    // there when a click on the wallpaper shows the desktop. The agents
    // window is built off the main thread, where AppKit cannot be called.
    let joined = window.run_on_main_thread(|| {
        let _ = hamnava_platform_macos::overlay::keep_overlays_on_top();
    });
    if let Err(err) = joined {
        tracing::warn!(%err, window = window.label(), "could not show the overlay over fullscreen apps");
    }
    // Only ever raised: the permission notch stays protected even when
    // HAMNAVA_NO_CAPTURE_EXCLUDE turns protection off for the others.
    if super::capture_protected() {
        if let Err(err) = window.set_content_protected(true) {
            tracing::warn!(%err, window = window.label(), "could not hide the overlay from capture");
        }
    }
}
