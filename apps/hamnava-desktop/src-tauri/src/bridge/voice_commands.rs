//! Window-authorized voice control and explicit model setup.
use super::window_guard::{require_window, WindowError};
use crate::voice::{VoiceController, VoiceError, VoiceStatus};
use hamnava_audio::{models::ModelStore, ModelId};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};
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

/// Owns the explicit download task and cancellation flag.
#[derive(Default)]
pub struct VoiceDownloads {
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}
impl VoiceDownloads {
    /// Cancels and aborts owned setup work on application shutdown.
    pub fn shutdown(&self) {
        let cancel = self
            .cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(cancel) = cancel {
            cancel.store(true, Ordering::Release);
        }
        let task = self
            .task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            task.abort();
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

#[derive(Serialize, Clone)]
struct ModelUpdate {
    model: ModelId,
    progress: f32,
    error: Option<String>,
}

/// Starts explicit setup from Settings, never on a voice hotkey.
///
/// # Errors
/// Rejects unauthorized windows and overlapping installations.
#[tauri::command]
pub async fn voice_model_download(
    app: AppHandle,
    window: Window,
    voice: State<'_, VoiceController>,
    downloads: State<'_, VoiceDownloads>,
    model: ModelId,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_SETUP_ONLY)?;
    let mut task_slot = downloads
        .task
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if task_slot.as_ref().is_some_and(|task| !task.is_finished()) {
        return Err(VoiceError::Busy.into());
    }
    if let Some(task) = task_slot.take() {
        task.abort();
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *downloads
        .cancel
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(cancel.clone());
    let store: Arc<ModelStore> = voice.store.clone();
    *task_slot = Some(tokio::spawn(async move {
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let install = store.install(model, cancel, tx);
        tokio::pin!(install);
        let result = loop {
            tokio::select! {
                result = &mut install => break result,
                progress = rx.recv() => {
                    if let Some(progress) = progress { let _ = app.emit_to("settings", "voice-model-progress", ModelUpdate { model, progress, error: None }); }
                }
            }
        };
        if let Err(error) = &result {
            crate::telemetry::audio_failed(error);
        }
        let _ = app.emit_to(
            "settings",
            "voice-model-progress",
            ModelUpdate {
                model,
                progress: if result.is_ok() { 1.0 } else { 0.0 },
                error: result.err().map(|e| e.to_string()),
            },
        );
    }));
    drop(task_slot);
    Ok(())
}
/// Requests download cancellation, preserving only private partial data.
///
/// # Errors
/// Rejects unauthorized windows.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects owned Window.
pub fn voice_model_download_cancel(
    window: Window,
    downloads: State<'_, VoiceDownloads>,
) -> Result<(), VoiceCommandError> {
    require_window(&window, VOICE_SETUP_ONLY)?;
    if let Some(cancel) = downloads
        .cancel
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        cancel.store(true, Ordering::Release);
    }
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
