//! Settings commands for the folders Hamnava may work in and the user's
//! own web-search key.
//!
//! A grant is checked here before it is saved: the folder must exist, must
//! not be a drive root, and must not be one of the protected places the
//! file tools refuse anyway (credentials, browser profiles, Hamnava's own
//! data). Running sessions reread the saved folders when each run starts.

use std::path::{Path, PathBuf};

use hamnava_core::CoreCommand;
use hamnava_secrets::{Secret, SecretKey};
use tauri::{State, Window};

use super::window_guard::{require_window, WindowError};
use crate::state::AppState;

const SETTINGS_ONLY: &[&str] = &["settings"];

/// Said when a folder cannot be granted because it does not exist.
const NOT_A_FOLDER: &str = "That folder could not be found.";
/// Said when a whole drive is picked.
const DRIVE_ROOT: &str = "Hamnava can't work in a whole drive. Pick a folder inside it instead.";
/// Said when a protected place is picked.
const PROTECTED: &str =
    "Hamnava can't work in that folder because it holds passwords, keys or app data.";
/// Said when the settings file cannot be read or written.
const SAVE_FAILED: &str = "The folder list could not be saved.";
/// Said when the key store fails.
const KEY_FAILED: &str = "The search key could not be saved.";

/// The granted folders, as saved.
///
/// # Errors
/// [`WindowError::Forbidden`] outside the Settings window.
#[tauri::command]
pub async fn files_granted(window: Window) -> Result<Vec<String>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let config = hamnava_core::load_config(&hamnava_core::config_path()).unwrap_or_default();
    Ok(shown(&config.files.granted))
}

/// Opens the system folder picker; `None` when the user cancels.
///
/// # Errors
/// [`WindowError::Forbidden`] outside the Settings window.
#[tauri::command]
pub async fn files_pick_folder(window: Window) -> Result<Option<String>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let picked = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title("Choose a folder Hamnava can work in")
            .pick_folder()
    })
    .await
    .ok()
    .flatten();
    Ok(picked.map(|path| path.display().to_string()))
}

/// Adds `path` to the granted folders and returns the new list.
///
/// # Errors
/// [`WindowError::InvalidInput`] with a sentence when the folder is
/// missing, a drive root or a protected place, or when saving fails.
#[tauri::command]
pub async fn files_grant(
    window: Window,
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<String>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let folder = tokio::task::spawn_blocking(move || grantable(Path::new(&path)))
        .await
        .map_err(|_| WindowError::InvalidInput(SAVE_FAILED.into()))?
        .map_err(|sentence| WindowError::InvalidInput(sentence.into()))?;
    let granted = update_granted(&state, move |granted| {
        if !granted.contains(&folder) {
            granted.push(folder);
        }
    })
    .await?;
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(shown(&granted))
}

/// Removes `path` from the granted folders and returns the new list.
///
/// # Errors
/// [`WindowError::InvalidInput`] when saving fails.
#[tauri::command]
pub async fn files_revoke(
    window: Window,
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<String>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let target = PathBuf::from(path);
    let granted = update_granted(&state, move |granted| {
        granted.retain(|folder| folder != &target);
    })
    .await?;
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(shown(&granted))
}

/// Whether a Tavily key is saved. The key itself never leaves the store.
///
/// # Errors
/// [`WindowError::Forbidden`] outside the Settings window.
#[tauri::command]
pub async fn search_key_status(
    window: Window,
    state: State<'_, AppState>,
) -> Result<bool, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let secrets = state.secrets.clone();
    tokio::task::spawn_blocking(move || secrets.get(SecretKey::TavilyApiKey))
        .await
        .map_err(|_| WindowError::Secrets(KEY_FAILED.into()))?
        .map(|key| key.is_some_and(|key| !key.expose().is_empty()))
        .map_err(|_| WindowError::Secrets(KEY_FAILED.into()))
}

/// Saves the user's Tavily key.
///
/// # Errors
/// [`WindowError::InvalidInput`] for an empty key, [`WindowError::Secrets`]
/// when the key store fails.
#[tauri::command]
pub async fn search_key_set(
    window: Window,
    state: State<'_, AppState>,
    key: String,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let key = key.trim().to_owned();
    if key.is_empty() {
        return Err(WindowError::InvalidInput("Enter a key first.".into()));
    }
    let secrets = state.secrets.clone();
    tokio::task::spawn_blocking(move || secrets.set(SecretKey::TavilyApiKey, &Secret::new(key)))
        .await
        .map_err(|_| WindowError::Secrets(KEY_FAILED.into()))?
        .map_err(|_| WindowError::Secrets(KEY_FAILED.into()))
}

/// Forgets the user's Tavily key.
///
/// # Errors
/// [`WindowError::Secrets`] when the key store fails.
#[tauri::command]
pub async fn search_key_clear(
    window: Window,
    state: State<'_, AppState>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let secrets = state.secrets.clone();
    tokio::task::spawn_blocking(move || secrets.delete(SecretKey::TavilyApiKey))
        .await
        .map_err(|_| WindowError::Secrets(KEY_FAILED.into()))?
        .map_err(|_| WindowError::Secrets(KEY_FAILED.into()))
}

/// Applies `change` to the saved folder list under the config write lock,
/// returning the list as saved.
async fn update_granted(
    state: &AppState,
    change: impl FnOnce(&mut Vec<PathBuf>) + Send + 'static,
) -> Result<Vec<PathBuf>, WindowError> {
    let writer = state.config_write.lock().await;
    let saved = tokio::task::spawn_blocking(move || {
        let path = hamnava_core::config_path();
        let mut config = hamnava_core::load_config(&path).map_err(|_| SAVE_FAILED)?;
        change(&mut config.files.granted);
        hamnava_core::save_config(&path, &config).map_err(|_| SAVE_FAILED)?;
        Ok::<_, &str>(config.files.granted)
    })
    .await;
    drop(writer);
    saved
        .map_err(|_| WindowError::InvalidInput(SAVE_FAILED.into()))?
        .map_err(|sentence| WindowError::InvalidInput(sentence.into()))
}

/// The folder as it will be saved, or the sentence saying why it cannot be
/// granted.
fn grantable(path: &Path) -> Result<PathBuf, &'static str> {
    let folder = std::fs::canonicalize(path).map_err(|_| NOT_A_FOLDER)?;
    if !folder.is_dir() {
        return Err(NOT_A_FOLDER);
    }
    if folder.parent().is_none() {
        return Err(DRIVE_ROOT);
    }
    // A guard granted only this folder refuses it when it is protected.
    let guard = hamnava_core::effective_guard(&hamnava_core::FilesConfig {
        granted: vec![folder.clone()],
    })
    .map_err(|_| PROTECTED)?;
    guard
        .existing(&folder.to_string_lossy())
        .map_err(|_| PROTECTED)?;
    Ok(plain(&folder))
}

/// The folder without Windows' `\\?\` prefix, as people write it.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .map_or_else(|| path.to_path_buf(), PathBuf::from)
}

fn shown(granted: &[PathBuf]) -> Vec<String> {
    granted
        .iter()
        .map(|folder| folder.display().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_folder_can_be_granted() {
        let dir = tempfile::tempdir().unwrap();
        let granted = grantable(dir.path()).unwrap();
        assert!(granted.is_dir());
        assert!(!granted.to_string_lossy().starts_with(r"\\?\"));
    }

    #[test]
    fn a_missing_folder_is_refused_with_a_sentence() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(grantable(&dir.path().join("gone")), Err(NOT_A_FOLDER));
    }

    #[test]
    fn a_file_is_not_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "hi").unwrap();
        assert_eq!(grantable(&file), Err(NOT_A_FOLDER));
    }

    #[test]
    fn a_drive_root_is_refused() {
        let root = std::env::temp_dir()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert_eq!(grantable(&root), Err(DRIVE_ROOT));
    }

    #[test]
    fn hamnavas_own_data_folder_is_refused() {
        let data = hamnava_core::paths::data_dir();
        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(grantable(&data), Err(PROTECTED));
    }
}
