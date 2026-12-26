use std::{pin::Pin, sync::Arc};

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::Stream;
use futures_util::StreamExt;
use hamnava_net::{AllowedHost, NetClient, NetError, NetPolicy, Response, SocketReply};
use hamnava_secrets::Secret;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    socket::{socket_error, ElevenLabsSocket, SpeechSocket, WireSocket},
    SpokenText, TtsError, VoiceId,
};

const CATALOGUE_BYTES: usize = 1_048_576;
const ERROR_BYTES: usize = 16_384;
const MAX_PAGE_VOICES: usize = 200;
const MAX_TOKEN_BYTES: usize = 2048;
const MODEL: &str = "eleven_flash_v2_5";

/// Streaming headerless mono s16le 24-kHz audio; chunks are not frame boundaries.
pub type PcmStream = Pin<Box<dyn Stream<Item = Result<Bytes, TtsError>> + Send>>;

/// Minimal untrusted voice metadata, rendered as plain text by the UI.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceChoice {
    /// Validated identifier, never an arbitrary URL.
    pub voice_id: VoiceId,
    /// Plain-text display name (falls back to the identifier).
    pub name: String,
}

/// One bounded catalogue page; cursors remain native and are never persisted.
pub struct VoicePage {
    /// At most 200 parsed choices, including additional default voices.
    pub voices: Vec<VoiceChoice>,
    /// Authoritative pagination flag, independent of total count.
    pub has_more: bool,
    /// Opaque next cursor, validated and encoded as a query value.
    pub next_page_token: Option<String>,
}

/// Authenticated speech/catalogue boundary; the desktop owns consent and cancellation.
#[async_trait]
pub trait TtsProvider: Send + Sync {
    /// Fetches one explicit catalogue page without synthesizing or following preview URLs.
    ///
    /// # Errors
    /// Returns curated credential, transport, provider, malformed-data or limit failures.
    ///
    /// # Examples
    /// ```
    /// # use hamnava_audio::tts::TtsProvider;
    /// # use hamnava_secrets::Secret;
    /// # fn example(provider: &dyn TtsProvider, key: Secret) {
    /// let pending = provider.voices(key, None);
    /// drop(pending); // Unpolled futures perform no I/O.
    /// # }
    /// ```
    async fn voices(
        &self,
        key: Secret,
        next_page_token: Option<String>,
    ) -> Result<VoicePage, TtsError>;

    /// Sends only normalized prose and the fixed model, returning streaming PCM without retries.
    ///
    /// # Errors
    /// Returns curated authentication, quota, request, transport or content-type failures.
    /// Stream failures are returned as items; decoding/limits are the playback layer's responsibility.
    ///
    /// # Examples
    /// ```
    /// # use hamnava_audio::tts::{TtsProvider, VoiceId, SpokenText};
    /// # use hamnava_secrets::Secret;
    /// # fn example(provider: &dyn TtsProvider, key: Secret) -> Result<(), hamnava_audio::TtsError> {
    /// let pending = provider.synthesize(key, VoiceId::parse("voice_1".into())?, SpokenText::preview());
    /// drop(pending); // No paid operation without polling after native authorization.
    /// # Ok(()) }
    /// ```
    async fn synthesize(
        &self,
        key: Secret,
        voice: VoiceId,
        text: SpokenText,
    ) -> Result<PcmStream, TtsError>;

    /// Opens one streaming-input connection without sending any text.
    ///
    /// `None`, the default, means this provider only speaks through [`Self::synthesize`].
    ///
    /// # Errors
    /// Returns curated credential, transport or provider failures; none concern a reply.
    ///
    /// # Examples
    /// ```
    /// # use hamnava_audio::tts::{TtsProvider, VoiceId};
    /// # use hamnava_secrets::Secret;
    /// # async fn example(provider: &dyn TtsProvider, key: Secret) -> Result<(), hamnava_audio::TtsError> {
    /// let socket = provider.open_socket(key, VoiceId::parse("voice_1".into())?).await?;
    /// drop(socket); // Closes the connection; nothing was synthesized.
    /// # Ok(()) }
    /// ```
    async fn open_socket(
        &self,
        _key: Secret,
        _voice: VoiceId,
    ) -> Result<Option<Box<dyn SpeechSocket>>, TtsError> {
        Ok(None)
    }
}

/// Fixed-origin `ElevenLabs` adapter using the existing guarded process client.
pub struct ElevenLabsProvider {
    transport: Arc<dyn HttpTransport>,
}

impl ElevenLabsProvider {
    /// Wraps the process client without creating a second client or sending a request.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::tts::ElevenLabsProvider;
    /// let provider = ElevenLabsProvider::new(hamnava_net::NetClient::shared()?);
    /// # Ok::<(), hamnava_net::NetError>(())
    /// ```
    #[must_use]
    pub fn new(client: Arc<NetClient>) -> Self {
        Self {
            transport: Arc::new(GuardedTransport { client }),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum HttpMethod {
    Get,
    Post,
}

pub(super) struct WireRequest {
    pub(super) method: HttpMethod,
    pub(super) host: AllowedHost,
    pub(super) auth_header_name: &'static str,
    pub(super) key: Secret,
    pub(super) body: Option<Zeroizing<Vec<u8>>>,
}

pub(super) struct HttpReply {
    pub(super) status: u16,
    pub(super) content_type: Option<String>,
    pub(super) body: PcmStream,
}

#[async_trait]
pub(super) trait HttpTransport: Send + Sync {
    async fn send(&self, request: WireRequest) -> Result<HttpReply, TtsError>;
    /// Opens a socket at the request's URL; its method and body are not used.
    async fn open(&self, _request: WireRequest) -> Result<Opening, TtsError> {
        Err(TtsError::Network)
    }
}

pub(super) enum Opening {
    Open(Box<dyn WireSocket>),
    Refused(HttpReply),
}

pub(super) struct GuardedTransport {
    pub(super) client: Arc<NetClient>,
}

#[async_trait]
impl HttpTransport for GuardedTransport {
    async fn send(&self, request: WireRequest) -> Result<HttpReply, TtsError> {
        let headers = [(request.auth_header_name, request.key.expose())];
        let response = match request.method {
            HttpMethod::Get => self.client.get_with_headers(&request.host, &headers).await,
            HttpMethod::Post => {
                self.client
                    .post_json_with_headers(
                        &request.host,
                        request.body.as_deref().map_or(&[], Vec::as_slice),
                        &headers,
                    )
                    .await
            }
        }
        .map_err(transport_error)?;
        Ok(http_reply(response))
    }

    async fn open(&self, request: WireRequest) -> Result<Opening, TtsError> {
        let headers = [(request.auth_header_name, request.key.expose())];
        let reply = self
            .client
            .open_socket(&request.host, &headers)
            .await
            .map_err(socket_error)?;
        Ok(match reply {
            SocketReply::Open(socket) => Opening::Open(Box::new(socket)),
            SocketReply::Refused(response) => Opening::Refused(http_reply(response)),
        })
    }
}

fn http_reply(response: Response) -> HttpReply {
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|header| header.to_str().ok())
        .map(str::to_owned);
    let body = Box::pin(response.bytes_stream().map(|result| {
        result.map_err(|error| {
            if error.is_timeout() {
                TtsError::Timeout
            } else {
                TtsError::Network
            }
        })
    }));
    HttpReply {
        status,
        content_type,
        body,
    }
}

fn transport_error(error: NetError) -> TtsError {
    // Never retain/format URLs or raw source diagnostics in speech feedback.
    match error {
        NetError::Request(error) if error.is_timeout() => TtsError::Timeout,
        _ => TtsError::Network,
    }
}

#[derive(Serialize)]
struct SpeechBody<'text> {
    text: &'text str,
    model_id: &'static str,
}

#[derive(Deserialize)]
struct CatalogueBody {
    voices: Vec<RawVoice>,
    has_more: bool,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct RawVoice {
    voice_id: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    detail: Option<ErrorDetail>,
}
#[derive(Deserialize)]
struct ErrorDetail {
    status: Option<String>,
}

#[async_trait]
impl TtsProvider for ElevenLabsProvider {
    async fn voices(
        &self,
        key: Secret,
        next_page_token: Option<String>,
    ) -> Result<VoicePage, TtsError> {
        require_key(&key)?;
        if next_page_token
            .as_ref()
            .is_some_and(|token| token.is_empty() || token.len() > MAX_TOKEN_BYTES)
        {
            return Err(TtsError::Limit);
        }
        let mut url = url::Url::parse("https://api.elevenlabs.io/v2/voices")
            .map_err(|_| TtsError::Network)?;
        url.query_pairs_mut()
            .append_pair("page_size", "100")
            .append_pair("include_total_count", "false");
        if let Some(token) = next_page_token {
            url.query_pairs_mut().append_pair("next_page_token", &token);
        }
        let host = AllowedHost::parse(url.as_str(), &NetPolicy::elevenlabs())
            .map_err(|_| TtsError::Network)?;
        let reply = self
            .transport
            .send(WireRequest {
                method: HttpMethod::Get,
                host,
                auth_header_name: "xi-api-key",
                key,
                body: None,
            })
            .await?;
        let reply = success(reply).await?;
        let bytes = bounded_body(reply.body, CATALOGUE_BYTES).await?;
        let raw: CatalogueBody = serde_json::from_slice(&bytes).map_err(|_| TtsError::Rejected)?;
        if raw.voices.len() > MAX_PAGE_VOICES
            || raw
                .next_page_token
                .as_ref()
                .is_some_and(|token| token.len() > MAX_TOKEN_BYTES)
            || (raw.has_more && raw.next_page_token.as_ref().map_or(true, String::is_empty))
        {
            return Err(TtsError::Limit);
        }
        let voices = raw
            .voices
            .into_iter()
            .map(|raw| {
                let voice_id = VoiceId::parse(raw.voice_id)?;
                let name = raw
                    .name
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| voice_id.as_str().to_owned());
                Ok(VoiceChoice { voice_id, name })
            })
            .collect::<Result<Vec<_>, TtsError>>()?;
        Ok(VoicePage {
            voices,
            has_more: raw.has_more,
            next_page_token: raw.next_page_token,
        })
    }

    async fn synthesize(
        &self,
        key: Secret,
        voice: VoiceId,
        text: SpokenText,
    ) -> Result<PcmStream, TtsError> {
        require_key(&key)?;
        let url = format!(
            "https://api.elevenlabs.io/v1/text-to-speech/{}/stream?output_format=pcm_24000",
            voice.as_str()
        );
        let host =
            AllowedHost::parse(&url, &NetPolicy::elevenlabs()).map_err(|_| TtsError::Network)?;
        let body = Zeroizing::new(
            serde_json::to_vec(&SpeechBody {
                text: text.expose(),
                model_id: MODEL,
            })
            .map_err(|_| TtsError::Rejected)?,
        );
        drop(text);
        let reply = self
            .transport
            .send(WireRequest {
                method: HttpMethod::Post,
                host,
                auth_header_name: "xi-api-key",
                key,
                body: Some(body),
            })
            .await?;
        let reply = success(reply).await?;
        if reply.content_type.as_ref().is_some_and(|mime| {
            let mime = mime.to_ascii_lowercase();
            mime.contains("json") || mime.contains("html") || mime.starts_with("text/")
        }) {
            return Err(TtsError::MalformedAudio);
        }
        // The explicit output_format selects PCM; generic audio/mpeg MIME does not select a decoder.
        Ok(reply.body)
    }

    async fn open_socket(
        &self,
        key: Secret,
        voice: VoiceId,
    ) -> Result<Option<Box<dyn SpeechSocket>>, TtsError> {
        require_key(&key)?;
        // 180 s is the documented maximum: an early socket must outlast the user's question.
        let url = format!(
            "https://api.elevenlabs.io/v1/text-to-speech/{}/stream-input?model_id={MODEL}&output_format=pcm_24000&inactivity_timeout=180",
            voice.as_str()
        );
        let host =
            AllowedHost::parse(&url, &NetPolicy::elevenlabs()).map_err(|_| TtsError::Network)?;
        let opening = self
            .transport
            .open(WireRequest {
                method: HttpMethod::Get,
                host,
                auth_header_name: "xi-api-key",
                key,
                body: None,
            })
            .await?;
        match opening {
            Opening::Open(wire) => Ok(Some(Box::new(ElevenLabsSocket::new(wire)))),
            // Any ordinary response, even a successful one, is not a socket.
            Opening::Refused(reply) => success(reply).await.and(Err(TtsError::Network)),
        }
    }
}

fn require_key(key: &Secret) -> Result<(), TtsError> {
    if key.expose().trim().is_empty() {
        Err(TtsError::MissingKey)
    } else {
        Ok(())
    }
}

async fn bounded_body(mut stream: PcmStream, limit: usize) -> Result<Zeroizing<Vec<u8>>, TtsError> {
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if bytes
            .len()
            .checked_add(chunk.len())
            .map_or(true, |length| length > limit)
        {
            return Err(TtsError::Limit);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Recognized machine categories can be more specific than HTTP 401. Never forward
/// arbitrary status strings or response messages into errors, UI, or diagnostics.
pub(super) fn category(code: &str) -> Option<TtsError> {
    match code {
        "quota_exceeded" | "insufficient_credits" => Some(TtsError::RateLimited),
        "missing_permissions" => Some(TtsError::Permission),
        "detected_unusual_activity" => Some(TtsError::AccountRestricted),
        "paid_plan_required" | "subscription_required" => Some(TtsError::PlanRequired),
        _ => None,
    }
}

async fn success(reply: HttpReply) -> Result<HttpReply, TtsError> {
    if (200..300).contains(&reply.status) {
        return Ok(reply);
    }
    let status = reply.status;
    // An unreadable/oversized body still yields the known HTTP category, never echoed text.
    let code = bounded_body(reply.body, ERROR_BYTES)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ErrorEnvelope>(&bytes).ok())
        .and_then(|envelope| envelope.detail)
        .and_then(|detail| detail.status)
        .map(Zeroizing::new);
    if let Some(category) = code.as_ref().and_then(|code| category(code)) {
        return Err(category);
    }
    Err(match status {
        401 => TtsError::Auth,
        403 => TtsError::Permission,
        404 => TtsError::Unavailable,
        402 | 429 => TtsError::RateLimited,
        400 | 422 => TtsError::Rejected,
        _ => TtsError::Network,
    })
}

#[cfg(test)]
#[path = "elevenlabs_tests.rs"]
mod tests;
