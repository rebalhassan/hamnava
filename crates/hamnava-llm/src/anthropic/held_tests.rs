//! Held requests against a loopback server that records what it receives.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt as _;
use hamnava_net::{NetClient, NetPolicy};
use hamnava_secrets::{NullSecretStore, Secret, SecretKey, SecretStore as _};
use serde_json::Value;

use super::*;
use crate::provider::{finish_or_complete, Provider};
use crate::types::ToolDef;

const LIMIT: Duration = Duration::from_secs(10);
const REPLY: &str = concat!(
    "event: message_start\ndata: {\"message\":{\"id\":\"m1\"}}\n\n",
    "event: content_block_delta\ndata: {\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
    "event: message_stop\ndata: {}\n\n",
);
const BROKEN_REPLY: &str = concat!(
    "event: message_start\ndata: {\"message\":{\"id\":\"m1\"}}\n\n",
    "event: error\ndata: {\"error\":{\"type\":\"overloaded_error\",\"message\":\"busy\"}}\n\n",
);
const REFUSAL: &str = r#"{"error":{"type":"credits_exhausted","message":"x"}}"#;

/// What the server does with one connection.
#[derive(Clone, Copy)]
enum Answer {
    /// Waits for the whole request, then sends this status and body.
    Whole(u16, &'static str),
    /// Sends this status and body as soon as part of the request arrived.
    Early(u16, &'static str),
    /// Closes the connection as soon as part of the request arrived.
    Reset,
}

#[derive(Clone, Default, Debug)]
struct Received {
    headers: String,
    body: Vec<u8>,
    /// The request ended properly.
    complete: bool,
    /// The client closed the connection.
    closed: bool,
}

impl Received {
    fn json(&self) -> Value {
        assert!(self.complete, "request never completed");
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct Server {
    url: String,
    received: Arc<Mutex<Vec<Received>>>,
}

fn decode(raw: &[u8]) -> Received {
    let Some(split) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Received::default();
    };
    let headers = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let mut rest = &raw[split + 4..];
    let mut request = Received::default();
    if headers.contains("transfer-encoding: chunked") {
        while let Some(line) = rest.windows(2).position(|window| window == b"\r\n") {
            let size =
                usize::from_str_radix(std::str::from_utf8(&rest[..line]).unwrap(), 16).unwrap();
            let Some(chunk) = rest.get(line + 2..line + 2 + size) else {
                break;
            };
            request.body.extend_from_slice(chunk);
            if size == 0 {
                request.complete = true;
                break;
            }
            rest = rest.get(line + 4 + size..).unwrap_or_default();
        }
    } else {
        let length: usize = headers
            .split("content-length: ")
            .nth(1)
            .and_then(|value| value.lines().next())
            .unwrap()
            .parse()
            .unwrap();
        request.body = rest.to_vec();
        request.complete = rest.len() >= length;
    }
    request.headers = headers;
    request
}

fn serve(mut socket: TcpStream, answer: Answer, update: impl Fn(Received)) {
    socket.set_read_timeout(Some(LIMIT)).unwrap();
    let (mut raw, mut chunk, mut answered) = (Vec::new(), vec![0; 65_536], false);
    loop {
        let count = socket.read(&mut chunk).unwrap_or(0);
        raw.extend_from_slice(&chunk[..count]);
        assert!(raw.len() < 4_000_000);
        let mut request = decode(&raw);
        request.closed = count == 0;
        update(request.clone());
        if count == 0 {
            return;
        }
        let (status, body) = match answer {
            Answer::Whole(status, body) if request.complete => (status, body),
            Answer::Early(status, body) if !request.body.is_empty() => (status, body),
            Answer::Reset if !request.body.is_empty() => return,
            _ => continue,
        };
        if !answered {
            answered = true;
            let length = body.len();
            // The client may already have gone away; that is its right.
            let _ = write!(
                socket,
                "HTTP/1.1 {status} X\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
            );
        }
    }
}

impl Server {
    /// Answers the first connections with `answers`, later ones with [`REPLY`].
    fn start(answers: &[Answer]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let (log, answers) = (Arc::clone(&received), answers.to_vec());
        std::thread::spawn(move || {
            for (index, socket) in listener.incoming().take(8).enumerate() {
                let answer = answers
                    .get(index)
                    .copied()
                    .unwrap_or(Answer::Whole(200, REPLY));
                log.lock().unwrap().push(Received::default());
                let log = Arc::clone(&log);
                std::thread::spawn(move || {
                    serve(socket.unwrap(), answer, |request| {
                        log.lock().unwrap()[index] = request;
                    });
                });
            }
        });
        Self { url, received }
    }

    fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    async fn wait_for(&self, what: impl Fn(&[Received]) -> bool + Send + Sync) -> Vec<Received> {
        tokio::time::timeout(LIMIT, async {
            loop {
                let received = self.received();
                if what(&received) {
                    return received;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the server never saw what the test waits for")
    }

    /// Waits until the first request's body starts with all of `head`.
    async fn wait_for_head(&self, head: &[u8]) {
        self.wait_for(|all| {
            all.first()
                .is_some_and(|first| first.body.starts_with(head))
        })
        .await;
    }

    fn direct(&self) -> AnthropicProvider {
        let secrets = NullSecretStore::new();
        secrets
            .set(SecretKey::AnthropicApiKey, &Secret::new("key".into()))
            .unwrap();
        let url = format!("{}/v1/messages", self.url);
        AnthropicProvider {
            model: "claude-opus-5".into(),
            effort: "low".into(),
            net: Arc::new(NetClient::new().unwrap()),
            policy: Arc::new(NetPolicy::custom_endpoint(&url).unwrap()),
            secrets: Arc::new(secrets),
            route: Route::Direct { url },
        }
    }

    fn credits(&self) -> AnthropicProvider {
        let secrets = Arc::new(NullSecretStore::new());
        let session = serde_json::json!({
            "access_token": "token", "refresh_token": "r",
            "expires_at": u64::MAX, "email": "me@example.com",
        });
        secrets
            .set(SecretKey::AccountSession, &Secret::new(session.to_string()))
            .unwrap();
        let net = Arc::new(NetClient::new().unwrap());
        let account = hamnava_account::AccountClient::new(
            hamnava_account::Project::new(&self.url, "anon"),
            Arc::clone(&net),
            secrets.clone(),
        )
        .unwrap();
        let policy = Arc::new(NetPolicy::custom_endpoint(&account.proxy_url()).unwrap());
        AnthropicProvider::credits(Arc::new(account), net, policy, secrets)
    }
}

fn picture(bytes: usize) -> ImagePayload {
    ImagePayload {
        jpeg_bytes: vec![7; bytes],
        width: 4,
        height: 4,
    }
}

fn request() -> ChatRequest {
    ChatRequest {
        system_prompt: "you are hamnava".into(),
        memory_context: Some("memory".into()),
        user_turn: "what is \"this\"?".into(),
        image: Some(picture(300)),
        tool_schema: Some(vec![ToolDef {
            name: "observe".into(),
            description: "Look".into(),
            input_schema: serde_json::json!({"type": "object"}),
        }]),
        max_tokens: 256,
    }
}

const fn quick() -> Pacing {
    Pacing {
        keep_alive: Duration::from_millis(20),
        longest_hold: LIMIT,
    }
}

async fn held(provider: &AnthropicProvider, req: &ChatRequest) -> Box<HeldRequest> {
    Box::new(
        hold(provider, &ChatPrefix::of(req), quick())
            .await
            .unwrap_or_else(|error| panic!("hold failed: {error}")),
    )
}

/// Waits until the open request has an answer or an error.
async fn wait_until_ended(prepared: &HeldRequest) {
    let request = &prepared.open.as_ref().unwrap().request;
    tokio::time::timeout(LIMIT, async {
        while !request.is_finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

fn head_of(provider: &AnthropicProvider, req: &ChatRequest) -> Vec<u8> {
    body::head(&provider.model, &provider.effort, &ChatPrefix::of(req)).unwrap()
}

type Reply = Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError>;

/// The reply's text; panics if anything in it failed.
async fn text(reply: Reply) -> String {
    let events: Vec<_> = reply.expect("reply starts").collect().await;
    events
        .into_iter()
        .filter_map(|event| match event.expect("reply continues") {
            ChatEvent::TextDelta { text } => Some(text),
            _ => None,
        })
        .collect()
}

/// The bytes an ordinary `complete` sends for `req`.
async fn ordinary_body(req: &ChatRequest, credits: bool) -> Vec<u8> {
    let server = Server::start(&[]);
    let provider = if credits {
        server.credits()
    } else {
        server.direct()
    };
    assert_eq!(text(provider.complete(req.clone()).await).await, "hello");
    server.received()[0].body.clone()
}

/// Asserts that the held request was abandoned and one ordinary one sent.
async fn assert_fell_back(server: &Server, req: &ChatRequest, credits: bool) {
    let received = server.wait_for(|all| all.len() == 2).await;
    assert!(received[1].headers.contains("content-length: "));
    assert!(!received[1].headers.contains(RESERVE_BYTES_HEADER));
    assert!(received[1].complete);
    assert_eq!(received[1].body, ordinary_body(req, credits).await);
}

#[tokio::test]
async fn both_routes_send_the_ordinary_bytes_with_only_spaces_added() {
    for credits in [false, true] {
        let server = Server::start(&[]);
        let provider = if credits {
            server.credits()
        } else {
            server.direct()
        };
        let req = request();
        let head = head_of(&provider, &req);
        let prepared = held(&provider, &req).await;

        // Everything known arrives, then spaces, before `finish` is called.
        let spaced = [head.clone(), b"   ".to_vec()].concat();
        server.wait_for_head(&spaced).await;
        assert!(!server.received()[0].complete);

        assert_eq!(text(prepared.finish(req.clone()).await).await, "hello");
        let received = server.received();
        assert_eq!(received.len(), 1);
        let ordinary = ordinary_body(&req, credits).await;
        assert_eq!(
            received[0].json(),
            serde_json::from_slice::<Value>(&ordinary).unwrap()
        );
        let (sent_head, rest) = received[0].body.split_at(head.len());
        let tail = &rest[rest.iter().position(|byte| *byte != b' ').unwrap()..];
        assert_eq!([sent_head, tail].concat(), ordinary);

        let headers = &received[0].headers;
        assert!(headers.contains("anthropic-version: 2023-06-01"));
        if credits {
            assert!(headers.contains("authorization: bearer token"));
            let promise = format!("{RESERVE_BYTES_HEADER}: {}", head.len() + 65_536);
            assert!(headers.contains(&promise), "{headers}");
        } else {
            assert!(headers.contains("x-api-key: key"));
            assert!(!headers.contains(RESERVE_BYTES_HEADER));
        }
    }
}

#[tokio::test]
async fn an_image_can_follow_and_only_the_first_counts() {
    let server = Server::start(&[]);
    let provider = server.direct();
    let req = request();
    let mut without_image = req.clone();
    without_image.image = None;
    let mut prepared = held(&provider, &without_image).await;
    prepared.send_image(&picture(300)).await;
    prepared.send_image(&picture(5)).await;
    assert_eq!(text(prepared.finish(req.clone()).await).await, "hello");
    let received = server.received();
    assert_eq!(received.len(), 1);
    let ordinary = ordinary_body(&req, false).await;
    assert_eq!(
        received[0].json(),
        serde_json::from_slice::<Value>(&ordinary).unwrap()
    );
}

#[tokio::test]
async fn any_difference_sends_one_ordinary_request_instead() {
    let changes: [fn(&mut ChatRequest); 7] = [
        |req| req.system_prompt.push('!'),
        |req| req.max_tokens += 1,
        |req| req.tool_schema = None,
        |req| req.tool_schema.as_mut().unwrap()[0].input_schema = serde_json::json!({}),
        |req| req.image = None,
        |req| req.image.as_mut().unwrap().jpeg_bytes[299] = 8,
        |req| req.image = Some(picture(301)),
    ];
    for change in changes {
        let server = Server::start(&[]);
        let provider = server.direct();
        let prepared = held(&provider, &request()).await;
        let head = head_of(&provider, &request());
        server.wait_for_head(&head).await;
        let mut req = request();
        change(&mut req);

        assert_eq!(text(prepared.finish(req.clone()).await).await, "hello");

        assert_fell_back(&server, &req, false).await;
        let received = server.wait_for(|all| all[0].closed).await;
        assert!(!received[0].complete);
        assert_eq!(received.len(), 2);
    }
}

#[tokio::test]
async fn an_image_that_was_never_sent_is_a_difference() {
    let server = Server::start(&[]);
    let mut without_image = request();
    without_image.image = None;
    let prepared = held(&server.direct(), &without_image).await;
    server.wait_for_head(b"{").await;
    assert_eq!(text(prepared.finish(request()).await).await, "hello");
    assert_fell_back(&server, &request(), false).await;
}

#[tokio::test]
async fn a_reset_during_the_hold_falls_back() {
    let server = Server::start(&[Answer::Reset]);
    let prepared = held(&server.direct(), &request()).await;
    wait_until_ended(&prepared).await;
    assert_eq!(text(prepared.finish(request()).await).await, "hello");
    assert_fell_back(&server, &request(), false).await;
}

#[tokio::test]
async fn an_early_error_answer_falls_back_whatever_its_status() {
    for (credits, status) in [(true, 402), (true, 413), (true, 429), (false, 401)] {
        let server = Server::start(&[Answer::Early(status, REFUSAL)]);
        let provider = if credits {
            server.credits()
        } else {
            server.direct()
        };
        let prepared = held(&provider, &request()).await;
        wait_until_ended(&prepared).await;
        assert_eq!(text(prepared.finish(request()).await).await, "hello");
        assert_fell_back(&server, &request(), credits).await;
    }
}

#[tokio::test]
async fn a_refused_reservation_falls_back_even_when_the_answer_comes_late() {
    for status in [402, 413] {
        let server = Server::start(&[Answer::Whole(status, REFUSAL)]);
        let prepared = held(&server.credits(), &request()).await;
        assert_eq!(text(prepared.finish(request()).await).await, "hello");
        assert_fell_back(&server, &request(), true).await;
    }
}

#[tokio::test]
async fn the_ordinary_request_is_tried_once_and_its_error_is_the_turns() {
    let refuse = Answer::Whole(402, REFUSAL);
    let server = Server::start(&[refuse, refuse]);
    let prepared = held(&server.credits(), &request()).await;
    assert!(matches!(
        prepared.finish(request()).await.err(),
        Some(ProviderError::Refused(message)) if message.contains("out of starter credits")
    ));
    assert_eq!(server.received().len(), 2);
}

#[tokio::test]
async fn an_error_after_the_whole_request_is_an_ordinary_provider_error() {
    const LIMITED: &str = r#"{"error":{"type":"rate_limit_error","message":"x"}}"#;
    let server = Server::start(&[Answer::Whole(429, LIMITED)]);
    let prepared = held(&server.direct(), &request()).await;
    assert!(matches!(
        prepared.finish(request()).await.err(),
        Some(ProviderError::RateLimit { .. })
    ));
    assert_eq!(server.received().len(), 1);

    let server = Server::start(&[Answer::Whole(200, BROKEN_REPLY)]);
    let prepared = held(&server.credits(), &request()).await;
    let events: Vec<_> = prepared.finish(request()).await.unwrap().collect().await;
    assert!(matches!(
        events.last(),
        Some(Err(ProviderError::Network(_)))
    ));
    assert_eq!(server.received().len(), 1);
}

#[tokio::test]
async fn dropping_a_prepared_request_abandons_it_unfinished() {
    let server = Server::start(&[]);
    let prepared = held(&server.direct(), &request()).await;
    server.wait_for_head(b"{").await;
    drop(prepared);
    let received = server.wait_for(|all| all[0].closed).await;
    assert!(!received[0].complete);
    assert_eq!(received.len(), 1);
}

#[tokio::test]
async fn a_hold_that_lasts_too_long_is_given_up() {
    let server = Server::start(&[]);
    let pacing = Pacing {
        keep_alive: Duration::from_millis(20),
        longest_hold: Duration::from_millis(100),
    };
    let prepared = hold(&server.direct(), &ChatPrefix::of(&request()), pacing)
        .await
        .unwrap_or_else(|error| panic!("hold failed: {error}"));
    let received = server
        .wait_for(|all| all.first().is_some_and(|first| first.closed))
        .await;
    assert!(!received[0].complete);
    assert_eq!(
        text(Box::new(prepared).finish(request()).await).await,
        "hello"
    );
    assert_fell_back(&server, &request(), false).await;
}

#[tokio::test]
async fn nothing_longer_than_the_promise_is_sent_to_the_proxy() {
    // An image that was not known when the size was promised.
    let mut req = request();
    req.image = None;
    let server = Server::start(&[]);
    let mut prepared = held(&server.credits(), &req).await;
    server.wait_for_head(b"{").await;
    req.image = Some(picture(60_000));
    prepared.send_image(&picture(60_000)).await;
    // The reservation is released at once, not when the turn is submitted.
    let received = server.wait_for(|all| all[0].closed).await;
    assert!(!received[0].complete);
    assert_eq!(text(prepared.finish(req.clone()).await).await, "hello");
    assert_fell_back(&server, &req, true).await;

    // Words that are too long.
    let mut req = request();
    let server = Server::start(&[]);
    let prepared = held(&server.credits(), &req).await;
    server.wait_for_head(b"{").await;
    req.user_turn = "a".repeat(65_536);
    assert_eq!(text(prepared.finish(req.clone()).await).await, "hello");
    assert_fell_back(&server, &req, true).await;
}

#[tokio::test]
async fn prepare_reuses_the_request_and_is_none_without_a_credential() {
    let server = Server::start(&[]);
    let provider = server.direct();
    let prepared = provider.prepare(ChatPrefix::of(&request())).await;
    assert!(prepared.is_some());
    let reply = finish_or_complete(&provider, prepared, request()).await;
    assert_eq!(text(reply).await, "hello");
    assert_eq!(server.received().len(), 1);

    let mut provider = server.direct();
    provider.secrets = Arc::new(NullSecretStore::new());
    assert!(provider.prepare(ChatPrefix::of(&request())).await.is_none());
    assert_eq!(server.received().len(), 1);
}
