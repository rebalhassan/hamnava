//! Window-authorized voice control and explicit model setup.
use super::window_guard::{require_window, WindowError};
use crate::voice::{VoiceController, VoiceError, VoiceStatus};
use crate::voice_models::VoiceModels;
use hamnava_audio::ModelId;
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State, Window};

/// Recording/draft control is panel-only.
pub const VOICE_PANEL_ONLY: &[&str] = &["panel"];
/// Model setup is Settings-only.
pub const VOICE_SETUP_ONLY: &[&str] = &["settings"];
/// Nonsensitive readiness can be read by panel and Settings.
pub const VOICE_STATUS_ONLY: &[&str] = &["panel", "settings"];

/// Stable UI error shape; never includes PCM, transcript or signed URLs.
#[derive(Serialize)]
pub struct VoiceCommandError {
    code: &'static str,
    message: String,
}
impl From<WindowError> for VoiceCommandError {
    fn from(_: WindowError) -> Self {
        Self {
            code: "forbidden",
            message: "This window cannot control voice input.".into(),
        }
    }
}
impl From<VoiceError> for VoiceCommandError {
    fn from(error: VoiceError) -> Self {
        let code = match &error {
            VoiceError::Expired => "expired",
            VoiceError::Busy => "busy",
            VoiceError::Disabled => "disabled",
            VoiceError::Downloading(_) => "downloading",
            VoiceError::Audio(error) => {
                crate::telemetry::audio_failed(error);
                "audio"
            }
        };
        Self {
            code,
            message: error.to_string(),
        }
    }
}

/// Starts only a current panel-approved capture.
///
/// # Errors
/// Rejects unauthorized windows, expired/busy requests and capture failures.
#[tauri::command]
pub async fn voice_start(
    window: Window,
    voice: State<'_, VoiceController>,
    request_id: Option<u64>,
) -> Result<u64, VoiceCommandError> {
    // No snip gate: Ask records the question while the user circles.
    require_window(&window, VOICE_PANEL_ONLY)?;
    Ok(voice.start(request_id).await?)
}
/// Stops the matching capture (no automatic submission).
///
/// # Errors
/// Rejects unauthorized windows and stopped/busy workers.
#[tauri::command]
pub async fn voice_stop(
    window: Window,
    voice: State<'_, VoiceController>,
    session_id: u64,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_PANEL_ONLY)?;
    Ok(voice.stop(session_id).await?)
}
/// Cancels and invalidates capture/transcription.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
pub async fn voice_cancel(
    window: Window,
    voice: State<'_, VoiceController>,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_PANEL_ONLY)?;
    Ok(voice.cancel().await?)
}
/// Explicitly rejects a blocked panel request without cancelling current voice work.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects owned Window.
pub fn voice_reject(
    window: Window,
    voice: State<'_, VoiceController>,
    request_id: u64,
) -> Result<bool, VoiceCommandError> {
    require_window(&window, VOICE_PANEL_ONLY)?;
    Ok(voice.reject(request_id))
}

/// Returns nonsensitive readiness and model-installation status.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects owned Window.
pub fn voice_status(
    window: Window,
    voice: State<'_, VoiceController>,
    reveal: Option<bool>,
) -> Result<VoiceStatus, VoiceCommandError> {
    require_window(&window, VOICE_STATUS_ONLY)?;
    if reveal == Some(true) {
        require_window(&window, VOICE_PANEL_ONLY)?;
        let _ = window.set_focusable(false);
        let _ = window.show();
    }
    Ok(voice.status())
}

/// Starts, or resumes, a model download from Settings.
///
/// # Errors
/// Rejects unauthorized windows, and a second model while one is downloading.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects owned Window.
pub fn voice_model_download(
    app: AppHandle,
    window: Window,
    models: State<'_, Arc<VoiceModels>>,
    model: ModelId,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_SETUP_ONLY)?;
    models.start(&app, model).map_err(|error| match error {
        VoiceError::Busy => VoiceCommandError {
            code: "busy",
            message: "Another voice model is downloading. Wait for it to finish or cancel it."
                .into(),
        },
        other => other.into(),
    })
}
/// Cancels the running download, preserving only private partial data.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects owned Window.
pub fn voice_model_download_cancel(
    window: Window,
    models: State<'_, Arc<VoiceModels>>,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_SETUP_ONLY)?;
    models.cancel();
    Ok(())
}
/// Turns down the download offered on a metered first launch.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects owned Window.
pub fn voice_setup_decline(
    window: Window,
    models: State<'_, Arc<VoiceModels>>,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_SETUP_ONLY)?;
    models.decline();
    Ok(())
}
/// Opens Settings and targets the Voice section from a pet error action.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
#[allow(clippy::unused_async)] // Window construction must run off the main thread on Windows.
pub async fn open_voice_settings(app: AppHandle, window: Window) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_PANEL_ONLY)?;
    let settings = crate::windows::settings::get_or_create_voice_settings_window(&app)
        .map_err(|_| WindowError::InvalidInput("Couldn't open Voice settings.".into()))?;
    let _ = settings.emit("settings-section", "voice");
    Ok(())
}
