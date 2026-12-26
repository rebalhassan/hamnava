//! Spoken replies on Hamnava's account, metered by the starter-credits proxy.
use std::sync::Arc;

use async_trait::async_trait;
use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::Secret;
use serde::Serialize;
use zeroize::Zeroizing;

use super::elevenlabs::{GuardedTransport, HttpMethod, HttpTransport, WireRequest};
use super::{PcmStream, SpokenText, TtsError, TtsProvider, VoiceChoice, VoiceId, VoicePage};

/// The single voice credits users hear; the server maps it to the real voice.
pub const CREDITS_VOICE_ID: &str = "hamnava";

/// Supplies the Hamnava account bearer token and voice endpoint.
#[async_trait]
pub trait CreditsAuth: Send + Sync {
    /// A fresh access token for the signed-in account.
    ///
    /// # Errors
    /// [`TtsError::CreditsSignedOut`] when no session is available.
    ///
    /// # Examples
    /// ```
    /// # use hamnava_audio::tts::CreditsAuth;
    /// # async fn example(auth: &dyn CreditsAuth) -> Result<(), hamnava_audio::TtsError> {
    /// let token = auth.bearer().await?;
    /// drop(token);
    /// # Ok(()) }
    /// ```
    async fn bearer(&self) -> Result<Secret, TtsError>;

    /// The proxy's voice route URL.
    ///
    /// # Examples
    /// ```
    /// # use hamnava_audio::tts::CreditsAuth;
    /// # fn example(auth: &dyn CreditsAuth) {
    /// assert!(auth.voice_url().ends_with("/voice"));
    /// # }
    /// ```
    fn voice_url(&self) -> String;
}

/// Sends normalized reply text to the starter-credits proxy and streams PCM back.
pub struct CreditsVoiceProvider {
    pub(super) transport: Arc<dyn HttpTransport>,
    pub(super) auth: Arc<dyn CreditsAuth>,
}

impl CreditsVoiceProvider {
    /// Wraps the shared guarded client; sends nothing until asked to speak.
    ///
    /// # Examples
    /// ```no_run
    /// # use std::sync::Arc;
    /// # use hamnava_audio::tts::{CreditsAuth, CreditsVoiceProvider};
    /// # fn example(auth: Arc<dyn CreditsAuth>) -> Result<(), hamnava_net::NetError> {
    /// let provider = CreditsVoiceProvider::new(hamnava_net::NetClient::shared()?, auth);
    /// # drop(provider); Ok(()) }
    /// ```
    #[must_use]
    pub fn new(client: Arc<NetClient>, auth: Arc<dyn CreditsAuth>) -> Self {
        Self {
            transport: Arc::new(GuardedTransport { client }),
            auth,
        }
    }
}

#[derive(Serialize)]
struct VoiceBody<'text> {
    text: &'text str,
}

#[async_trait]
impl TtsProvider for CreditsVoiceProvider {
    async fn voices(
        &self,
        _key: Secret,
        _next_page_token: Option<String>,
    ) -> Result<VoicePage, TtsError> {
        Ok(VoicePage {
            voices: vec![VoiceChoice {
                voice_id: VoiceId::parse(CREDITS_VOICE_ID.into())?,
                name: "Hamnava".into(),
            }],
            has_more: false,
            next_page_token: None,
        })
    }

    // The key and voice are ignored: the server holds both.
    async fn synthesize(
        &self,
        _key: Secret,
        _voice: VoiceId,
        text: SpokenText,
    ) -> Result<PcmStream, TtsError> {
        let token = self.auth.bearer().await?;
        let url = self.auth.voice_url();
        let policy = NetPolicy::custom_endpoint(&url).map_err(|_| TtsError::Network)?;
        let host = AllowedHost::parse(&url, &policy).map_err(|_| TtsError::Network)?;
        let body = Zeroizing::new(
            serde_json::to_vec(&VoiceBody {
                text: text.expose(),
            })
            .map_err(|_| TtsError::Rejected)?,
        );
        drop(text);
        let reply = self
            .transport
            .send(WireRequest {
                method: HttpMethod::Post,
                host,
                auth_header_name: "authorization",
                key: Secret::new(format!("Bearer {}", token.expose())),
                body: Some(body),
            })
            .await?;
        // Never read the error body: proxy text must not reach the UI.
        match reply.status {
            200..=299 => {}
            401 | 403 => return Err(TtsError::CreditsSignedOut),
            402 => return Err(TtsError::CreditsExhausted),
            429 => return Err(TtsError::RateLimited),
            400 | 413 | 422 => return Err(TtsError::Rejected),
            _ => return Err(TtsError::Network),
        }
        if reply.content_type.as_ref().is_some_and(|mime| {
            let mime = mime.to_ascii_lowercase();
            mime.contains("json") || mime.contains("html") || mime.starts_with("text/")
        }) {
            return Err(TtsError::MalformedAudio);
        }
        Ok(reply.body)
    }
}

#[cfg(test)]
#[path = "credits_tests.rs"]
mod tests;
