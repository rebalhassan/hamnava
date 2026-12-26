use super::*;
use crate::tts::elevenlabs::{HttpMethod, HttpReply, HttpTransport, WireRequest};
use futures_util::{stream, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

struct Recorded {
    url: String,
    method: HttpMethod,
    auth_header_name: &'static str,
    auth: String,
    json: Option<Value>,
}

#[derive(Default)]
struct FakeTransport {
    replies: Mutex<VecDeque<HttpReply>>,
    requests: Mutex<Vec<Recorded>>,
}

#[async_trait::async_trait]
impl HttpTransport for FakeTransport {
    async fn send(&self, request: WireRequest) -> Result<HttpReply, TtsError> {
        self.requests.lock().unwrap().push(Recorded {
            url: request.host.url().as_str().to_owned(),
            method: request.method,
            auth_header_name: request.auth_header_name,
            auth: request.key.expose().to_owned(),
            json: request
                .body
                .as_ref()
                .map(|body| serde_json::from_slice(body).unwrap()),
        });
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .ok_or(TtsError::Worker)
    }
}

struct FakeAuth(Result<&'static str, TtsError>);

#[async_trait::async_trait]
impl CreditsAuth for FakeAuth {
    async fn bearer(&self) -> Result<Secret, TtsError> {
        self.0.map(|token| Secret::new(token.into()))
    }
    fn voice_url(&self) -> String {
        "https://abc.supabase.co/functions/v1/proxy/voice".into()
    }
}

fn reply(status: u16, content_type: &str, body: &[u8]) -> HttpReply {
    HttpReply {
        status,
        content_type: Some(content_type.into()),
        body: Box::pin(stream::iter([Ok(bytes::Bytes::from(body.to_vec()))])),
    }
}

fn provider(
    auth: Result<&'static str, TtsError>,
    replies: Vec<HttpReply>,
) -> (CreditsVoiceProvider, Arc<FakeTransport>) {
    let transport = Arc::new(FakeTransport {
        replies: Mutex::new(replies.into()),
        requests: Mutex::default(),
    });
    (
        CreditsVoiceProvider {
            transport: transport.clone(),
            auth: Arc::new(FakeAuth(auth)),
        },
        transport,
    )
}

fn ignored_key() -> Secret {
    Secret::new(String::new())
}

fn any_voice() -> VoiceId {
    VoiceId::parse("user_chosen_voice".into()).unwrap()
}

#[tokio::test]
async fn sends_only_text_with_bearer_to_voice_url() {
    let (provider, transport) = provider(
        Ok("token"),
        vec![reply(200, "application/octet-stream", &[1, 2])],
    );
    let audio: Vec<_> = provider
        .synthesize(
            ignored_key(),
            any_voice(),
            SpokenText::from_reply("Hello **there**.".into())
                .unwrap()
                .unwrap(),
        )
        .await
        .unwrap()
        .collect()
        .await;
    assert_eq!(audio.len(), 1);
    let requests = transport.requests.lock().unwrap();
    let request = requests.first().unwrap();
    assert_eq!(
        request.url,
        "https://abc.supabase.co/functions/v1/proxy/voice"
    );
    assert_eq!(request.method, HttpMethod::Post);
    assert_eq!(request.auth_header_name, "authorization");
    assert_eq!(request.auth, "Bearer token");
    assert_eq!(request.json, Some(json!({ "text": "Hello there." })));
    drop(requests);
}

#[tokio::test]
async fn voices_is_the_single_fixed_voice_without_io() {
    let (provider, transport) = provider(Ok("token"), vec![]);
    let page = provider.voices(ignored_key(), None).await.unwrap();
    assert_eq!(page.voices.len(), 1);
    assert_eq!(page.voices[0].voice_id.as_str(), CREDITS_VOICE_ID);
    assert_eq!(page.voices[0].name, "Hamnava");
    assert!(!page.has_more);
    assert!(transport.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn status_codes_map_to_credits_errors() {
    for (status, expected) in [
        (401, TtsError::CreditsSignedOut),
        (403, TtsError::CreditsSignedOut),
        (402, TtsError::CreditsExhausted),
        (429, TtsError::RateLimited),
        (400, TtsError::Rejected),
        (413, TtsError::Rejected),
        (502, TtsError::Network),
    ] {
        let (provider, _) = provider(Ok("token"), vec![reply(status, "application/json", b"{}")]);
        let result = provider
            .synthesize(ignored_key(), any_voice(), SpokenText::preview())
            .await;
        assert_eq!(result.err(), Some(expected), "status {status}");
    }
}

#[tokio::test]
async fn json_success_is_malformed_audio() {
    let (provider, _) = provider(Ok("token"), vec![reply(200, "application/json", b"{}")]);
    let result = provider
        .synthesize(ignored_key(), any_voice(), SpokenText::preview())
        .await;
    assert_eq!(result.err(), Some(TtsError::MalformedAudio));
}

#[tokio::test]
async fn signed_out_auth_fails_before_any_request() {
    let (provider, transport) = provider(Err(TtsError::CreditsSignedOut), vec![]);
    let result = provider
        .synthesize(ignored_key(), any_voice(), SpokenText::preview())
        .await;
    assert_eq!(result.err(), Some(TtsError::CreditsSignedOut));
    assert!(transport.requests.lock().unwrap().is_empty());
}

#[test]
fn credits_errors_have_curated_text_and_codes() {
    assert_eq!(
        TtsError::CreditsExhausted.to_string(),
        "Out of starter credits."
    );
    assert_eq!(
        TtsError::CreditsSignedOut.to_string(),
        "Sign in again in Settings to use starter credits."
    );
    assert_eq!(TtsError::CreditsExhausted.code(), "credits_exhausted");
    assert_eq!(TtsError::CreditsSignedOut.code(), "credits_signed_out");
}
