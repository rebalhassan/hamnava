use std::path::Path;
use std::sync::Arc;

use hamnava_core::{CorrelationId, ErrorKind, MessageId};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

const NOWHERE: &str = "http://127.0.0.1:9";

fn open(dir: &Path) -> Telemetry {
    Telemetry::open("phc_test", NOWHERE, dir.to_path_buf())
}

fn to(state: SessionState) -> CoreEvent {
    CoreEvent::StateChanged {
        from: SessionState::Idle,
        to: state,
    }
}

fn step(tool: &str, outcome: StepOutcome) -> CoreEvent {
    CoreEvent::AgentStep {
        step: 1,
        tool: tool.to_owned(),
        outcome,
    }
}

fn failed(kind: ErrorKind) -> CoreEvent {
    CoreEvent::Failed {
        correlation_id: CorrelationId::new(),
        kind,
        user_message: "secret".to_owned(),
    }
}

fn crash() -> ErrorReport {
    ErrorReport {
        kind: "panic".to_owned(),
        module: "hamnava".to_owned(),
        frames: vec!["src/lib.rs:7".to_owned()],
        code: None,
        os_error: None,
        handled: false,
    }
}

/// Accepts one request, answers `status`, and returns the JSON body.
async fn receive(listener: tokio::net::TcpListener, status: u16) -> Value {
    let (mut socket, _) = listener.accept().await.unwrap();
    let mut request = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let read = socket.read(&mut chunk).await.unwrap();
        request.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&request).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length: usize = head
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length: ")
                    .and_then(|length| length.parse().ok())
            })
            .unwrap();
        if body.len() >= length {
            assert!(head.starts_with("POST /batch/ "), "{head}");
            let reply = format!("HTTP/1.1 {status} X\r\ncontent-length: 0\r\n\r\n");
            socket.write_all(reply.as_bytes()).await.unwrap();
            return serde_json::from_str(body).unwrap();
        }
    }
}

async fn local_server() -> (tokio::net::TcpListener, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    (listener, host)
}

#[tokio::test]
async fn events_are_sent_anonymously() {
    let dir = tempfile::tempdir().unwrap();
    let (listener, host) = local_server().await;
    let telemetry = Telemetry::open("phc_test", &host, dir.path().to_path_buf());
    telemetry.capture("app_ready", &json!({ "a": 1 }));
    let (sent, body) = tokio::join!(telemetry.flush(), receive(listener, 200));
    assert!(sent);
    assert_eq!(body["api_key"], "phc_test");
    let event = &body["batch"][0];
    assert_eq!(event["event"], "app_ready");
    let properties = &event["properties"];
    assert_eq!(properties["a"], 1);
    assert_eq!(properties["$process_person_profile"], false);
    assert_eq!(properties["$geoip_disable"], true);
    assert_eq!(
        properties["distinct_id"].as_str(),
        lock(&telemetry.id).as_deref()
    );
    assert!(lock(&telemetry.queue).is_empty());
}

#[tokio::test]
async fn events_wait_while_offline_or_the_server_is_down() {
    let dir = tempfile::tempdir().unwrap();
    let (listener, host) = local_server().await;
    let telemetry = Telemetry::open("phc_test", &host, dir.path().to_path_buf());
    telemetry.capture("one", &json!({}));
    let (sent, _) = tokio::join!(telemetry.flush(), receive(listener, 503));
    assert!(!sent);
    // The listener is gone now, so this one cannot connect.
    telemetry.capture("two", &json!({}));
    assert!(!telemetry.flush().await);
    let names: Vec<Value> = lock(&telemetry.queue)
        .iter()
        .map(|event| event["event"].clone())
        .collect();
    assert_eq!(names, ["one", "two"]);
}

#[test]
fn the_id_is_kept_until_reports_are_turned_off() {
    let dir = tempfile::tempdir().unwrap();
    let first = open(dir.path());
    assert!(first.first_seen && first.enabled());
    let id = lock(&first.id).clone();
    let second = open(dir.path());
    assert!(!second.first_seen);
    assert_eq!(*lock(&second.id), id);

    second.capture("queued", &json!({}));
    second.save_crash(&crash());
    second.set_enabled(false).unwrap();
    assert!(lock(&second.queue).is_empty());
    assert!(!second.crash_file().exists());
    second.capture("ignored", &json!({}));
    second.save_crash(&crash());
    assert!(lock(&second.queue).is_empty());
    assert!(!second.crash_file().exists());

    let third = open(dir.path());
    assert!(!third.enabled());
    assert_eq!(*lock(&third.id), None);
    third.set_enabled(true).unwrap();
    assert_ne!(*lock(&third.id), id);
}

#[test]
fn an_unreadable_choice_counts_as_off() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.json"), "{ broken").unwrap();
    assert!(!open(dir.path()).enabled());
}

#[test]
fn a_panic_is_reported_on_the_next_launch() {
    let dir = tempfile::tempdir().unwrap();
    open(dir.path()).save_crash(&crash());
    let next = open(dir.path());
    assert!(next.queue_saved_crashes());
    let exception = lock(&next.queue)[0]["properties"]["$exception_list"][0].clone();
    assert_eq!(exception["type"], "panic");
    assert_eq!(exception["mechanism"]["handled"], false);
    assert_eq!(exception["stacktrace"]["frames"][0]["lineno"], 7);
}

#[test]
fn the_same_error_is_reported_once() {
    let dir = tempfile::tempdir().unwrap();
    let telemetry = open(dir.path());
    telemetry.capture_error(&crash());
    telemetry.capture_error(&crash());
    assert_eq!(lock(&telemetry.queue).len(), 1);
}

/// Collects what the log layer would report.
struct Collect(Arc<Mutex<Vec<ErrorReport>>>);

impl<S: tracing::Subscriber> Layer<S> for Collect {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        lock(&self.0).extend(report_from_log(event));
    }
}

#[test]
fn log_calls_report_where_and_which_code_but_no_text() {
    let reports = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Collect(reports.clone()));
    tracing::subscriber::with_default(subscriber, || {
        let path = r"C:\Users\Jane\secret.txt";
        let err = std::io::Error::from_raw_os_error(5);
        tracing::warn!(%err, path, "could not open {path}");
        tracing::error!(code = "rate_limited", "secret failed");
        tracing::error!(code = "has a secret inside", "failed");
        tracing::info!("secret");
        tracing::error!(target: "h2", "still ours by module");
        // The shape `tracing-log` gives a record from the `log` crate.
        for module in ["tauri_runtime_wry", "h2"] {
            tracing::error!(
                target: "log",
                { log.module_path = module, log.file = "/home/ci/.cargo/registry/src/index-1/tauri-runtime-wry-2.12.5/src/lib.rs", log.line = 42 },
                "secret: HRESULT(0x80070057)"
            );
        }
    });
    let reports = lock(&reports);
    assert_eq!(reports.len(), 5);
    assert_eq!(reports[4].module, "tauri_runtime_wry");
    assert_eq!(
        reports[4].frames,
        ["tauri-runtime-wry-2.12.5/src/lib.rs:42"]
    );
    assert_eq!(reports[4].code.as_deref(), Some("0x80070057"));
    assert_eq!(reports[0].kind, "warning");
    assert_eq!(reports[0].os_error, Some(5));
    assert!(reports[0].frames[0].contains("telemetry/tests.rs:"));
    assert_eq!(reports[1].code.as_deref(), Some("rate_limited"));
    assert_eq!(reports[2].code, None);
    for report in reports.iter() {
        let sent = report.properties().to_string();
        assert!(!sent.contains("secret") && !sent.contains("Jane"), "{sent}");
    }
}

#[test]
fn a_turn_is_summarized_without_its_text() {
    let mut turn = Turn::default();
    let failure = StepOutcome::Failure {
        reason: "secret".to_owned(),
    };
    for event in [
        to(SessionState::Preparing),
        // A missing screenshot doesn't end the turn.
        failed(ErrorKind::ScreenCaptureFailed),
        step("click", StepOutcome::Success),
        step("mcp__secret__tool", failure),
        CoreEvent::TextDelta {
            text: "secret".to_owned(),
        },
        CoreEvent::ResponseComplete {
            message_id: MessageId::new(),
            usage: None,
        },
    ] {
        assert_eq!(turn.observe(&event), None);
    }
    let summary = turn.observe(&to(SessionState::Idle)).unwrap();
    assert_eq!(summary["outcome"], "answered");
    assert_eq!(summary["error"], "ScreenCaptureFailed");
    assert_eq!(summary["steps"], 2);
    assert_eq!(summary["tools"], json!(["click", "mcp"]));
    assert_eq!(summary["failed_tools"], json!(["mcp"]));
    assert!(!summary.to_string().contains("secret"));
    // Already idle: nothing new to report.
    assert_eq!(turn.observe(&to(SessionState::Idle)), None);
}

#[test]
fn turns_that_fail_or_are_stopped_say_so() {
    let mut turn = Turn::default();
    let refused = turn.observe(&failed(ErrorKind::Auth)).unwrap();
    assert_eq!(refused["outcome"], "failed");
    assert_eq!(refused["error"], "Auth");

    turn.observe(&to(SessionState::Preparing));
    turn.observe(&failed(ErrorKind::RateLimit {
        retry_after: Duration::from_secs(3),
    }));
    let limited = turn.observe(&to(SessionState::Idle)).unwrap();
    assert_eq!(limited["error"], "RateLimit");

    turn.observe(&to(SessionState::Preparing));
    let stopped = turn.observe(&to(SessionState::Idle)).unwrap();
    assert_eq!(stopped["outcome"], "stopped");
}

#[test]
fn webview_errors_are_cleaned_again_here() {
    let report = ui_error(
        "panel",
        "my secret name",
        &["index.js:1:20".to_owned(), "a secret".to_owned()],
    );
    assert_eq!(report.kind, "Error");
    assert_eq!(report.frames, ["index.js:1:20"]);
    let frame = &report.properties()["$exception_list"][0]["stacktrace"]["frames"][0];
    assert_eq!(frame["lang"], "javascript");
    assert_eq!(frame["colno"], 20);
}

#[test]
fn dependency_paths_lose_the_build_machine_part() {
    assert_eq!(
        source_location(
            r"C:\Users\runner\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\tao-0.34.0\src\lib.rs",
            3
        ),
        "tao-0.34.0/src/lib.rs:3"
    );
}

#[test]
fn reported_version_is_the_released_version() {
    let config: Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    assert_eq!(config["version"], env!("CARGO_PKG_VERSION"));
}
