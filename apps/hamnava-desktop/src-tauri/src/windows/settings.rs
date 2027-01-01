//! Settings window: created once at startup and minimized (never hidden or
//! destroyed) on close, so it stays in the taskbar as the app's entry point
//! now that the pet has no tool icons, and keeps any in-progress form state.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

/// Returns the existing `settings` window, showing and focusing it, or
/// creates it if this is the first call.
///
/// # Errors
///
/// Returns a `tauri::Error` if window creation fails.
pub fn get_or_create_settings_window(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    get_window(app, "index.html", true)
}

/// Builds the window at startup, hidden when the welcome comes first.
///
/// # Errors
///
/// Returns a `tauri::Error` if window creation fails.
pub fn create_settings_window(app: &AppHandle, visible: bool) -> tauri::Result<()> {
    get_window(app, "index.html", visible).map(drop)
}

/// Puts the window in the taskbar without taking the focus from another app.
/// Does nothing if it is already on screen.
///
/// # Errors
///
/// Returns a `tauri::Error` if the window can't be changed.
pub fn show_in_taskbar(app: &AppHandle) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window("settings") else {
        return Ok(());
    };
    if !window.is_visible()? {
        window.minimize()?;
        // Minimizing a hidden window does not show it everywhere.
        if !window.is_visible()? {
            window.show()?;
            window.minimize()?;
        }
    }
    crate::speech::publish_window_visibility(window);
    Ok(())
}

/// Opens Voice settings with a durable initial section, even before JS listeners mount.
///
/// # Errors
/// Returns an error if creating, showing or focusing the window fails.
pub fn get_or_create_voice_settings_window(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    get_window(app, "index.html#voice", true)
}

/// Opens the merged window on its Memory tab, even before JS listeners mount.
///
/// # Errors
/// Returns an error if creating, showing or focusing the window fails.
pub fn get_or_create_memory_window(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    get_window(app, "index.html#memory", true)
}

fn get_window(app: &AppHandle, path: &str, visible: bool) -> tauri::Result<tauri::WebviewWindow> {
    if let Some(window) = app.get_webview_window("settings") {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
        crate::speech::publish_window_visibility(window.clone());
        if let Some((_, section)) = path.split_once('#') {
            window.eval(format!("window.location.hash = '{section}'"))?;
        }
        return Ok(window);
    }

    let window = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(path.into()))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava")
        .inner_size(860.0, 620.0)
        .min_inner_size(640.0, 480.0)
        .skip_taskbar(false)
        .visible(visible)
        .build()?;

    crate::speech::publish_window_visibility(window.clone());
    let close_target = window.clone();
    let lifecycle_app = app.clone();
    window.on_window_event(move |event| {
        let visible = !matches!(
            event,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) && close_target.is_visible().unwrap_or(false)
            && !close_target.is_minimized().unwrap_or(true);
        lifecycle_app
            .state::<std::sync::Arc<crate::speech::NativeVisibility>>()
            .observe("settings".into(), visible, false);
        if !visible {
            lifecycle_app
                .state::<std::sync::Arc<crate::speech::SpeechController>>()
                .owner_hidden("settings".into());
            lifecycle_app
                .state::<std::sync::Arc<crate::speech::SpeechSettings>>()
                .cancel_catalog();
        }
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = close_target.minimize();
        }
    });

    Ok(window)
}
