use super::*;
use crate::tts::{SpokenText, TtsError, VoiceId};
use futures_util::{stream, StreamExt};
use hamnava_secrets::Secret;
use serde_json::{json, Value};
use std::sync::Arc;
use std::{collections::VecDeque, sync::Mutex};

struct RecordedRequest {
    url: String,
    method: HttpMethod,
    auth_header_name: &'static str,
    key: String,
    json: Option<Value>,
}

struct RecordingTransport {
    replies: Mutex<VecDeque<Result<HttpReply, TtsError>>>,
    requests: Mutex<Vec<RecordedRequest>>,
}

#[async_trait::async_trait]
impl HttpTransport for RecordingTransport {
    async fn send(&self, request: WireRequest) -> Result<HttpReply, TtsError> {
        self.requests.lock().unwrap().push(RecordedRequest {
            url: request.host.url().as_str().to_owned(),
            method: request.method,
            auth_header_name: request.auth_header_name,
            key: request.key.expose().to_owned(),
            json: request
                .body
                .as_ref()
                .map(|body| serde_json::from_slice(body).unwrap()),
        });
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Err(TtsError::Worker))
    }
}

fn provider(
    replies: Vec<Result<HttpReply, TtsError>>,
) -> (ElevenLabsProvider, Arc<RecordingTransport>) {
    let transport = Arc::new(RecordingTransport {
        replies: Mutex::new(replies.into()),
        requests: Mutex::new(Vec::new()),
    });
    (
        ElevenLabsProvider {
            transport: transport.clone(),
        },
        transport,
    )
}

fn reply(status: u16, content_type: &str, body: Vec<u8>) -> HttpReply {
    HttpReply {
        status,
        content_type: Some(content_type.into()),
        body: Box::pin(stream::iter([Ok(bytes::Bytes::from(body))])),
    }
}

fn catalogue(value: Value) -> HttpReply {
    let body = serde_json::to_vec(&value).unwrap();
    // Consume the fixture before constructing the streamed response; retain only wire bytes.
    drop(value);
    reply(200, "application/json", body)
}

fn key() -> Secret {
    Secret::new("TEST_ONLY_API_KEY".into())
}
fn voice() -> VoiceId {
    VoiceId::parse("voice_1".into()).unwrap()
}
fn prose() -> SpokenText {
    SpokenText::from_reply("Hello **there**.\n\n```\nDO_NOT_SPEAK_ENVELOPE\n```".into())
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn only_normalized_text_and_fixed_model_are_sent() {
    let (provider, transport) = provider(vec![Ok(reply(200, "audio/mpeg", vec![0, 0]))]);
    let mut pcm = provider.synthesize(key(), voice(), prose()).await.unwrap();
    assert_eq!(pcm.next().await.unwrap().unwrap().as_ref(), &[0, 0]);
    assert!(pcm.next().await.is_none());
    let requests = transport.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let request = requests.first().unwrap();
    assert_eq!(
        request.url,
        "https://api.elevenlabs.io/v1/text-to-speech/voice_1/stream?output_format=pcm_24000"
    );
    assert_eq!(request.method, HttpMethod::Post);
    assert_eq!(request.auth_header_name, "xi-api-key");
    assert_eq!(request.key, "TEST_ONLY_API_KEY");
    assert_eq!(
        request.json,
        Some(json!({"text":"Hello there.","model_id":"eleven_flash_v2_5"}))
    );
    assert_eq!(request.json.as_ref().unwrap().as_object().unwrap().len(), 2);
    drop(requests);
}

#[tokio::test]
async fn catalogue_uses_has_more_and_encoded_token() {
    let (provider, transport) = provider(vec![
        Ok(catalogue(
            json!({"voices":[{"voice_id":"voice_1","name":"One","preview_url":"https://evil.test/preview.mp3"}],"has_more":true,"next_page_token":"next/?&中#","total_count":1}),
        )),
        Ok(catalogue(
            json!({"voices":[{"voice_id":"voice_2","name":"Two"}],"has_more":false,"total_count":999}),
        )),
    ]);
    let page = provider.voices(key(), None).await.unwrap();
    assert!(page.has_more);
    assert_eq!(page.next_page_token.as_deref(), Some("next/?&中#"));
    assert_eq!(page.voices.first().unwrap().name, "One");
    let last = provider.voices(key(), page.next_page_token).await.unwrap();
    assert!(!last.has_more);
    let requests = transport.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].url,
        "https://api.elevenlabs.io/v2/voices?page_size=100&include_total_count=false"
    );
    assert_eq!(requests[1].url, "https://api.elevenlabs.io/v2/voices?page_size=100&include_total_count=false&next_page_token=next%2F%3F%26%E4%B8%AD%23");
    assert!(requests
        .iter()
        .all(|request| request.method == HttpMethod::Get
            && request.json.is_none()
            && request.auth_header_name == "xi-api-key"));
    drop(requests);
}

#[tokio::test]
async fn catalogue_accepts_extra_defaults_and_optional_names() {
    let voices: Vec<_> = (0..200).map(|index| json!({"voice_id":format!("voice_{index}"),"name":null,"category":"premade","labels":{"language":"en"},"preview_url":"https://evil.test/file","is_owner":false,"available_for_tiers":["starter"]})).collect();
    let (provider, transport) = provider(vec![Ok(catalogue(
        json!({"voices":voices,"has_more":false,"future_metadata":"ignored"}),
    ))]);
    let page = provider.voices(key(), None).await.unwrap();
    assert_eq!(page.voices.len(), 200);
    assert_eq!(page.voices.first().unwrap().name, "voice_0");
    assert_eq!(transport.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn catalogue_limits_fail_closed() {
    let voices: Vec<_> = (0..201)
        .map(|index| json!({"voice_id":format!("voice_{index}")}))
        .collect();
    let cases = vec![
        catalogue(json!({"voices":voices,"has_more":false})),
        reply(200, "application/json", vec![b'x'; 1_048_577]),
        catalogue(json!({"voices":[],"has_more":true})),
        catalogue(json!({"voices":[],"has_more":true,"next_page_token":""})),
        catalogue(json!({"voices":[],"has_more":true,"next_page_token":"x".repeat(2049)})),
        catalogue(json!({"voices":[{"voice_id":"../escape"}],"has_more":false})),
    ];
    for response in cases {
        let (provider, transport) = provider(vec![Ok(response)]);
        assert!(provider.voices(key(), None).await.is_err());
        assert_eq!(transport.requests.lock().unwrap().len(), 1);
    }
    let (provider, transport) = provider(vec![]);
    assert_eq!(
        provider.voices(key(), Some("x".repeat(2049))).await.err(),
        Some(TtsError::Limit)
    );
    assert!(transport.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn provider_failures_never_become_audio() {
    for (status, expected) in [
        (401, TtsError::Auth),
        (403, TtsError::Permission),
        (404, TtsError::Unavailable),
        (402, TtsError::RateLimited),
        (429, TtsError::RateLimited),
        (422, TtsError::Rejected),
        (500, TtsError::Network),
        (302, TtsError::Network),
    ] {
        let (provider, transport) = provider(vec![Ok(reply(
            status,
            "application/json",
            br#"{"detail":{"message":"DO_NOT_SPEAK_OR_LOG_REPLY_TEST_ONLY_API_KEY"}}"#.to_vec(),
        ))]);
        let error = provider
            .synthesize(key(), voice(), prose())
            .await
            .err()
            .unwrap();
        assert_eq!(error, expected);
        assert!(!format!("{error:?} {error}").contains("DO_NOT_SPEAK_OR_LOG"));
        assert!(!format!("{error:?} {error}").contains("TEST_ONLY_API_KEY"));
        assert_eq!(transport.requests.lock().unwrap().len(), 1);
    }
    for content_type in ["application/json; charset=utf-8", "text/html", "TEXT/PLAIN"] {
        let (provider, _) = provider(vec![Ok(reply(
            200,
            content_type,
            b"invalid audio".to_vec(),
        ))]);
        assert_eq!(
            provider.synthesize(key(), voice(), prose()).await.err(),
            Some(TtsError::MalformedAudio)
        );
    }
}

#[tokio::test]
async fn quota_code_is_whitelisted_without_exposing_message() {
    for code in ["quota_exceeded", "insufficient_credits"] {
        let (provider, _) = provider(vec![Ok(reply(
            400,
            "application/json",
            serde_json::to_vec(&json!({"detail":{"status":code,"message":"SECRET_REPLY"}}))
                .unwrap(),
        ))]);
        assert_eq!(
            provider.synthesize(key(), voice(), prose()).await.err(),
            Some(TtsError::RateLimited)
        );
    }
    let (provider, _) = provider(vec![Ok(reply(401, "application/json", vec![b'x'; 16_385]))]);
    assert_eq!(
        provider.synthesize(key(), voice(), prose()).await.err(),
        Some(TtsError::Auth)
    );
}

#[tokio::test]
async fn guarded_get_and_post_send_identical_api_key_headers_on_the_wire() {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut requests = Vec::new();
        while requests.len() < 2 {
            assert!(Instant::now() < deadline, "loopback request did not arrive");
            let (mut socket, _) = match listener.accept() {
                Ok(socket) => socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(error) => panic!("loopback accept failed: {error}"),
            };
            // BSD/macOS accepted sockets inherit the listener's O_NONBLOCK.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut header = Vec::new();
            while !header.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                assert!(header.len() < 16_384);
                let mut byte = [0];
                socket.read_exact(&mut byte).unwrap();
                header.push(byte[0]);
            }
            // Consume this synthetic request's complete body before closing the connection.
            let header = String::from_utf8(header).unwrap().to_ascii_lowercase();
            let length = header
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |length| length.parse::<usize>().unwrap());
            assert!(length < 1024);
            socket.read_exact(&mut vec![0; length]).unwrap();
            requests.push(header);
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .unwrap();
        }
        requests
    });
    let transport = GuardedTransport {
        client: Arc::new(NetClient::new().unwrap()),
    };
    let policy = NetPolicy::new(Some(&base)).unwrap();
    for method in [HttpMethod::Get, HttpMethod::Post] {
        let reply = transport
            .send(WireRequest {
                method,
                host: AllowedHost::parse(&base, &policy).unwrap(),
                auth_header_name: "xi-api-key",
                key: key(),
                body: (method == HttpMethod::Post).then(|| Zeroizing::new(b"{}".to_vec())),
            })
            .await
            .unwrap();
        assert_eq!(reply.status, 200);
        bounded_body(reply.body, 16).await.unwrap();
    }
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("get "));
    assert!(requests[1].starts_with("post "));
    for header in requests {
        assert!(header
            .lines()
            .any(|line| line == "xi-api-key: test_only_api_key"));
        assert!(!header.contains("authorization:"));
    }
}

#[tokio::test]
async fn authorization_detail_distinguishes_account_policy_from_invalid_keys() {
    for (detail, expected) in [
        ("invalid_api_key", "auth"),
        ("missing_permissions", "permission"),
        ("detected_unusual_activity", "account_restricted"),
        ("paid_plan_required", "plan_required"),
        ("subscription_required", "plan_required"),
        ("unknown_SECRET_REPLY_TEST_ONLY_API_KEY", "auth"),
    ] {
        let (provider, transport) = provider(vec![Ok(reply(
            401,
            "application/json",
            serde_json::to_vec(
                &json!({"detail":{"status":detail,"message":"SECRET_REPLY_TEST_ONLY_API_KEY"}}),
            )
            .unwrap(),
        ))]);
        let error = provider
            .synthesize(key(), voice(), prose())
            .await
            .err()
            .unwrap();
        assert_eq!(error.code(), expected);
        assert!(!format!("{error:?} {error}").contains("SECRET_REPLY"));
        assert!(!format!("{error:?} {error}").contains("TEST_ONLY_API_KEY"));
        assert_eq!(transport.requests.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn timeout_and_stream_failure_are_typed_without_retry() {
    let (provider, transport) = provider(vec![Err(TtsError::Timeout)]);
    assert_eq!(
        provider.synthesize(key(), voice(), prose()).await.err(),
        Some(TtsError::Timeout)
    );
    assert_eq!(transport.requests.lock().unwrap().len(), 1);
    let response = HttpReply {
        status: 200,
        content_type: None,
        body: Box::pin(stream::iter([
            Ok(bytes::Bytes::from_static(&[0, 0])),
            Err(TtsError::Network),
        ])),
    };
    let (provider, transport) = self::provider(vec![Ok(response)]);
    let mut stream = provider.synthesize(key(), voice(), prose()).await.unwrap();
    assert!(stream.next().await.unwrap().is_ok());
    assert_eq!(stream.next().await.unwrap().err(), Some(TtsError::Network));
    assert_eq!(transport.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn missing_key_never_constructs_a_paid_or_catalogue_request() {
    let (provider, transport) = provider(vec![]);
    assert_eq!(
        provider
            .synthesize(Secret::new(String::new()), voice(), prose())
            .await
            .err(),
        Some(TtsError::MissingKey)
    );
    assert_eq!(
        provider.voices(Secret::new("   ".into()), None).await.err(),
        Some(TtsError::MissingKey)
    );
    assert!(transport.requests.lock().unwrap().is_empty());
}

struct SocketTransport {
    refusal: Mutex<Option<HttpReply>>,
    urls: Mutex<Vec<(String, &'static str, String)>>,
}
#[async_trait::async_trait]
impl HttpTransport for SocketTransport {
    async fn send(&self, _: WireRequest) -> Result<HttpReply, TtsError> {
        panic!("opening a socket never sends a speech request")
    }
    async fn open(&self, request: WireRequest) -> Result<Opening, TtsError> {
        assert!(request.body.is_none());
        self.urls.lock().unwrap().push((
            request.host.url().as_str().to_owned(),
            request.auth_header_name,
            request.key.expose().to_owned(),
        ));
        let refusal = self.refusal.lock().unwrap().take();
        Ok(refusal.map_or_else(|| Opening::Open(Box::new(SilentWire)), Opening::Refused))
    }
}
struct SilentWire;
#[async_trait::async_trait]
impl WireSocket for SilentWire {
    async fn send(&mut self, _: Zeroizing<String>) -> Result<(), TtsError> {
        panic!("opening a socket never sends a message")
    }
    async fn next(&mut self) -> Result<Option<String>, TtsError> {
        Ok(None)
    }
}

#[tokio::test]
async fn a_socket_opens_at_the_fixed_url_with_a_header_key_and_no_message() {
    let transport = Arc::new(SocketTransport {
        refusal: Mutex::new(None),
        urls: Mutex::new(Vec::new()),
    });
    let provider = ElevenLabsProvider {
        transport: transport.clone(),
    };
    assert!(provider
        .open_socket(key(), voice())
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        *transport.urls.lock().unwrap(),
        [(
            "https://api.elevenlabs.io/v1/text-to-speech/voice_1/stream-input?model_id=eleven_flash_v2_5&output_format=pcm_24000&inactivity_timeout=180".to_owned(),
            "xi-api-key",
            "TEST_ONLY_API_KEY".to_owned(),
        )]
    );
    assert_eq!(
        provider
            .open_socket(Secret::new(" ".into()), voice())
            .await
            .err(),
        Some(TtsError::MissingKey)
    );
    assert_eq!(transport.urls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_refused_socket_keeps_the_http_error_categories() {
    for (status, expected) in [
        (401, TtsError::Auth),
        (404, TtsError::Unavailable),
        (200, TtsError::Network),
    ] {
        let provider = ElevenLabsProvider {
            transport: Arc::new(SocketTransport {
                refusal: Mutex::new(Some(reply(
                    status,
                    "application/json",
                    br#"{"detail":{"message":"SECRET_REPLY"}}"#.to_vec(),
                ))),
                urls: Mutex::new(Vec::new()),
            }),
        };
        assert_eq!(
            provider.open_socket(key(), voice()).await.err(),
            Some(expected)
        );
    }
}
