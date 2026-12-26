//! Types text into whichever editable field has focus.
//!
//! A refused insert typed nothing, so it is safe to try again: the user may
//! still be letting go of the shortcut, or be on their way to another field.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use hamnava_platform_windows::dictation::{self as native, DictationInsert, DictationTarget};

use super::format::format_text;

/// How long to keep looking for a field that takes the text.
const PATIENCE: Duration = Duration::from_secs(3);
const RETRY_EVERY: Duration = Duration::from_millis(40);

pub(super) enum Typed {
    /// Every character was accepted, or there was nothing to type.
    Done,
    /// Some characters may be in the field; typing again could repeat them.
    Partial(String),
    /// No editable field took the text.
    Nowhere(String),
}

/// Formats `transcript` for the focused field and types it there.
pub(super) async fn into_focused(transcript: &str, cancelled: &Arc<AtomicBool>) -> Typed {
    let give_up = Instant::now() + PATIENCE;
    loop {
        if let Some(target) = native::target().await {
            let text = format_text(transcript, target.accepts_line_breaks());
            if text.is_empty() {
                return Typed::Done;
            }
            match native::insert(target, text.clone(), give_up, Arc::clone(cancelled)).await {
                DictationInsert::Inserted => return Typed::Done,
                DictationInsert::Uncertain => return Typed::Partial(text),
                DictationInsert::Refused => {}
            }
        }
        if cancelled.load(Ordering::Acquire) {
            return Typed::Done;
        }
        if Instant::now() >= give_up {
            return Typed::Nowhere(format_text(transcript, true));
        }
        tokio::time::sleep(RETRY_EVERY).await;
    }
}

/// Types `text` into exactly `target`, waiting for it to regain focus.
///
/// Streamed text uses this so one dictation is never split across two fields.
pub(super) async fn into_target(
    target: &DictationTarget,
    text: &str,
    cancelled: &Arc<AtomicBool>,
) -> DictationInsert {
    let give_up = Instant::now() + PATIENCE;
    loop {
        let outcome = native::insert(
            target.clone(),
            text.to_owned(),
            give_up,
            Arc::clone(cancelled),
        )
        .await;
        if outcome != DictationInsert::Refused
            || cancelled.load(Ordering::Acquire)
            || Instant::now() >= give_up
        {
            return outcome;
        }
        tokio::time::sleep(RETRY_EVERY).await;
    }
}

/// Last resort when typing failed: keeps the words within reach of Ctrl+V.
pub(super) async fn copy(text: String) -> bool {
    let copied = tauri::async_runtime::spawn_blocking(move || {
        arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(text))
    })
    .await;
    match copied {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            tracing::warn!(%error, "dictation could not reach the clipboard");
            false
        }
        Err(_) => false,
    }
}
