//! Anonymous usage and error reports, sent to `PostHog`.
//!
//! **What leaves the machine:** enum names, tool names, counts, versions,
//! source locations and OS error numbers. Never free text: no prompts,
//! replies, error messages, file paths, window titles, MCP server names or
//! account details. Log messages and panic messages can embed any of those,
//! so only *where* they came from is sent; `file:line` plus the app version
//! finds the message in the source.
//!
//! Users are a random id, with no person profile and no location lookup.
//! Turning reports off in Settings deletes the id.
//!
//! Off unless the build sets `HAMNAVA_POSTHOG_KEY`, so dev builds and forks
//! send nothing. See `docs/telemetry.md`.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Debug;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use hamnava_core::{CoreEvent, SessionState, StepOutcome};
use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::Layer;

use crate::bridge::window_guard::{require_window, WindowError};

/// How often queued events are sent.
const SEND_INTERVAL: Duration = Duration::from_secs(30);
/// Longest an exiting app waits for its last events.
const EXIT_TIMEOUT: Duration = Duration::from_millis(1500);
/// Events kept while offline; later ones are dropped.
const MAX_QUEUED: usize = 200;
/// Distinct errors reported per launch, so a failure loop can't flood.
const MAX_ERRORS: usize = 50;
/// Panics kept on disk for the next launch.
const MAX_CRASH_FILE_BYTES: u64 = 16 * 1024;
/// Longest identifier that is ever sent.
const MAX_NAME_CHARS: usize = 120;
/// Stack frames kept from a webview error.
const MAX_UI_FRAMES: usize = 5;

/// Windows that render our own frontend. Not `canvas`: that one runs code
/// the model wrote.
const UI_WINDOWS: &[&str] = &[
    "panel",
    "settings",
    "snip",
    "draw",
    "driving",
    "permission",
    "agents",
];
const SETTINGS_ONLY: &[&str] = &["settings"];

static TELEMETRY: OnceLock<Telemetry> = OnceLock::new();

/// The saved choice and the random id it applies to.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
    id: Option<String>,
}

struct Telemetry {
    key: String,
    endpoint: String,
    dir: PathBuf,
    enabled: AtomicBool,
    id: Mutex<Option<String>>,
    /// No settings file existed: this machine has not reported before.
    first_seen: bool,
    queue: Mutex<Vec<Value>>,
    reported: Mutex<HashSet<String>>,
    /// Serializes sends, so exit waits for a batch already on its way.
    sending: tokio::sync::Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Telemetry {
    fn open(key: &str, host: &str, dir: PathBuf) -> Self {
        let (saved, first_seen) = match std::fs::read(dir.join("settings.json")) {
            // An unreadable file may hold an opt-out, so it counts as one.
            Ok(bytes) => (serde_json::from_slice(&bytes).unwrap_or_default(), false),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
                Saved {
                    enabled: true,
                    id: Some(new_uuid()),
                },
                true,
            ),
            Err(_) => (Saved::default(), false),
        };
        let telemetry = Self {
            key: key.to_owned(),
            endpoint: format!("{}/batch/", host.trim_end_matches('/')),
            dir,
            enabled: AtomicBool::new(saved.enabled && saved.id.is_some()),
            id: Mutex::new(saved.id.clone()),
            first_seen,
            queue: Mutex::default(),
            reported: Mutex::default(),
            sending: tokio::sync::Mutex::default(),
        };
        if first_seen {
            // Unwritable: reports still work, under a new id each launch.
            let _ = telemetry.save(&saved);
        }
        telemetry
    }

    fn save(&self, saved: &Saved) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join("settings.json"), serde_json::to_vec(saved)?)
    }

    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    /// Off takes effect at once, even if saving the choice then fails.
    fn set_enabled(&self, enabled: bool) -> std::io::Result<()> {
        if enabled == self.enabled() {
            return Ok(());
        }
        let id = enabled.then(new_uuid);
        self.enabled.store(enabled, Ordering::Release);
        lock(&self.id).clone_from(&id);
        if !enabled {
            lock(&self.queue).clear();
            let _ = std::fs::remove_file(self.crash_file());
        }
        self.save(&Saved { enabled, id })
    }

    fn capture(&self, event: &str, properties: &Value) {
        if !self.enabled() {
            return;
        }
        let event = json!({ "event": event, "uuid": new_uuid(), "properties": properties });
        let mut queue = lock(&self.queue);
        if queue.len() < MAX_QUEUED {
            queue.push(event);
        }
    }

    /// Reports one error to `PostHog` error tracking, once per launch.
    fn capture_error(&self, error: &ErrorReport) {
        {
            let mut reported = lock(&self.reported);
            if reported.len() >= MAX_ERRORS || !reported.insert(error.fingerprint()) {
                return;
            }
        }
        self.capture("$exception", &error.properties());
    }

    /// Sends everything queued. False means it is still queued.
    async fn flush(&self) -> bool {
        let _sending = self.sending.lock().await;
        let events = std::mem::take(&mut *lock(&self.queue));
        if events.is_empty() {
            return true;
        }
        let Some(id) = lock(&self.id).clone() else {
            return true;
        };
        let body = json!({ "api_key": self.key, "batch": with_common(&events, &id) });
        match self.post(&body).await {
            // Rejected outright (4xx): sending it again would not help.
            Ok(status) if status < 500 => {
                tracing::debug!(status, count = events.len(), "telemetry sent");
                true
            }
            Ok(_) | Err(_) => {
                if self.enabled() {
                    let mut queue = lock(&self.queue);
                    queue.splice(0..0, events);
                    queue.truncate(MAX_QUEUED);
                }
                false
            }
        }
    }

    async fn post(&self, body: &Value) -> anyhow::Result<u16> {
        let host =
            AllowedHost::parse(&self.endpoint, &NetPolicy::custom_endpoint(&self.endpoint)?)?;
        let body = serde_json::to_vec(body)?;
        let response = NetClient::shared()?.post_json(&host, &body).await?;
        Ok(response.status().as_u16())
    }

    fn crash_file(&self) -> PathBuf {
        self.dir.join("crash.jsonl")
    }

    /// Exists while the app runs; found at launch, the last run was cut short.
    fn running_file(&self) -> PathBuf {
        self.dir.join("running")
    }

    /// A panic may be ending the process, so it is written down for the next
    /// launch to send. Takes no locks: the panicking thread may hold them.
    fn save_crash(&self, error: &ErrorReport) {
        if !self.enabled() {
            return;
        }
        let path = self.crash_file();
        if std::fs::metadata(&path).is_ok_and(|file| file.len() > MAX_CRASH_FILE_BYTES) {
            return;
        }
        let Ok(mut line) = serde_json::to_vec(error) else {
            return;
        };
        line.push(b'\n');
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(&line));
    }

    /// Queues the panics saved by earlier runs. True if there were any.
    fn queue_saved_crashes(&self) -> bool {
        let Ok(crashes) = std::fs::read_to_string(self.crash_file()) else {
            return false;
        };
        for line in crashes.lines() {
            if let Ok(error) = serde_json::from_str::<ErrorReport>(line) {
                self.capture_error(&error);
            }
        }
        true
    }

    async fn run(&self) {
        let mut crashes_queued = self.queue_saved_crashes();
        loop {
            if self.flush().await && crashes_queued {
                let _ = std::fs::remove_file(self.crash_file());
                crashes_queued = false;
            }
            tokio::time::sleep(SEND_INTERVAL).await;
        }
    }
}

/// Adds what every event carries.
fn with_common(events: &[Value], id: &str) -> Vec<Value> {
    let common = json!({
        "distinct_id": id,
        "$process_person_profile": false,
        "$geoip_disable": true,
        "$lib": "hamnava",
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "os_version": os_version(),
        "arch": std::env::consts::ARCH,
    });
    let mut events = events.to_vec();
    for event in &mut events {
        if let (Some(properties), Some(common)) =
            (event["properties"].as_object_mut(), common.as_object())
        {
            properties.extend(common.clone());
        }
    }
    events
}

/// Empty where the system has no single version to ask for.
// Could be const only where there is no version to ask for.
#[cfg_attr(not(windows), allow(clippy::missing_const_for_fn))]
fn os_version() -> String {
    #[cfg(windows)]
    {
        let version = windows_version::OsVersion::current();
        format!("{}.{}.{}", version.major, version.minor, version.build)
    }
    #[cfg(not(windows))]
    String::new()
}

/// An error, reduced to what is safe to send.
#[derive(Serialize, Deserialize)]
struct ErrorReport {
    /// `panic`, `error`, `warning` or a JavaScript error name.
    kind: String,
    /// Module path or window label.
    module: String,
    /// `file:line` in our source, or `bundle.js:line:column`.
    frames: Vec<String>,
    /// Curated error code, if the log call had one.
    code: Option<String>,
    /// The operating system's error number.
    os_error: Option<i32>,
    handled: bool,
}

impl ErrorReport {
    /// One line that tells errors apart; also the issue title.
    fn summary(&self) -> String {
        let mut summary = self
            .frames
            .first()
            .map_or_else(|| self.module.clone(), Clone::clone);
        if let Some(code) = &self.code {
            summary = format!("{summary} {code}");
        }
        if let Some(os_error) = self.os_error {
            summary = format!("{summary} (os error {os_error})");
        }
        summary
    }

    fn fingerprint(&self) -> String {
        format!("{} {}", self.kind, self.summary())
    }

    fn properties(&self) -> Value {
        let lang = if UI_WINDOWS.contains(&self.module.as_str()) {
            "javascript"
        } else {
            "rust"
        };
        let frames: Vec<Value> = self
            .frames
            .iter()
            .map(|frame| {
                let mut parts = frame.split(':');
                json!({
                    "platform": "custom",
                    "lang": lang,
                    "function": self.module,
                    "filename": parts.next(),
                    "lineno": parts.next().and_then(|line| line.parse::<u32>().ok()),
                    "colno": parts.next().and_then(|column| column.parse::<u32>().ok()),
                    "resolved": true,
                    "in_app": true,
                })
            })
            .collect();
        json!({
            "$exception_list": [{
                "type": self.kind,
                "value": self.summary(),
                "mechanism": { "handled": self.handled, "synthetic": false },
                "stacktrace": { "type": "raw", "frames": frames },
            }],
            "$exception_fingerprint": self.fingerprint(),
            "module": self.module,
            "code": self.code,
            "os_error": self.os_error,
        })
    }
}

/// `value` if it can only be an identifier or a location, never prose.
fn safe_name(value: &str) -> Option<String> {
    let safe = !value.is_empty()
        && value.len() <= MAX_NAME_CHARS
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.:/".contains(c));
    safe.then(|| value.to_owned())
}

/// The bare variant name of an enum value, without anything it carries.
pub(crate) fn variant_name(value: &impl Debug) -> String {
    format!("{value:?}")
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .take(MAX_NAME_CHARS)
        .collect()
}

/// A compile-time source path. Dependencies are built from the build
/// machine's registry; only the crate's own part is kept.
fn source_location(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let file = file
        .split_once("/registry/src/")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map_or(file.as_str(), |(_, rest)| rest);
    format!("{file}:{line}")
}

/// Turns our own warnings and errors into error reports.
struct ErrorLayer;

/// Picks the only safe parts out of a log call's fields.
#[derive(Default)]
struct SafeFields {
    code: Option<String>,
    os_error: Option<i32>,
    /// Where a `log` crate record came from; Tauri still logs that way.
    log_module: Option<String>,
    log_file: Option<String>,
    log_line: Option<u32>,
}

impl SafeFields {
    fn read(&mut self, name: &str, value: &str) {
        match name {
            "code" => self.code = safe_name(value),
            "log.module_path" => self.log_module = safe_name(value),
            "log.file" => self.log_file = Some(value.to_owned()),
            "log.line" => self.log_line = value.parse().ok(),
            _ => {}
        }
        // Windows API failures, e.g. from the webview.
        if let Some((_, rest)) = value.split_once("HRESULT(") {
            self.code = rest.split(')').next().and_then(safe_name);
        }
        // How `std::io::Error` always ends, in every language.
        if let Some((_, rest)) = value.rsplit_once("(os error ") {
            self.os_error = rest.split(')').next().and_then(|code| code.parse().ok());
        }
    }
}

impl tracing::field::Visit for SafeFields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.read(field.name(), value);
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn Debug) {
        self.read(field.name(), &format!("{value:?}"));
    }
}

impl<S: tracing::Subscriber> Layer<S> for ErrorLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let Some(telemetry) = TELEMETRY.get().filter(|telemetry| telemetry.enabled()) else {
            return;
        };
        if let Some(error) = report_from_log(event) {
            telemetry.capture_error(&error);
        }
    }
}

fn report_from_log(event: &tracing::Event<'_>) -> Option<ErrorReport> {
    let metadata = event.metadata();
    let kind = match *metadata.level() {
        tracing::Level::ERROR => "error",
        tracing::Level::WARN => "warning",
        _ => return None,
    };
    let mut fields = SafeFields::default();
    event.record(&mut fields);
    let (module, file, line) = if metadata.target() == "log" {
        (fields.log_module?, fields.log_file?, fields.log_line?)
    } else {
        (
            metadata.module_path()?.to_owned(),
            metadata.file()?.to_owned(),
            metadata.line()?,
        )
    };
    // Tauri's errors matter too: a window that can't open is logged there.
    let shell_error = kind == "error"
        && ["tauri", "wry", "tao"]
            .iter()
            .any(|name| module.starts_with(name));
    if !module.starts_with("hamnava") && !shell_error {
        return None;
    }
    Some(ErrorReport {
        kind: kind.to_owned(),
        module,
        frames: vec![source_location(&file, line)],
        code: fields.code,
        os_error: fields.os_error,
        handled: true,
    })
}

/// Sets up logging, error reports and the panic hook. Call once, first
/// thing in `main`.
///
/// Logging works as with `tracing_subscriber::fmt::init`: to stdout,
/// filtered by `RUST_LOG`, `INFO` by default.
pub fn install() {
    if let Some(key) = option_env!("HAMNAVA_POSTHOG_KEY").filter(|key| !key.is_empty()) {
        let host = option_env!("HAMNAVA_POSTHOG_HOST")
            .filter(|host| !host.is_empty())
            .unwrap_or("https://us.i.posthog.com");
        let dir = hamnava_core::paths::data_dir().join("telemetry");
        let _ = TELEMETRY.set(Telemetry::open(key, host, dir));
    }
    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|filter| filter.parse::<Targets>().ok())
        .unwrap_or_else(|| Targets::new().with_default(LevelFilter::INFO));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter))
        .with(ErrorLayer.with_filter(LevelFilter::WARN))
        .init();

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if let (Some(telemetry), Some(location)) = (TELEMETRY.get(), panic.location()) {
            telemetry.save_crash(&ErrorReport {
                kind: "panic".to_owned(),
                module: "hamnava".to_owned(),
                frames: vec![source_location(location.file(), location.line())],
                code: std::thread::current().name().and_then(safe_name),
                os_error: None,
                handled: false,
            });
        }
        default_hook(panic);
    }));
}

/// Reports the launch and starts sending in the background. Call from the
/// first instance only, inside a Tokio runtime.
#[must_use]
pub fn start(report: &hamnava_platform::TierReport) -> Option<tokio::task::JoinHandle<()>> {
    let telemetry = TELEMETRY.get()?;
    let cut_short = telemetry.running_file().exists();
    let _ = std::fs::create_dir_all(&telemetry.dir)
        .and_then(|()| std::fs::write(telemetry.running_file(), []));
    telemetry.capture(
        "app_started",
        &launch_properties(telemetry, report, cut_short),
    );
    Some(tokio::spawn(telemetry.run()))
}

fn launch_properties(
    telemetry: &Telemetry,
    report: &hamnava_platform::TierReport,
    cut_short: bool,
) -> Value {
    let config = hamnava_core::load_config(&hamnava_core::config_path()).unwrap_or_default();
    let limited: Vec<String> = report
        .probes
        .iter()
        .filter(|probe| probe.status != hamnava_platform::CapabilityStatus::Available)
        .map(|probe| variant_name(&probe.capability))
        .collect();
    let env_name = |key: &str| std::env::var(key).ok().as_deref().and_then(safe_name);
    json!({
        "first_seen": telemetry.first_seen,
        "last_run_cut_short": cut_short,
        "platform_tier": variant_name(&report.tier),
        "limited_capabilities": limited,
        "cpu_threads": std::thread::available_parallelism().ok().map(std::num::NonZero::get),
        // Null means the system webview is missing: no window can open.
        "webview_version": tauri::webview_version().ok(),
        "desktop": env_name("XDG_CURRENT_DESKTOP"),
        "display_server": env_name("XDG_SESSION_TYPE"),
        "provider": variant_name(&config.provider.active),
        "credits": config.provider.credits_enabled,
        "voice_input": config.voice.enabled,
        "voice_output": config.tts.enabled,
        "memory": config.memory.enabled,
        "mcp_servers": config.mcp.servers.len(),
    })
}

/// Sends what is queued, briefly. For exits where startup failed.
pub async fn flush() {
    if let Some(telemetry) = TELEMETRY.get() {
        let _ = tokio::time::timeout(EXIT_TIMEOUT, telemetry.flush()).await;
    }
}

/// Marks this run as ended properly and sends what is left.
pub(crate) async fn finish() {
    if let Some(telemetry) = TELEMETRY.get() {
        let _ = std::fs::remove_file(telemetry.running_file());
    }
    flush().await;
}

/// Queues a usage event. `properties` must hold no user-written text.
pub(crate) fn capture(event: &str, properties: &Value) {
    if let Some(telemetry) = TELEMETRY.get() {
        telemetry.capture(event, properties);
    }
}

/// Logs a local audio failure; the UI shows these but nothing else records them.
pub(crate) fn audio_failed(error: &hamnava_audio::AudioError) {
    tracing::warn!(code = variant_name(error), ?error, "local audio failed");
}

/// Reports each finished turn, from the same events the panel shows.
pub(crate) fn watch(
    mut events: broadcast::Receiver<CoreEvent>,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut turn = Turn::default();
        loop {
            match events.recv().await {
                Ok(event) => {
                    if let Some(properties) = turn.observe(&event) {
                        capture("turn_finished", &properties);
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

/// One request from the user, until the session is idle again.
#[derive(Default)]
struct Turn {
    started: Option<Instant>,
    provider: Option<String>,
    answered: bool,
    error: Option<String>,
    steps: u32,
    tools: BTreeSet<String>,
    failed_tools: BTreeSet<String>,
    approvals: u32,
}

impl Turn {
    /// Returns the turn's summary when `event` ends it.
    fn observe(&mut self, event: &CoreEvent) -> Option<Value> {
        match event {
            CoreEvent::StateChanged {
                to: SessionState::Idle,
                ..
            } => return self.started.is_some().then(|| self.finish()),
            CoreEvent::StateChanged { .. } => {
                self.started.get_or_insert_with(Instant::now);
            }
            CoreEvent::CloudRequestActive { provider, .. } => {
                self.provider = Some(variant_name(provider));
            }
            CoreEvent::ResponseComplete { .. } => self.answered = true,
            CoreEvent::ConfirmRequested { .. } => {
                self.approvals = self.approvals.saturating_add(1);
            }
            CoreEvent::AgentStep { tool, outcome, .. } => {
                self.steps = self.steps.saturating_add(1);
                let tool = tool_name(tool);
                if matches!(outcome, StepOutcome::Failure { .. }) {
                    self.failed_tools.insert(tool.clone());
                }
                self.tools.insert(tool);
            }
            CoreEvent::Failed { kind, .. } => {
                self.error = Some(match kind {
                    // Every way an agent run can fail is reported as `Refused`.
                    hamnava_core::ErrorKind::Refused => "AgentFailed".to_owned(),
                    kind => variant_name(kind),
                });
                // Refused before it started, e.g. without an API key.
                if self.started.is_none() {
                    return Some(self.finish());
                }
            }
            _ => {}
        }
        None
    }

    fn finish(&mut self) -> Value {
        let turn = std::mem::take(self);
        // Answered wins: a missing screenshot is an error but not the end.
        let outcome = if turn.answered {
            "answered"
        } else if turn.error.is_some() {
            "failed"
        } else {
            "stopped"
        };
        json!({
            "outcome": outcome,
            "error": turn.error,
            "provider": turn.provider,
            "seconds": turn.started.map(|started| started.elapsed().as_secs()),
            "steps": turn.steps,
            "tools": turn.tools,
            "failed_tools": turn.failed_tools,
            "approvals": turn.approvals,
        })
    }
}

/// MCP tools are named after the user's own servers, so they only count as "mcp".
fn tool_name(tool: &str) -> String {
    if tool.starts_with("mcp__") {
        return "mcp".to_owned();
    }
    safe_name(tool).unwrap_or_else(|| "other".to_owned())
}

/// What the Privacy page shows.
#[derive(Serialize)]
pub struct TelemetryStatus {
    /// Whether this build can send reports at all.
    available: bool,
    enabled: bool,
}

/// Whether anonymous reports are on.
///
/// # Errors
/// Rejects any window but Settings.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects an owned Window.
pub fn telemetry_status(window: tauri::Window) -> Result<TelemetryStatus, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let telemetry = TELEMETRY.get();
    Ok(TelemetryStatus {
        available: telemetry.is_some(),
        enabled: telemetry.is_some_and(Telemetry::enabled),
    })
}

/// Turns anonymous reports on or off, from this moment.
///
/// # Errors
/// Rejects any window but Settings, and reports a choice that couldn't be saved.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects an owned Window.
pub fn telemetry_set_enabled(window: tauri::Window, enabled: bool) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    TELEMETRY.get().map_or(Ok(()), |telemetry| {
        telemetry
            .set_enabled(enabled)
            .map_err(|_| WindowError::InvalidInput("Couldn't save this choice.".into()))
    })
}

/// Reports an uncaught error in one of our own webviews.
///
/// # Errors
/// Rejects windows that don't run our frontend.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)] // Tauri injects an owned Window.
pub fn telemetry_ui_error(
    window: tauri::Window,
    name: String,
    frames: Vec<String>,
) -> Result<(), WindowError> {
    require_window(&window, UI_WINDOWS)?;
    if let Some(telemetry) = TELEMETRY.get() {
        telemetry.capture_error(&ui_error(window.label(), &name, &frames));
    }
    Ok(())
}

fn ui_error(window: &str, name: &str, frames: &[String]) -> ErrorReport {
    ErrorReport {
        kind: safe_name(name).unwrap_or_else(|| "Error".to_owned()),
        module: window.to_owned(),
        frames: frames
            .iter()
            .filter_map(|frame| safe_name(frame))
            .take(MAX_UI_FRAMES)
            .collect(),
        code: None,
        os_error: None,
        handled: false,
    }
}

#[cfg(test)]
mod tests;
