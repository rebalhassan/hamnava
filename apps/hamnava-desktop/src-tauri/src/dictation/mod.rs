//! Local dictation: setup, settings and typing into the focused field.

#[cfg(any(windows, test))]
mod format;
#[cfg(windows)]
mod insert;
#[cfg(windows)]
mod polish;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
pub(crate) use setup::{spoken_language, Setup};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::Controller;

/// Folder, under the dictation folder, that holds the pinned model.
const MODEL_FOLDER: &str = "cohere-transcribe-2.0-nano-q5_k_m";

/// Where the dictation model is installed; Ask voice input decodes with it too.
pub(crate) fn model_dir(local_data: &std::path::Path) -> std::path::PathBuf {
    local_data.join("dictation").join(MODEL_FOLDER)
}

/// Where the spoken language is saved; Ask voice input reads it too.
pub(crate) fn language_file(local_data: &std::path::Path) -> std::path::PathBuf {
    local_data.join("dictation").join("language")
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)] // Non-Windows builds only return Unsupported.
pub(crate) enum Readiness {
    Unsupported,
    RuntimeUnavailable,
    Missing,
    Off,
    On,
    ShortcutUnavailable,
}

#[tauri::command]
pub(crate) async fn dictation_readiness(window: tauri::Window) -> Result<Readiness, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        return window.state::<Setup>().status(window.app_handle()).await;
    }
    #[cfg(not(windows))]
    Ok(Readiness::Unsupported)
}

#[tauri::command]
pub(crate) async fn dictation_install(window: tauri::Window) -> Result<Readiness, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        return window.state::<Setup>().install(window.app_handle()).await;
    }
    #[cfg(not(windows))]
    Ok(Readiness::Unsupported)
}

#[tauri::command]
pub(crate) async fn dictation_set_enabled(
    window: tauri::Window,
    enabled: bool,
) -> Result<Readiness, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        return window
            .state::<Setup>()
            .set_enabled(window.app_handle(), enabled)
            .await;
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(Readiness::Unsupported)
    }
}

#[tauri::command]
pub(crate) async fn dictation_polish(window: tauri::Window) -> Result<bool, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    polish_setting(&window)
}

#[cfg(windows)]
fn polish_setting(window: &tauri::Window) -> Result<bool, String> {
    use tauri::Manager;
    Setup::polish(window.app_handle())
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps)] // Mirrors the Windows signature.
const fn polish_setting(_window: &tauri::Window) -> Result<bool, String> {
    Ok(false)
}

#[tauri::command]
pub(crate) async fn dictation_set_polish(
    window: tauri::Window,
    enabled: bool,
) -> Result<bool, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        return window
            .state::<Setup>()
            .set_polish(window.app_handle(), enabled)
            .await;
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Ok(false)
    }
}

#[tauri::command]
pub(crate) async fn dictation_hotkey(window: tauri::Window) -> Result<String, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    hotkey_setting(&window)
}

#[cfg(windows)]
fn hotkey_setting(window: &tauri::Window) -> Result<String, String> {
    use tauri::Manager;
    Setup::hotkey(window.app_handle())
}

#[cfg(not(windows))]
fn hotkey_setting(_window: &tauri::Window) -> Result<String, String> {
    Err("Dictation is only available on Windows.".into())
}

#[tauri::command]
pub(crate) async fn dictation_set_hotkey(
    window: tauri::Window,
    hotkey: String,
) -> Result<String, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        return window
            .state::<Setup>()
            .set_hotkey(window.app_handle(), &hotkey)
            .await;
    }
    #[cfg(not(windows))]
    {
        drop(hotkey);
        Err("Dictation is only available on Windows.".into())
    }
}

#[tauri::command]
pub(crate) async fn dictation_language(window: tauri::Window) -> Result<String, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    language_setting(&window)
}

#[cfg(windows)]
fn language_setting(window: &tauri::Window) -> Result<String, String> {
    use tauri::Manager;
    Setup::language(window.app_handle())
}

#[cfg(not(windows))]
fn language_setting(_window: &tauri::Window) -> Result<String, String> {
    Err("Dictation is only available on Windows.".into())
}

#[tauri::command]
pub(crate) async fn dictation_set_language(
    window: tauri::Window,
    language: String,
) -> Result<String, String> {
    crate::bridge::window_guard::require_window(&window, &["settings"])
        .map_err(|error| error.to_string())?;
    #[cfg(windows)]
    {
        use tauri::Manager;
        return Setup::set_language(window.app_handle(), &language).await;
    }
    #[cfg(not(windows))]
    {
        drop(language);
        Err("Dictation is only available on Windows.".into())
    }
}
