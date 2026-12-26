//! `ElevenLabs` streaming-input speech: text goes in as it is written, PCM comes back.
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use bytes::Bytes;
use hamnava_net::{NetSocket, SocketError};
use serde::{de::IgnoredAny, Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{elevenlabs::category, SpokenText, TtsError};

/// One open streaming-input speech connection; dropping it closes the connection.
///
/// Opening it sends no text. The desktop owns consent, cancellation and deadlines, and
/// polls every call here under its own authorization check.
#[async_trait]
pub trait SpeechSocket: Send {
    /// Sends one complete sentence or passage and asks for its audio immediately.
    ///
    /// # Errors
    /// Returns a curated transport failure; the provider may or may not have the text.
    ///
    /// # Examples
    /// ```
    /// # use hamnava_audio::tts::{SpeechSocket, SpokenText};
    /// # async fn example(socket: &mut dyn SpeechSocket) -> Result<(), hamnava_audio::TtsError> {
    /// socket.send(&SpokenText::preview()).await?;
    /// # Ok(()) }
    /// ```
    async fn send(&mut self, text: &SpokenText) -> Result<(), TtsError>;

    /// Declares that no more text follows; remaining audio still arrives.
    ///
    /// # Errors
    /// Returns a curated transport failure.
    ///
    /// # Examples
    /// ```
    /// # async fn example(socket: &mut dyn hamnava_audio::tts::SpeechSocket) -> Result<(), hamnava_audio::TtsError> {
    /// socket.finish().await?;
    /// # Ok(()) }
    /// ```
    async fn finish(&mut self) -> Result<(), TtsError>;

    /// Waits for the next headerless mono s16le 24-kHz audio; `None` once all of it arrived.
    ///
    /// Dropping the returned future loses no audio. Audio follows the order of the text,
    /// but the provider does not say which sentence a chunk belongs to.
    ///
    /// # Errors
    /// Returns curated provider, transport or malformed-audio failures.
    ///
    /// # Examples
    /// ```
    /// # async fn example(socket: &mut dyn hamnava_audio::tts::SpeechSocket) -> Result<(), hamnava_audio::TtsError> {
    /// while let Some(pcm) = socket.next().await? {
    ///     drop(pcm);
    /// }
    /// # Ok(()) }
    /// ```
    async fn next(&mut self) -> Result<Option<Bytes>, TtsError>;
}

/// The text-message connection beneath the speech protocol.
#[async_trait]
pub(super) trait WireSocket: Send {
    async fn send(&mut self, message: Zeroizing<String>) -> Result<(), TtsError>;
    async fn next(&mut self) -> Result<Option<String>, TtsError>;
}

#[async_trait]
impl WireSocket for NetSocket {
    async fn send(&mut self, mut message: Zeroizing<String>) -> Result<(), TtsError> {
        self.send_text(std::mem::take(&mut *message))
            .await
            .map_err(socket_error)
    }
    async fn next(&mut self) -> Result<Option<String>, TtsError> {
        self.next_text().await.map_err(socket_error)
    }
}

pub(super) const fn socket_error(error: SocketError) -> TtsError {
    match error {
        SocketError::Timeout => TtsError::Timeout,
        SocketError::Connect | SocketError::Handshake | SocketError::Lost => TtsError::Network,
    }
}

/// The documented single-context `stream-input` message protocol.
pub(super) struct ElevenLabsSocket {
    wire: Box<dyn WireSocket>,
    started: bool,
    finished: bool,
}

#[derive(Serialize)]
struct TextMessage<'text> {
    text: &'text str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    flush: bool,
}

/// Alignment and any unknown metadata are ignored; provider prose is never retained.
#[derive(Deserialize)]
struct AudioMessage {
    #[serde(default)]
    audio: Option<String>,
    #[serde(default, rename = "isFinal", alias = "is_final")]
    is_final: Option<bool>,
    #[serde(default)]
    error: Option<serde_json::Value>,
    #[serde(default)]
    message: Option<IgnoredAny>,
}

impl ElevenLabsSocket {
    pub(super) fn new(wire: Box<dyn WireSocket>) -> Self {
        Self {
            wire,
            started: false,
            finished: false,
        }
    }

    async fn message(&mut self, text: &str, flush: bool) -> Result<(), TtsError> {
        let message = serde_json::to_string(&TextMessage { text, flush })
            .map(Zeroizing::new)
            .map_err(|_| TtsError::Rejected)?;
        self.wire.send(message).await
    }
}

#[async_trait]
impl SpeechSocket for ElevenLabsSocket {
    async fn send(&mut self, text: &SpokenText) -> Result<(), TtsError> {
        if !self.started {
            // The protocol requires a single space first. It waits for real text because
            // the documentation does not say whether that character is billed.
            self.message(" ", false).await?;
            self.started = true;
        }
        // Sent text "should always end with a single space".
        let text = Zeroizing::new(format!("{} ", text.expose()));
        self.message(&text, true).await
    }

    async fn finish(&mut self) -> Result<(), TtsError> {
        self.finished = true;
        self.message("", false).await
    }

    async fn next(&mut self) -> Result<Option<Bytes>, TtsError> {
        loop {
            let Some(raw) = self.wire.next().await?.map(Zeroizing::new) else {
                return if self.finished {
                    Ok(None)
                } else {
                    Err(TtsError::Network) // The provider hung up with text still to come.
                };
            };
            let message: AudioMessage =
                serde_json::from_str(&raw).map_err(|_| TtsError::MalformedAudio)?;
            if let Some(audio) = message.audio.filter(|audio| !audio.is_empty()) {
                return STANDARD
                    .decode(audio)
                    .map(|pcm| Some(Bytes::from(pcm)))
                    .map_err(|_| TtsError::MalformedAudio);
            }
            if message.error.is_some() || message.message.is_some() {
                let code = message.error.as_ref().and_then(serde_json::Value::as_str);
                return Err(code.and_then(category).unwrap_or(TtsError::Network));
            }
            if self.finished && message.is_final == Some(true) {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
