//! Owner-guarded speech IPC: metadata/preferences only, never arbitrary synthesis text.
use std::sync::Arc;

use hamnava_audio::TtsError;
use serde::Serialize;
use tauri::{command, State, Window};

use super::window_guard::require_window;
use crate::speech::{
    CatalogStatus, SpeechController, SpeechSettings, SpeechStatus, TtsPreferences,
};

/// Only Settings may configure an account, fetch voices or request the fixed preview.
pub const TTS_SETUP_ONLY: &[&str] = &["settings"];
/// Only the panel may announce an attempted user prompt.
pub const TTS_PANEL_ONLY: &[&str] = &["panel"];
/// Each permitted window may read metadata and stop its own operation.
pub const TTS_STATUS_ONLY: &[&str] = &["panel", "settings"];

/// Fixed redacted IPC failure, never a transport/keystore error or secret read-back.
#[derive(Debug, Serialize)]
pub struct TtsCommandError {
    /// Stable curated classification.
    pub code: String,
    /// Fixed user-facing copy.
    pub message: String,
}
impl From<TtsError> for TtsCommandError {
    fn from(error: TtsError) -> Self {
        Self {
            code: error.code().into(),
            message: error.to_string(),
        }
    }
}
fn checked(window: &Window, allowed: &[&str]) -> Result<(), TtsCommandError> {
    require_window(window, allowed).map_err(|_| TtsCommandError {
        code: "forbidden".into(),
        message: "Voice output is not permitted from this window.".into(),
    })
}
fn owner_status(mut status: SpeechStatus, label: &str) -> SpeechStatus {
    status.active = status.active.filter(|active| active.owner.label() == label);
    status
}

/// Reads setup metadata and only the invoking owner's active operation.
/// # Errors
/// Returns fixed authorization/readiness errors.
/// # Examples
/// ```ignore
/// tts_status(window, controller).await?;
/// ```
#[command]
pub async fn tts_status(
    window: Window,
    controller: State<'_, Arc<SpeechController>>,
) -> Result<SpeechStatus, TtsCommandError> {
    checked(&window, TTS_STATUS_ONLY)?;
    Ok(owner_status(controller.status().await?, window.label()))
}
/// Writes an independent key; never returns the key.
/// # Errors
/// Returns fixed authorization/persistence errors.
/// # Examples
/// ```ignore
/// tts_set_key(window, settings, entered_key).await?;
/// ```
#[command]
pub async fn tts_set_key(
    window: Window,
    settings: State<'_, Arc<SpeechSettings>>,
    key: String,
) -> Result<(), TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    settings.set_key(key).await.map_err(Into::into)
}
/// Deletes the independent key and clears voice/disclosure first.
/// # Errors
/// Returns fixed authorization/persistence errors.
/// # Examples
/// ```ignore
/// tts_delete_key(window, settings).await?;
/// ```
#[command]
pub async fn tts_delete_key(
    window: Window,
    settings: State<'_, Arc<SpeechSettings>>,
) -> Result<(), TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    settings.delete_key().await.map_err(Into::into)
}
/// Persists explicit cloud-speech disclosure acknowledgement.
/// # Errors
/// Returns fixed authorization/persistence errors.
/// # Examples
/// ```ignore
/// tts_acknowledge_disclosure(window, settings, true).await?;
/// ```
#[command]
pub async fn tts_acknowledge_disclosure(
    window: Window,
    settings: State<'_, Arc<SpeechSettings>>,
    acknowledged: bool,
) -> Result<(), TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    settings.acknowledge(acknowledged).await.map_err(Into::into)
}
/// Changes enablement or a validated current-catalogue voice.
/// # Errors
/// Returns fixed authorization/persistence/selection errors.
/// # Examples
/// ```ignore
/// tts_set_preferences(window, settings, preferences).await?;
/// ```
#[command]
pub async fn tts_set_preferences(
    window: Window,
    settings: State<'_, Arc<SpeechSettings>>,
    preferences: TtsPreferences,
) -> Result<(), TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    settings
        .set_preferences(preferences)
        .await
        .map_err(Into::into)
}
/// Explicitly refreshes bounded voice metadata; no automatic catalogue fetch occurs.
/// # Errors
/// Returns fixed authorization/transport errors.
/// # Examples
/// ```ignore
/// tts_voices_refresh(window, settings).await?;
/// ```
#[command]
pub async fn tts_voices_refresh(
    window: Window,
    settings: State<'_, Arc<SpeechSettings>>,
) -> Result<CatalogStatus, TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    settings.refresh_voices().await.map_err(Into::into)
}
/// Fetches one next bounded page using only the native cursor.
/// # Errors
/// Returns fixed authorization/transport errors.
/// # Examples
/// ```ignore
/// tts_voices_load_more(window, settings).await?;
/// ```
#[command]
pub async fn tts_voices_load_more(
    window: Window,
    settings: State<'_, Arc<SpeechSettings>>,
) -> Result<CatalogStatus, TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    settings.load_more_voices().await.map_err(Into::into)
}
/// Requests one fixed backend preview phrase, never webview-provided text.
/// # Errors
/// Returns fixed authorization/admission/device errors.
/// # Examples
/// ```ignore
/// tts_preview(window, controller).await?;
/// ```
#[command]
pub async fn tts_preview(
    window: Window,
    controller: State<'_, Arc<SpeechController>>,
) -> Result<u64, TtsCommandError> {
    checked(&window, TTS_SETUP_ONLY)?;
    controller.preview().await.map_err(Into::into)
}
/// Invalidates only the calling owner's speech; never aborts the text actor.
/// # Errors
/// Returns a fixed authorization error.
/// # Examples
/// ```ignore
/// tts_stop(window, controller)?;
/// ```
#[allow(clippy::needless_pass_by_value)] // Tauri injects Window only in owned form.
#[command]
pub fn tts_stop(
    window: Window,
    controller: State<'_, Arc<SpeechController>>,
) -> Result<(), TtsCommandError> {
    checked(&window, TTS_STATUS_ONLY)?;
    controller.stop_owner(window.label().into());
    Ok(())
}
/// Stops all speech before a panel attempt can reach disclosure/provider dispatch.
/// # Errors
/// Returns a fixed authorization error.
/// # Examples
/// ```ignore
/// tts_new_prompt_attempt(window, controller)?;
/// ```
#[allow(clippy::needless_pass_by_value)] // Tauri injects Window only in owned form.
#[command]
pub fn tts_new_prompt_attempt(
    window: Window,
    controller: State<'_, Arc<SpeechController>>,
) -> Result<(), TtsCommandError> {
    checked(&window, TTS_PANEL_ONLY)?;
    controller.new_prompt_attempt();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::{SpeechEvent, SpeechOwner, SpeechState};
    use hamnava_audio::TtsConfig;
    use hamnava_core::MessageId;
    #[test]
    fn status_reveals_only_the_invoking_owners_active_metadata() {
        let status = SpeechStatus {
            config: TtsConfig::default(),
            key_present: true,
            keystore_available: true,
            setup_hint: None,
            credits: false,
            active: Some(SpeechEvent {
                generation: 1,
                owner: SpeechOwner::Reply {
                    message_id: MessageId::new(),
                },
                state: SpeechState::Speaking,
                code: None,
                message: None,
            }),
        };
        assert!(owner_status(status.clone(), "settings").active.is_none());
        assert!(owner_status(status, "panel").active.is_some());
    }
    #[test]
    fn speech_errors_are_fixed_codes_and_copy() {
        let error = TtsCommandError::from(TtsError::Rejected);
        assert_eq!(error.code, "rejected");
        assert_eq!(
            error.message,
            "ElevenLabs rejected the speech request. Check voice setup in Settings."
        );
        let json = serde_json::to_value(error).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
    }
}
