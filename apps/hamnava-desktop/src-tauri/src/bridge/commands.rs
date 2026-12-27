//! Thin Tauri command adapters.
//!
//! Each command validates the invoking window (SEC-24), forwards a
//! `CoreCommand`, and returns immediately — never blocking on the
//! actor's response. Responses arrive later as `CoreEvent`s via the
//! bridge task in `events.rs`.

use std::sync::Arc;

use tauri::{command, AppHandle, Emitter, Manager, State, WebviewWindow, Window};

use hamnava_core::{ActionId, ConfirmDecision, CoreCommand, ProviderId};
use hamnava_memory::types::Node;
use hamnava_secrets::{Secret, SecretKey};

use crate::bridge::window_guard::{require_window, WindowError};
use crate::hotkey::{callback_for, HotkeyAction, HotkeyControl, HotkeysStatus};
use crate::state::AppState;
use crate::windows::panel::{
    apply_placement, position_known, screen_size, set_typing, sprite_position_from_os,
    typing_started, DragOrigin, DragSession, LayerShellActive, PetLayoutState, PetPosition,
    TypingState, UNBOUNDED_SCREEN,
};
use crate::windows::pet_geometry::{clamp_rect, place_window, sprite_from_window, PetLayout};
use crate::windows::snip::{data_url, end_selection, SnipOutcome, SnipState};

const PANEL_ONLY: &[&str] = &["panel"];
const SETTINGS_ONLY: &[&str] = &["settings"];
const PANEL_OR_SETTINGS: &[&str] = &["panel", "settings"];
const SNIP_ONLY: &[&str] = &["snip"];
/// The panel and the worker tabs window.
const PANEL_OR_AGENTS: &[&str] = &["panel", "agents"];
/// The worker tabs window.
const AGENTS_ONLY: &[&str] = &["agents"];

fn validate_reviewed_provider(
    config: &hamnava_core::Config,
    expected: Option<ProviderId>,
) -> Result<(), WindowError> {
    if expected.is_some_and(|provider| provider != config.provider.effective_active()) {
        return Err(WindowError::InvalidInput(
            "Provider changed. Review your message and send again.".into(),
        ));
    }
    let acknowledged = match config.provider.effective_active() {
        ProviderId::Ollama => true,
        ProviderId::Anthropic => config.provider.anthropic.disclosure_acknowledged,
        ProviderId::OpenAiCompat => config.provider.openai_compat.disclosure_acknowledged,
        ProviderId::CustomApi => config.provider.custom_api.is_disclosed(),
        ProviderId::Credits => config.provider.credits_enabled,
    };
    if !acknowledged {
        return Err(WindowError::InvalidInput(
            "Confirm the cloud-provider disclosure before sending.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod help_link_tests {
    #[test]
    fn help_links_are_unique_https_addresses() {
        let keys: std::collections::HashSet<_> = super::HELP_LINKS.iter().map(|(k, _)| k).collect();
        assert_eq!(keys.len(), super::HELP_LINKS.len());
        assert!(super::HELP_LINKS
            .iter()
            .all(|(_, url)| url.starts_with("https://")));
    }
}

#[cfg(test)]
mod prompt_review_tests {
    #[test]
    fn reviewed_provider_is_the_effective_one() {
        let mut config = hamnava_core::Config::default();
        config.provider.credits_enabled = true;
        assert!(validate_reviewed_provider(&config, Some(ProviderId::Credits)).is_ok());
        assert!(validate_reviewed_provider(&config, Some(ProviderId::Ollama)).is_err());
    }
    #[test]
    fn pet_config_reports_credits_while_enabled() {
        let mut config = hamnava_core::Config::default();
        config.provider.credits_enabled = true;
        assert_eq!(config.provider.effective_active(), ProviderId::Credits);
    }
    use super::{validate_reviewed_provider, ProviderId};
    #[test]
    fn changed_provider_is_rejected() {
        let config = hamnava_core::Config::default();
        assert!(validate_reviewed_provider(&config, Some(ProviderId::Anthropic)).is_err());
    }
    #[test]
    fn undisclosed_cloud_provider_is_rejected() {
        let mut config = hamnava_core::Config::default();
        config.provider.active = ProviderId::Anthropic;
        assert!(validate_reviewed_provider(&config, Some(ProviderId::Anthropic)).is_err());
    }
    #[test]
    fn local_review_is_accepted() {
        assert!(validate_reviewed_provider(
            &hamnava_core::Config::default(),
            Some(ProviderId::Ollama)
        )
        .is_ok());
    }
}

/// Submits a prompt from the panel into the session actor.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// Tauri injects window/state; the remaining arguments preserve the IPC wire API.
#[allow(clippy::too_many_arguments)]
#[command]
pub async fn submit_prompt(
    window: Window,
    state: State<'_, AppState>,
    text: String,
    attach_screen: bool,
    attach_snip: bool,
    circled_workers: Option<bool>,
    agent_mode: bool,
    expected_provider: Option<ProviderId>,
    expected_endpoint: Option<String>,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    tracing::info!(stage = "prompt_received", "voice progress");
    window
        .app_handle()
        .state::<Arc<crate::speech::SpeechController>>()
        .new_prompt_attempt();
    let config = hamnava_core::load_config(&hamnava_core::config_path()).map_err(|_| {
        WindowError::InvalidInput("Couldn't read the provider configuration.".into())
    })?;
    validate_reviewed_provider(&config, expected_provider)?;
    if config.provider.effective_active() == ProviderId::CustomApi {
        super::custom_api::reviewed_endpoint(&config.provider, expected_endpoint.as_deref())?;
    }
    let transcript = window
        .app_handle()
        .state::<crate::bridge::threads::Transcript>();
    // One route: every request runs the agent loop, which answers in plain
    // text when no tool is needed. `agent_mode` stays on the wire for older UIs.
    let _ = agent_mode;
    let prompt = transcript.with_history(&text);
    let (receipt, accepted) = hamnava_core::PromptReceipt::channel();
    state
        .commands
        .send(CoreCommand::SubmitReviewedPrompt {
            text: prompt,
            attach_screen,
            attach_snip,
            circled_workers: circled_workers.unwrap_or(false),
            agent_mode: true,
            expected_provider: config.provider.effective_active(),
            expected_endpoint,
            receipt,
        })
        .await
        .map_err(|_| WindowError::InvalidInput("Couldn't reach the Hamnava core.".into()))?;
    accepted
        .await
        .map_err(|_| {
            WindowError::InvalidInput("Hamnava stopped before accepting your message.".into())
        })?
        .map_err(|error| WindowError::InvalidInput(error.to_string()))?;
    transcript.record(crate::bridge::threads::EntryKind::User, &text);
    Ok(())
}

/// Resolves a pending confirmation card from the panel.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
#[command]
pub async fn confirm_action(
    window: Window,
    state: State<'_, AppState>,
    action_id: ActionId,
    decision: ConfirmDecision,
    always_allow: Option<bool>,
) -> Result<(), WindowError> {
    require_window(
        &window,
        &["panel", crate::windows::permission::PERMISSION_LABEL],
    )?;
    let verdict = match decision {
        ConfirmDecision::Approve if always_allow == Some(true) => "Allowed always",
        ConfirmDecision::Approve => "Allowed",
        ConfirmDecision::Deny => "Denied",
    };
    window
        .app_handle()
        .state::<crate::bridge::threads::Transcript>()
        .record(crate::bridge::threads::EntryKind::Permission, verdict);
    let _ = state
        .commands
        .send(CoreCommand::ConfirmAction {
            action_id,
            decision,
            always_allow: always_allow.unwrap_or(false),
        })
        .await;
    Ok(())
}

/// Answers a question from the agent run.
///
/// # Errors
/// Returns an error if called outside the panel.
#[tauri::command]
pub async fn answer_question(
    window: Window,
    state: State<'_, AppState>,
    action_id: ActionId,
    answer: String,
) -> Result<(), WindowError> {
    require_window(
        &window,
        &["panel", crate::windows::permission::PERMISSION_LABEL],
    )?;
    let answer = answer.chars().take(1000).collect();
    let _ = state
        .commands
        .send(CoreCommand::AnswerQuestion { action_id, answer })
        .await;
    Ok(())
}

/// Parses a worker id sent by the frontend (`w3`).
fn worker_id(id: &str) -> Result<hamnava_core::WorkerId, WindowError> {
    id.parse()
        .map_err(|_| WindowError::InvalidInput("That is not a worker id.".into()))
}

/// Stops one background worker.
///
/// # Errors
/// Returns an error if called outside the panel or the tabs window, or with a malformed id.
#[tauri::command]
pub async fn stop_worker(
    window: Window,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_OR_AGENTS)?;
    let id = worker_id(&id)?;
    let _ = state.commands.send(CoreCommand::StopWorker { id }).await;
    Ok(())
}

/// Stops every background worker.
///
/// # Errors
/// Returns an error if called outside the panel or the tabs window.
#[tauri::command]
pub async fn stop_all_workers(
    window: Window,
    state: State<'_, AppState>,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_OR_AGENTS)?;
    let _ = state.commands.send(CoreCommand::StopAllWorkers).await;
    Ok(())
}

/// Tells the core the user started or stopped dictating or reviewing a
/// prompt, so no report turn starts under them.
///
/// # Errors
/// Returns an error if called outside the panel.
#[tauri::command]
pub async fn user_composing(
    window: Window,
    state: State<'_, AppState>,
    composing: bool,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    let _ = state
        .commands
        .send(CoreCommand::SetUserComposing { composing })
        .await;
    Ok(())
}

/// Stops a worker if it runs and takes it off the roster.
///
/// # Errors
/// Returns an error if called outside the panel or the tabs window, or with a malformed id.
#[tauri::command]
pub async fn dismiss_worker(
    window: Window,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_OR_AGENTS)?;
    let id = worker_id(&id)?;
    let _ = state.commands.send(CoreCommand::DismissWorker { id }).await;
    Ok(())
}

/// The session's workers in spawn order, live and finished, so a window
/// that opens late starts from the current roster.
///
/// # Errors
/// Returns an error if called outside the panel or the tabs window.
#[tauri::command]
pub async fn workers_snapshot(
    window: Window,
    state: State<'_, AppState>,
) -> Result<Vec<hamnava_core::agents::WorkerInfo>, WindowError> {
    require_window(&window, PANEL_OR_AGENTS)?;
    Ok(state.session.workers().await)
}

/// Lets the worker tabs take the pointer while it is over a tab or the
/// card, and pass it through everywhere else.
///
/// # Errors
/// Returns an error if called outside the tabs window. A window that
/// refuses the change is logged, not reported: the page cannot act on it.
#[tauri::command]
// Tauri extracts `Window` and `AppHandle` owned; see `config_get`.
#[allow(clippy::needless_pass_by_value)]
pub fn agents_set_interactive(
    window: Window,
    app: AppHandle,
    interactive: bool,
) -> Result<(), WindowError> {
    require_window(&window, AGENTS_ONLY)?;
    if let Err(error) = crate::windows::agents::set_interactive(&app, interactive) {
        tracing::warn!(%error, "worker tabs interaction toggle failed");
    }
    Ok(())
}

/// Stores where each worker tab is, in the tabs window's CSS pixels, so a
/// circle drawn around a tab can select its worker.
///
/// # Errors
/// Returns an error if called outside the tabs window.
// Tauri extracts `Window` owned; see `config_get`.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub fn agents_tab_rects(
    window: Window,
    tabs: State<'_, crate::windows::agents::TabsState>,
    rects: Vec<crate::windows::agents::TabRect>,
) -> Result<(), WindowError> {
    require_window(&window, AGENTS_ONLY)?;
    tabs.set_tabs(rects);
    Ok(())
}

/// The tabs window has no worker left to show: hide it.
///
/// Unless the session's own roster says a worker arrived meanwhile: the
/// roster is published before each worker event, so a late request never
/// hides a worker that is about to show.
///
/// # Errors
/// Returns an error if called outside the tabs window. A hide that cannot
/// be dispatched is logged, not reported.
#[tauri::command]
// Tauri extracts `Window` and `AppHandle` owned; see `config_get`.
#[allow(clippy::needless_pass_by_value)]
pub async fn agents_roster_empty(
    window: Window,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), WindowError> {
    require_window(&window, AGENTS_ONLY)?;
    let roster = state.session.workers().await;
    if !crate::windows::agents::roster_allows_hide(&roster) {
        return Ok(());
    }
    if let Err(error) = crate::windows::agents::hide(&app) {
        tracing::warn!(%error, "worker tabs hide failed");
    }
    Ok(())
}

/// Probes a local MCP server selected explicitly in Settings.
///
/// # Errors
/// Returns a guarded or curated setup error.
#[tauri::command]
pub async fn mcp_probe_tools(
    window: Window,
    state: State<'_, AppState>,
    server: hamnava_core::McpServerConfig,
) -> Result<Vec<hamnava_core::mcp_settings::ProbeTool>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    hamnava_core::mcp_settings::probe(server, state.secrets.clone())
        .await
        .map_err(WindowError::InvalidInput)
}

/// Pinned `(preset, npm package, entry script)` allowlist; the webview can only pick a name.
const MCP_PRESET_PACKAGES: &[(&str, &str, &str)] = &[
    (
        "files",
        "@modelcontextprotocol/server-filesystem@2.0.0",
        "node_modules/@modelcontextprotocol/server-filesystem/dist/index.js",
    ),
    (
        "web",
        "mcp-fetch-server@1.1.2",
        "node_modules/mcp-fetch-server/dist/index.js",
    ),
    // Bridges stdio to a remote server, since the MCP client only runs local ones.
    (
        "threejs",
        "mcp-remote@0.16.5",
        "node_modules/mcp-remote/dist/proxy.js",
    ),
];

fn mcp_preset(name: &str) -> Option<(&'static str, &'static str)> {
    MCP_PRESET_PACKAGES
        .iter()
        .find(|(preset, _, _)| *preset == name)
        .map(|(_, package, entry)| (*package, *entry))
}

/// Serializes shared runtime setup and package installation across quick-add requests.
static MCP_INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Installed preset paths; neither requires a system Node.js installation.
#[derive(serde::Serialize)]
pub struct InstalledMcpPreset {
    /// Absolute path to Hamnava's private Node.js executable.
    command: String,
    /// Absolute path to the installed server entry script.
    entry: String,
}

/// Runs the private runtime's npm for a pinned package into `dir`.
async fn npm_install(
    dir: &std::path::Path,
    package: &str,
    runtime: &super::mcp_runtime::Runtime,
) -> Result<(), String> {
    let mut command = tokio::process::Command::new(&runtime.node);
    command.arg(&runtime.npm);
    let bin = runtime
        .node
        .parent()
        .ok_or("Node.js has no parent directory")?;
    let mut paths = vec![bin.to_path_buf()];
    if let Some(path) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&path));
    }
    command.env(
        "PATH",
        std::env::join_paths(paths).map_err(|error| error.to_string())?,
    );
    // Launched via `npm run`, Hamnava inherits npm_* vars that would redirect npm.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("npm_")
        {
            command.env_remove(key);
        }
    }
    command
        .args(["install", "--prefix"])
        .arg(dir)
        .args(["--no-audit", "--no-fund", "--ignore-scripts", package])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = tokio::time::timeout(std::time::Duration::from_secs(180), command.output())
        .await
        .map_err(|_| "npm install timed out".to_string())?
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// Installs a pinned MCP preset and private Node.js under the app data folder.
///
/// Only the hardcoded `files`, `web` and `threejs` presets are accepted; the package never comes from the webview.
///
/// # Errors
/// Returns a guarded error, an unknown-preset error, or a curated install error.
///
/// # Examples
/// ```ignore
/// let installed = invoke("mcp_install_preset", { preset: "web" });
/// ```
#[tauri::command]
pub async fn mcp_install_preset(
    window: Window,
    app: AppHandle,
    preset: String,
) -> Result<InstalledMcpPreset, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let (package, entry) = mcp_preset(&preset)
        .ok_or_else(|| WindowError::InvalidInput("Unknown quick-add server.".into()))?;
    let curated = || {
        WindowError::InvalidInput(
            "Couldn't download or install the server and its Node.js runtime. Check your connection and try again."
                .into(),
        )
    };
    let _install_guard = MCP_INSTALL_LOCK.lock().await;
    let parent = app
        .path()
        .app_data_dir()
        .map_err(|error| {
            tracing::warn!(%error, "mcp preset: no app data dir");
            curated()
        })?
        .join("mcp");
    let runtime = super::mcp_runtime::ensure(parent.clone())
        .await
        .map_err(|error| {
            tracing::warn!(%error, "mcp preset: runtime setup failed");
            curated()
        })?;
    let dir = parent.join(&preset);
    let entry_path = dir.join(entry);
    if !entry_path.is_file() {
        tokio::fs::create_dir_all(&dir).await.map_err(|error| {
            tracing::warn!(%error, "mcp preset: could not create install dir");
            curated()
        })?;
        npm_install(&dir, package, &runtime)
            .await
            .map_err(|error| {
                tracing::warn!(%error, preset, "mcp preset: npm install failed");
                curated()
            })?;
    }
    if !entry_path.is_file() {
        return Err(curated());
    }
    Ok(InstalledMcpPreset {
        command: runtime.node.to_string_lossy().into_owned(),
        entry: entry_path.to_string_lossy().into_owned(),
    })
}

/// Writes MCP environment values to the keychain only.
///
/// # Errors
/// Returns a guarded, validation or curated keychain error.
#[tauri::command]
pub async fn mcp_set_env(
    window: Window,
    state: State<'_, AppState>,
    server: String,
    values: std::collections::BTreeMap<String, String>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let guard = state.config_write.lock().await;
    let secrets = state.secrets.clone();
    let result = tokio::task::spawn_blocking(move || {
        hamnava_core::mcp_settings::set_env(secrets.as_ref(), &server, values.into_iter().collect())
    })
    .await
    .map_err(|_| WindowError::Secrets("MCP secret write failed".into()))?;
    drop(guard);
    result.map_err(WindowError::Secrets)
}

/// Lists stored environment names without exposing their values.
///
/// # Errors
/// Returns guarded or curated keychain errors.
#[tauri::command]
pub async fn mcp_env_keys(
    window: Window,
    state: State<'_, AppState>,
    server: String,
) -> Result<Vec<String>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let secrets = state.secrets.clone();
    tokio::task::spawn_blocking(move || {
        hamnava_core::mcp_settings::env_keys(secrets.as_ref(), &server)
    })
    .await
    .map_err(|_| WindowError::Secrets("MCP secret lookup failed".into()))?
    .map_err(WindowError::Secrets)
}

/// Imports Claude Desktop servers, writing environment values directly to keychain.
///
/// # Errors
/// Returns guarded, redacted parse or keychain errors.
#[tauri::command]
pub async fn mcp_import_json(
    window: Window,
    state: State<'_, AppState>,
    text: String,
    existing_names: Vec<String>,
) -> Result<Vec<hamnava_core::McpServerConfig>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    if text.len() > 1_048_576 {
        return Err(WindowError::InvalidInput("MCP import is too large".into()));
    }
    let guard = state.config_write.lock().await;
    let secrets = state.secrets.clone();
    let result = tokio::task::spawn_blocking(move || {
        hamnava_core::mcp_settings::import_servers(secrets.as_ref(), &text, &existing_names)
    })
    .await
    .map_err(|_| WindowError::Secrets("MCP import failed".into()))?;
    drop(guard);
    result.map_err(WindowError::InvalidInput)
}

/// Aborts the in-flight session turn from the panel.
///
/// Sends on the actor's dedicated abort-bypass channel (not the regular
/// command queue) so it is observed ahead of any already-queued command,
/// per SEC-34's 100 ms abort budget (`DESIGN_Core.md` §5.2, and see
/// `hamnava_core::SessionActor::run`'s biased `select!`).
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `Window` must be taken by value for Tauri's `#[command]` injection;
// see `disclosure_status`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn abort(window: Window) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    crate::hotkey::request_abort(window.app_handle()).map_err(|_| {
        WindowError::InvalidInput("Couldn't reach the Hamnava core to stop the response.".into())
    })
}

/// Closes the panel from the panel itself (e.g. Escape key).
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
#[command]
pub async fn close_panel(window: Window, state: State<'_, AppState>) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    window
        .app_handle()
        .state::<Arc<crate::speech::SpeechController>>()
        .owner_hidden("panel".into());
    window
        .app_handle()
        .state::<crate::voice::VoiceController>()
        .cancel_now();
    window
        .app_handle()
        .state::<Arc<crate::speech::NativeVisibility>>()
        .observe("panel".into(), false, false);
    let _ = state.commands.send(CoreCommand::ClosePanel).await;
    window.hide().map_err(|_| WindowError::Forbidden {
        label: window.label().to_string(),
    })
}

/// Reads the current configuration for display in Settings.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`.
// `Window` must be taken by value: Tauri's `#[command]` macro recognizes
// it as a special injected parameter (`tauri::ipc::CommandArg`) only in
// its owned form, so `&Window` isn't a `clippy::needless_pass_by_value`
// fix here — it would break argument extraction.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn config_get(window: Window) -> Result<hamnava_core::Config, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    Ok(hamnava_core::load_config(&hamnava_core::config_path()).unwrap_or_default())
}

/// The slice of configuration the pet window needs.
#[derive(serde::Serialize)]
pub struct PetConfig {
    /// The provider chat requests will go to.
    pub active: ProviderId,
    /// Sprite edge length in logical px.
    pub sprite: u32,
    /// Exact custom destination for endpoint-bound disclosure and prompt review.
    pub custom_api_endpoint: Option<String>,
}

/// Returns the pet's view of the configuration: the active provider (for
/// the disclosure gate) and the sprite size. `config_get` is
/// settings-only, so the panel gets this narrow read instead.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `Window` must be taken by value: Tauri's `#[command]` macro recognizes
// it as a special injected parameter only in its owned form.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn pet_config(window: Window) -> Result<PetConfig, WindowError> {
    require_window(&window, PANEL_ONLY)?;
    let config = hamnava_core::load_config(&hamnava_core::config_path()).unwrap_or_default();
    Ok(PetConfig {
        active: config.provider.effective_active(),
        sprite: config.panel.sprite(),
        custom_api_endpoint: (config.provider.effective_active() == ProviderId::CustomApi)
            .then_some(config.provider.custom_api.endpoint),
    })
}

/// Writes configuration changes, asks the actor to reload, and
/// re-registers any global hotkey that changed.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`, and [`WindowError::InvalidInput`] if a hotkey doesn't
/// parse or both hotkeys are the same.
#[command]
pub async fn config_set(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    hotkeys: State<'_, HotkeyControl>,
    config: hamnava_core::Config,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let mut config = config;
    config.mcp.validate().map_err(WindowError::InvalidInput)?;
    config
        .approvals
        .validate()
        .map_err(WindowError::InvalidInput)?;
    config
        .provider
        .validate_custom_api()
        .map_err(|error| WindowError::InvalidInput(error.to_string()))?;
    // Only the talk (snip) and stop hotkeys are registered; the old chat and
    // voice hotkeys stay in the file untouched.
    let parse = |value: &str, name: &str| {
        value
            .parse::<hamnava_platform::Accelerator>()
            .map(|parsed| parsed.to_string())
            .map_err(|e| WindowError::InvalidInput(format!("Invalid {name} hotkey: {e}")))
    };
    let snip = parse(&config.panel.snip_hotkey, "talk")?;
    let abort = parse(&config.panel.abort_hotkey, "stop")?;
    let [snip, abort] = hamnava_platform::canonical_shortcuts([snip, abort])
        .map_err(|_| WindowError::InvalidInput("The talk and stop hotkeys must differ.".into()))?;
    config.panel.snip_hotkey = snip;
    config.panel.abort_hotkey = abort;

    let speech = app
        .state::<std::sync::Arc<crate::speech::SpeechController>>()
        .inner()
        .clone();
    let submitted = config.clone();
    let persisted = crate::speech::update_config(
        hamnava_core::config_path(),
        state.config_write.clone(),
        speech,
        move |current| Ok(keep_saved(submitted, &current)),
    )
    .await;
    if persisted.is_ok() {
        app.state::<crate::voice::VoiceController>()
            .configure(config.voice.clone());
        crate::windows::show_in_captures(&app, config.panel.show_in_captures);
        hotkeys.release_voice().await;
        let _ = state.commands.send(CoreCommand::ReloadConfig).await;
        hotkeys
            .reapply([
                (
                    HotkeyAction::Abort,
                    config.panel.abort_hotkey.clone(),
                    callback_for(&app, HotkeyAction::Abort),
                ),
                (
                    HotkeyAction::Snip,
                    config.panel.snip_hotkey.clone(),
                    callback_for(&app, HotkeyAction::Snip),
                ),
            ])
            .await;
        let _ = app.emit_to("panel", "voice-config-changed", ());
    } else {
        return Err(WindowError::InvalidInput(
            "Couldn't save your settings.".into(),
        ));
    }
    Ok(())
}

/// Hides the pet window. The chat or snip hotkey shows it again.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the panel window.
#[command]
pub async fn pet_hide(
    window: Window,
    voice: State<'_, crate::voice::VoiceController>,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    window
        .app_handle()
        .state::<Arc<crate::speech::SpeechController>>()
        .owner_hidden("panel".into());
    voice.cancel_now();
    window
        .app_handle()
        .state::<Arc<crate::speech::NativeVisibility>>()
        .observe("panel".into(), false, false);
    if let Err(err) = window.hide() {
        tracing::warn!(%err, "failed to hide the pet window");
    }
    Ok(())
}

/// Reports whether each global hotkey is registered and, if not, why.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the panel and settings windows.
#[command]
pub async fn hotkey_status(
    window: Window,
    hotkeys: State<'_, HotkeyControl>,
) -> Result<HotkeysStatus, WindowError> {
    require_window(&window, PANEL_OR_SETTINGS)?;
    Ok(hotkeys.statuses().await)
}

/// Stores a provider API key in the OS keychain. The key is never read
/// back to any webview — this command is write-only by design.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`, or [`WindowError::Secrets`] (a fixed, curated
/// message — never the backend's own error text) if the platform secret
/// service is unavailable or rejects the write.
#[command]
pub async fn set_api_key(
    window: Window,
    state: State<'_, AppState>,
    provider: ProviderId,
    key: String,
    endpoint: Option<String>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let key = if provider == ProviderId::CustomApi {
        let config = hamnava_core::load_config(&hamnava_core::config_path())
            .map_err(|_| WindowError::InvalidInput("Couldn't read custom API settings.".into()))?;
        super::custom_api::bind_key(&config.provider, endpoint.as_deref(), key)?
    } else {
        key
    };
    set_api_key_with(state.secrets.clone(), provider, key).await
}

/// `set_api_key`'s write, decoupled from `require_window`'s check and
/// from `State<AppState>`'s Tauri-specific extraction so it's directly
/// testable against a plain `Arc<dyn SecretStore>` (including
/// `hamnava_secrets::NullSecretStore`) without a running Tauri app —
/// the same split `window_guard.rs`'s own tests already use between the
/// guard check and the logic it protects.
async fn set_api_key_with(
    secrets: std::sync::Arc<dyn hamnava_secrets::SecretStore>,
    provider: ProviderId,
    key: String,
) -> Result<(), WindowError> {
    let secret_key = match provider {
        ProviderId::Anthropic => SecretKey::AnthropicApiKey,
        ProviderId::OpenAiCompat => SecretKey::OpenAiApiKey,
        ProviderId::CustomApi => SecretKey::CustomApiKey,
        ProviderId::Ollama | ProviderId::Credits => {
            // Ollama has no API key concept (§8.4 — it's a loopback
            // server with no auth). Nothing to store; report success
            // rather than a confusing failure for a form field the
            // Settings UI shouldn't even show for this provider.
            return Ok(());
        }
    };

    // `SecretStore::set` is synchronous and, on Linux, can block on a
    // D-Bus round trip to the Secret Service daemon (potentially behind
    // an unlock prompt) — run it on the blocking pool rather than
    // stalling this async command's worker thread.
    let result =
        tokio::task::spawn_blocking(move || secrets.set(secret_key, &Secret::new(key))).await;

    // §10's rule applies here too, not just to provider errors: the
    // curated message never interpolates the backend's own text (D-Bus
    // details, paths). The real error still reaches `tracing`, correlated
    // by nothing more than this log line since `set_api_key` has no
    // `CoreEvent::Failed`/`correlation_id` path of its own to thread one
    // through — a developer debugging this reads the log directly.
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(err)) => {
            tracing::error!(%err, "set_api_key: secret store write failed");
            Err(WindowError::Secrets(
                "Could not save the API key.".to_string(),
            ))
        }
        Err(join_err) => {
            tracing::error!(%join_err, "set_api_key: blocking task panicked");
            Err(WindowError::Secrets(
                "Could not save the API key.".to_string(),
            ))
        }
    }
}

/// Whether `provider`'s cloud-disclosure gate has already been
/// acknowledged. Ollama always returns `true` — it never leaves the
/// device, so there is nothing to acknowledge.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel` — the panel is the only caller, checking this
/// immediately before `submit_prompt` against a cloud provider.
// `Window` must be taken by value: Tauri's `#[command]` macro recognizes
// it as a special injected parameter (`tauri::ipc::CommandArg`) only in
// its owned form, so `&Window` isn't a `clippy::needless_pass_by_value`
// fix here — it would break argument extraction.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn disclosure_status(
    window: Window,
    provider: ProviderId,
    endpoint: Option<String>,
) -> Result<bool, WindowError> {
    require_window(&window, PANEL_ONLY)?;
    let config = hamnava_core::load_config(&hamnava_core::config_path()).unwrap_or_default();
    Ok(match provider {
        ProviderId::Credits => config.provider.credits_enabled,
        ProviderId::Ollama => true,
        ProviderId::Anthropic => config.provider.anthropic.disclosure_acknowledged,
        ProviderId::OpenAiCompat => config.provider.openai_compat.disclosure_acknowledged,
        ProviderId::CustomApi => {
            super::custom_api::reviewed_endpoint(&config.provider, endpoint.as_deref()).is_ok()
                && config.provider.custom_api.is_disclosed()
        }
    })
}

/// Records that the user has acknowledged `provider`'s disclosure gate.
///
/// Then asks the actor to reload config so its live `ProviderRegistry`
/// (and any future gating logic reading this flag) picks the change up
/// without an app restart.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel` — the panel is the only caller, recording the
/// acknowledgement right after the user confirms the disclosure prompt.
#[command]
pub async fn acknowledge_disclosure(
    window: Window,
    state: State<'_, AppState>,
    provider: ProviderId,
    endpoint: Option<String>,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    if provider == ProviderId::Ollama {
        return Ok(()); // Nothing to acknowledge; not an error to call anyway.
    }
    let speech = window
        .app_handle()
        .state::<std::sync::Arc<crate::speech::SpeechController>>()
        .inner()
        .clone();
    crate::speech::update_config(
        hamnava_core::config_path(),
        state.config_write.clone(),
        speech,
        move |mut config| {
            match provider {
                ProviderId::Anthropic => config.provider.anthropic.disclosure_acknowledged = true,
                ProviderId::OpenAiCompat => {
                    config.provider.openai_compat.disclosure_acknowledged = true;
                }
                ProviderId::CustomApi => {
                    super::custom_api::acknowledge(&mut config.provider, endpoint.as_deref())
                        .map_err(|_| hamnava_audio::TtsError::Worker)?;
                }
                ProviderId::Ollama | ProviderId::Credits => {}
            }
            Ok(config)
        },
    )
    .await
    .map_err(|_| WindowError::Secrets("Couldn't save settings.".into()))?;
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(())
}

/// The submitted Settings form, keeping what a stale form must not
/// overwrite: the panel's position, speech consent, the granted folders and
/// the connected apps (which change only through their own commands, saved
/// at once).
fn keep_saved(
    mut submitted: hamnava_core::Config,
    current: &hamnava_core::Config,
) -> hamnava_core::Config {
    submitted.panel.x = current.panel.x;
    submitted.panel.y = current.panel.y;
    submitted.files = current.files.clone();
    submitted.mcp.connectors.clone_from(&current.mcp.connectors);
    super::custom_api::preserve_consent(&mut submitted.provider, &current.provider);
    submitted
}

#[cfg(test)]
mod keep_saved_tests {
    #[test]
    fn saving_settings_keeps_the_folders_granted_since_the_form_opened() {
        let form = hamnava_core::Config::default();
        let mut saved = hamnava_core::Config::default();
        saved.files.granted = vec![std::path::PathBuf::from("C:/Essays")];
        saved.panel.x = Some(40);
        let kept = super::keep_saved(form, &saved);
        assert_eq!(kept.files, saved.files);
        assert_eq!(kept.panel.x, Some(40));
    }

    #[test]
    fn saving_settings_keeps_connectors_on_disk() {
        let form = hamnava_core::Config::default();
        let mut saved = hamnava_core::Config::default();
        saved.mcp.connectors = vec![hamnava_core::connectors::ConnectorState {
            id: "notion".into(),
            auto_tools: vec!["notion-create-pages".into()],
        }];
        let kept = super::keep_saved(form, &saved);
        assert_eq!(kept.mcp.connectors, saved.mcp.connectors);
    }
}

#[cfg(test)]
mod set_api_key_tests {
    use std::sync::Arc;

    use hamnava_secrets::{NullSecretStore, SecretStore};

    use super::{set_api_key_with, ProviderId, SecretKey, WindowError};

    #[tokio::test]
    async fn anthropic_writes_under_the_anthropic_key() {
        let store: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());
        set_api_key_with(store.clone(), ProviderId::Anthropic, "sk-ant-1".to_string())
            .await
            .expect("write succeeds");
        assert_eq!(
            store
                .get(SecretKey::AnthropicApiKey)
                .unwrap()
                .unwrap()
                .expose(),
            "sk-ant-1"
        );
        assert!(store.get(SecretKey::OpenAiApiKey).unwrap().is_none());
    }

    #[tokio::test]
    async fn openai_compat_writes_under_the_openai_key() {
        let store: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());
        set_api_key_with(
            store.clone(),
            ProviderId::OpenAiCompat,
            "sk-oa-1".to_string(),
        )
        .await
        .expect("write succeeds");
        assert_eq!(
            store
                .get(SecretKey::OpenAiApiKey)
                .unwrap()
                .unwrap()
                .expose(),
            "sk-oa-1"
        );
        assert!(store.get(SecretKey::AnthropicApiKey).unwrap().is_none());
    }

    #[tokio::test]
    async fn ollama_never_writes_anything() {
        let store: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());
        set_api_key_with(store.clone(), ProviderId::Ollama, "ignored".to_string())
            .await
            .expect("no-op succeeds");
        assert!(store.get(SecretKey::AnthropicApiKey).unwrap().is_none());
        assert!(store.get(SecretKey::OpenAiApiKey).unwrap().is_none());
    }

    #[tokio::test]
    async fn unavailable_store_returns_a_curated_error_not_the_backend_text() {
        let store: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let err = set_api_key_with(store, ProviderId::Anthropic, "sk-ant-1".to_string())
            .await
            .expect_err("unavailable store rejects the write");
        match &err {
            WindowError::Secrets(msg) => assert_eq!(msg.as_str(), "Could not save the API key."),
            WindowError::Forbidden { .. }
            | WindowError::Memory(_)
            | WindowError::InvalidInput(_) => {
                panic!("expected WindowError::Secrets with the curated message, got {err:?}")
            }
        }
    }
}

/// Triggers a fresh platform capability probe for the Settings window.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`.
#[command]
pub async fn probe_capabilities(
    window: Window,
    state: State<'_, AppState>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    // The actual probe lives in hamnava-platform (M1) and publishes a
    // CapabilityReport CoreEvent; this command just asks the actor to
    // re-run it. hamnava-core has no dedicated command variant for this
    // yet, so ReloadConfig re-triggers probing as a side effect per
    // §5.5 — replace with a dedicated variant if a later milestone adds
    // one.
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(())
}

/// Switches the active LLM provider.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`.
#[command]
pub async fn set_provider(
    window: Window,
    state: State<'_, AppState>,
    id: ProviderId,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _ = state.commands.send(CoreCommand::SetProvider { id }).await;
    Ok(())
}

/// Nodes returned per `memory_list`/`memory_search` call. The Inspector
/// is a browse/debug surface over the user's own data, not a paginated
/// production view — a flat cap keeps one query bounded without adding
/// UI-driven pagination this milestone doesn't need.
const INSPECTOR_PAGE_LIMIT: usize = 200;

/// Opens the memory database, running migrations first so a
/// never-before-written DB (no conversation has triggered extraction
/// yet) still has its schema rather than erroring on "no such table."
/// Shared by all three Inspector commands so the open/migrate/curate-error
/// steps aren't repeated three times.
fn open_memory_conn(
    secrets: &dyn hamnava_secrets::SecretStore,
) -> Result<rusqlite::Connection, WindowError> {
    let path = hamnava_core::memory_extraction::memory_db_path();
    let key = hamnava_memory::secrets::load_or_create_db_key(secrets).map_err(|err| {
        tracing::error!(%err, "inspector: could not load/create the memory db key");
        WindowError::Memory("Could not access the memory database.".to_string())
    })?;
    let mut conn = hamnava_memory::db::open_encrypted_or_set_aside(&path, &key).map_err(|err| {
        tracing::error!(%err, "inspector: could not open the memory database");
        WindowError::Memory("Could not open the memory database.".to_string())
    })?;
    hamnava_memory::migrations::SqliteSchemaMigrator
        .migrate_to_latest(&mut conn)
        .map_err(|err| {
            tracing::error!(%err, "inspector: could not migrate the memory database");
            WindowError::Memory("Could not open the memory database.".to_string())
        })?;
    Ok(conn)
}

/// Memory node list for the inspector: the `INSPECTOR_PAGE_LIMIT` most
/// recently created/updated nodes.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`, or [`WindowError::Memory`] if the database can't be
/// opened or queried.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn memory_list(window: Window, state: State<'_, AppState>) -> Result<Vec<Node>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let conn = open_memory_conn(state.secrets.as_ref())?;
    hamnava_memory::inspector::list_nodes(&conn, INSPECTOR_PAGE_LIMIT, 0).map_err(|err| {
        tracing::error!(%err, "inspector: memory_list query failed");
        WindowError::Memory("Could not list memory nodes.".to_string())
    })
}

/// Memory node search for the inspector: a case-insensitive substring
/// match over `name`/`body`, per `hamnava_memory::inspector::search_nodes`.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`, or [`WindowError::Memory`] if the database can't be
/// opened or queried.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn memory_search(
    window: Window,
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<Node>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let conn = open_memory_conn(state.secrets.as_ref())?;
    hamnava_memory::inspector::search_nodes(&conn, &query, INSPECTOR_PAGE_LIMIT).map_err(|err| {
        tracing::error!(%err, "inspector: memory_search query failed");
        WindowError::Memory("Could not search memory nodes.".to_string())
    })
}

/// Memory node delete for the inspector.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`, or [`WindowError::Memory`] if the database can't be
/// opened or the delete fails.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn memory_delete(
    window: Window,
    state: State<'_, AppState>,
    node_id: String,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let conn = open_memory_conn(state.secrets.as_ref())?;
    hamnava_memory::inspector::delete_node(&conn, &node_id).map_err(|err| {
        tracing::error!(%err, "inspector: memory_delete failed");
        WindowError::Memory("Could not delete the memory node.".to_string())
    })
}

/// Opens (or shows) the Settings window. Reachable from the panel's
/// gear icon.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// Async on purpose: on Windows, building a window from a synchronous
// command deadlocks the main thread and leaves the new window blank white.
#[allow(clippy::needless_pass_by_value, clippy::unused_async)]
#[command]
pub async fn open_settings(window: Window) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    let _ = crate::windows::settings::get_or_create_settings_window(window.app_handle());
    Ok(())
}

/// Quits Hamnava; the run loop's exit handler does the orderly shutdown.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `settings`.
// Owned `Window`: see `pet_uses_layer_shell`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn quit_app(window: Window) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    window.app_handle().exit(0);
    Ok(())
}

/// Provider sign-up and docs pages Settings may open. Fixed here so the
/// webview can never open an arbitrary address.
const HELP_LINKS: &[(&str, &str)] = &[
    (
        "anthropic_keys",
        "https://console.anthropic.com/settings/keys",
    ),
    ("anthropic_docs", "https://docs.claude.com/en/api/overview"),
    ("openai_keys", "https://platform.openai.com/api-keys"),
    ("openai_docs", "https://platform.openai.com/docs/quickstart"),
    ("openrouter_keys", "https://openrouter.ai/settings/keys"),
    ("openrouter_docs", "https://openrouter.ai/docs/quickstart"),
    ("ollama_download", "https://ollama.com/download"),
    ("ollama_vision", "https://ollama.com/search?c=vision"),
    ("gemini_keys", "https://aistudio.google.com/apikey"),
    ("anki_addon", "https://ankiweb.net/shared/info/124672614"),
];

/// Opens one of [`HELP_LINKS`] in the default browser.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside `settings`, or
/// [`WindowError::InvalidInput`] for an unknown link or a failed launch.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn open_help_link(window: Window, link: String) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let (_, url) = HELP_LINKS
        .iter()
        .find(|(key, _)| *key == link)
        .ok_or_else(|| WindowError::InvalidInput("Unknown link.".into()))?;
    open::that_detached(url)
        .map_err(|_| WindowError::InvalidInput("Couldn't open your browser.".into()))
}

/// Opens (or shows) the merged Settings/Memory window on its Memory tab.
/// Reachable from the panel's menu.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// Async on purpose: on Windows, building a window from a synchronous
// command deadlocks the main thread and leaves the new window blank white.
#[allow(clippy::needless_pass_by_value, clippy::unused_async)]
#[command]
pub async fn open_inspector(window: Window) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    let _ = crate::windows::settings::get_or_create_memory_window(window.app_handle());
    Ok(())
}

/// Renders `text` — an assistant response's full accumulated text,
/// called once after `ResponseComplete` fires — as sanitized HTML.
///
/// Not window-guarded via `require_window`: it's a stateless, read-only
/// text transform with no access to `AppState`, unlike the
/// session/secrets commands `require_window` protects (SEC-24's guard
/// exists to stop the wrong window reaching actor/secrets state, not to
/// gate every command in the crate).
#[allow(clippy::needless_pass_by_value)]
#[command]
#[must_use]
pub fn render_markdown(text: String) -> String {
    crate::markdown::render(&text)
}

/// Reports whether the pet window is running on gtk-layer-shell (Linux Wayland).
///
/// The frontend calls this once at mount to choose a drag strategy: native
/// OS window dragging elsewhere, or manual delta-based dragging here —
/// layer-shell surfaces have no `xdg_toplevel` move request to hand a
/// native drag to.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `Window` must be taken by value: Tauri's `#[command]` macro recognizes
// it as a special injected parameter (`tauri::ipc::CommandArg`) only in
// its owned form, so `&Window` isn't a `clippy::needless_pass_by_value`
// fix here — it would break argument extraction. Same reasoning applies
// to `State`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn pet_uses_layer_shell(
    window: Window,
    state: State<'_, LayerShellActive>,
) -> Result<bool, WindowError> {
    require_window(&window, PANEL_ONLY)?;
    Ok(state.0)
}

/// Largest width/height (logical px) the webview may request for any pet
/// layout region; the webview is untrusted input.
const MAX_LAYOUT_DIMENSION: u32 = 2000;

/// Snapshots the sprite's displayed position and the monitor size at the
/// start of a gtk-layer-shell drag.
///
/// [`pet_drag_delta`] measures every event against this fixed origin
/// rather than frame-to-frame deltas — see the internal `DragOrigin` documentation.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `WebviewWindow`/`State` must be taken by value for the same reason as
// `Window` above: Tauri's `#[command]` macro only recognizes them as
// special injected parameters in their owned form.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn pet_drag_start(
    window: WebviewWindow,
    position: State<'_, PetPosition>,
    origin: State<'_, DragOrigin>,
) -> Result<(), WindowError> {
    let plain_window = AsRef::<tauri::Webview<_>>::as_ref(&window).window();
    require_window(&plain_window, PANEL_ONLY)?;
    let current = *position
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let screen = screen_size(&window).unwrap_or((UNBOUNDED_SCREEN, UNBOUNDED_SCREEN));
    *origin
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(DragSession {
        origin: current,
        screen,
    });
    Ok(())
}

/// Moves the pet to `origin + (dx, dy)`, returning the displayed sprite
/// position.
///
/// `(dx, dy)` is an offset from the drag's fixed grab point, set by
/// [`pet_drag_start`]. The window is placed with `place_window`, so the
/// current chat layout (bubble above, bar below) is respected and the
/// window stays on-screen. Only meaningful on the gtk-layer-shell path;
/// no-op (returns `(0, 0)`) elsewhere.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `WebviewWindow`/`State` must be taken by value for the same reason as
// `Window` above: Tauri's `#[command]` macro only recognizes them as
// special injected parameters in their owned form.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn pet_drag_delta(
    window: WebviewWindow,
    position: State<'_, PetPosition>,
    origin: State<'_, DragOrigin>,
    layout_state: State<'_, PetLayoutState>,
    dx: i32,
    dy: i32,
) -> Result<(i32, i32), WindowError> {
    let plain_window = AsRef::<tauri::Webview<_>>::as_ref(&window).window();
    require_window(&plain_window, PANEL_ONLY)?;
    #[cfg(target_os = "linux")]
    {
        let session = *origin
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(session) = session else {
            return Ok(*position
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner));
        };
        let layout = *layout_state
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = (
            session.origin.0.saturating_add(dx),
            session.origin.1.saturating_add(dy),
        );
        let window_pos = place_window(layout, target, session.screen.0, session.screen.1);
        let displayed = sprite_from_window(layout, window_pos);
        *position
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = displayed;
        crate::windows::panel::move_pet(&window, window_pos);
        Ok(displayed)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (position, origin, layout_state, dx, dy);
        Ok((0, 0))
    }
}

/// Webview-supplied description of the pet's current chat layout.
#[derive(serde::Deserialize)]
pub struct PetLayoutRequest {
    /// Content width in logical px (the sprite's width when chat is closed).
    pub width: u32,
    /// Height of the reply-bubble region above the sprite.
    pub above: u32,
    /// Height of the chat icon / bar region below the sprite.
    pub below: u32,
    /// Whether the chat bar is open and needs keyboard input.
    pub typing: bool,
}

/// Resizes the pet window for the current chat layout while keeping the
/// sprite where it is (clamped on-screen), and toggles keyboard input.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `WebviewWindow`/`State` must be taken by value for the same reason as
// `Window` above: Tauri's `#[command]` macro only recognizes them as
// special injected parameters in their owned form.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn pet_layout(
    window: WebviewWindow,
    position: State<'_, PetPosition>,
    layout_state: State<'_, PetLayoutState>,
    layer_shell: State<'_, LayerShellActive>,
    typing_state: State<'_, TypingState>,
    request: PetLayoutRequest,
) -> Result<(), WindowError> {
    let plain_window = AsRef::<tauri::Webview<_>>::as_ref(&window).window();
    require_window(&plain_window, PANEL_ONLY)?;
    let layer_shell = layer_shell.0;
    let old = *layout_state
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tracked = *position
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Native dragging may have moved the window before its debounced save.
    let sprite_now = sprite_position_from_os(&window, old, tracked, layer_shell);
    let new = PetLayout {
        sprite: old.sprite,
        width: request.width.min(MAX_LAYOUT_DIMENSION),
        above: request.above.min(MAX_LAYOUT_DIMENSION),
        below: request.below.min(MAX_LAYOUT_DIMENSION),
    };
    let (screen_width, screen_height) =
        screen_size(&window).unwrap_or((UNBOUNDED_SCREEN, UNBOUNDED_SCREEN));
    let window_pos = place_window(new, sprite_now, screen_width, screen_height);
    apply_placement(&window, new, window_pos);
    let was_typing = typing_state
        .0
        .swap(request.typing, std::sync::atomic::Ordering::Relaxed);
    set_typing(
        &window,
        layer_shell,
        request.typing,
        typing_started(was_typing, request.typing),
    );
    *layout_state
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = new;
    *position
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = sprite_from_window(new, window_pos);
    Ok(())
}

/// Limits the pet window's clickable area to one rectangle.
///
/// The rectangle is in logical px, window-relative; clicks elsewhere fall
/// through to the desktop. This keeps transparent parts from blocking
/// other apps. No-op off Linux; Windows/macOS use frontend cursor polling.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `WebviewWindow` must be taken by value: Tauri's `#[command]` macro only
// recognizes it as an injected parameter in its owned form.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn pet_input_region(
    window: WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), WindowError> {
    let plain_window = AsRef::<tauri::Webview<_>>::as_ref(&window).window();
    require_window(&plain_window, PANEL_ONLY)?;
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::WidgetExt;
        if let Ok(gtk_window) = window.gtk_window() {
            let cap = i32::try_from(MAX_LAYOUT_DIMENSION).unwrap_or(2000);
            let rect = gtk::cairo::RectangleInt::new(
                x.clamp(0, cap),
                y.clamp(0, cap),
                i32::try_from(width.min(MAX_LAYOUT_DIMENSION)).unwrap_or(cap),
                i32::try_from(height.min(MAX_LAYOUT_DIMENSION)).unwrap_or(cap),
            );
            gtk_window
                .input_shape_combine_region(Some(&gtk::cairo::Region::create_rectangle(&rect)));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (window, x, y, width, height);
    Ok(())
}

/// Syncs the sprite's position from the OS (native-drag platforms) and
/// persists it to `[panel]` in `config.toml`.
///
/// Skipped when the position isn't knowable (plain Wayland window), when
/// `config.toml` fails to parse (writing then would replace the user's
/// whole configuration with defaults), or when nothing changed.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] if called from any window other
/// than `panel`.
// `WebviewWindow`/`State` must be taken by value for the same reason as
// `Window` above: Tauri's `#[command]` macro only recognizes them as
// special injected parameters in their owned form.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub async fn save_pet_position(
    window: WebviewWindow,
    state: State<'_, AppState>,
    position: State<'_, PetPosition>,
    layout_state: State<'_, PetLayoutState>,
    layer_shell: State<'_, LayerShellActive>,
) -> Result<(), WindowError> {
    let plain_window = AsRef::<tauri::Webview<_>>::as_ref(&window).window();
    require_window(&plain_window, PANEL_ONLY)?;
    let layer_shell = layer_shell.0;
    if !position_known(layer_shell) {
        return Ok(());
    }
    let layout = *layout_state
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tracked = *position
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let sprite = sprite_position_from_os(&window, layout, tracked, layer_shell);
    let (x, y) = screen_size(&window).map_or(sprite, |(width, height)| {
        clamp_rect(
            sprite.0,
            sprite.1,
            layout.sprite,
            layout.sprite,
            width,
            height,
        )
    });
    *position
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = (x, y);

    let speech = window
        .app_handle()
        .state::<std::sync::Arc<crate::speech::SpeechController>>()
        .inner()
        .clone();
    let _ = crate::speech::update_config(
        hamnava_core::config_path(),
        state.config_write.clone(),
        speech,
        move |mut config| {
            config.panel.x = Some(x);
            config.panel.y = Some(y);
            Ok(config)
        },
    )
    .await;
    Ok(())
}

/// Shown in the pet's bubble when capture can't start.
const SNIP_UNAVAILABLE: &str = "Screen capture isn't available on this system.";

/// A selection from the snip window, as fractions (0–1) of the shown image.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct SnipRectDto {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width; negative for a right-to-left drag.
    pub width: f64,
    /// Height; negative for a bottom-to-top drag.
    pub height: f64,
}

/// `snip-ready` payload: a thumbnail of the snip now waiting in the slot.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SnipReady {
    /// Selection generation; late results never revive dismissed pet drafts.
    #[serde(rename = "selectionId")]
    pub selection_id: u64,
    /// `data:image/jpeg;base64,…` of the encoded snip.
    pub thumb: String,
    /// Encoded width in pixels.
    pub width: u32,
    /// Encoded height in pixels.
    pub height: u32,
}

fn emit_snip_error(app: &AppHandle, id: u64, message: &str) {
    if let Err(err) = app.emit_to(
        "panel",
        "snip-error",
        serde_json::json!({ "selectionId": id, "message": message }),
    ) {
        tracing::warn!(%err, "failed to emit snip-error");
    }
}

/// Whether this platform can capture the screen (the pet hides ✂ if not).
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the panel window.
// Tauri hands commands their arguments by value.
#[allow(clippy::needless_pass_by_value, clippy::unused_async)]
#[command]
pub async fn pet_snip_available(
    window: Window,
    snip: State<'_, SnipState>,
) -> Result<bool, WindowError> {
    require_window(&window, PANEL_ONLY)?;
    Ok(snip.platform.capturer().is_some())
}

/// Captures one frame and opens the full-screen snip window over it. A
/// capture problem is reported to the pet as `snip-error`, never as a
/// command error, and no window opens.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the panel window.
// Async on purpose: on Windows, building a window from a synchronous
// command deadlocks the main thread.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub async fn pet_snip_start(
    app: AppHandle,
    window: Window,
    snip: State<'_, SnipState>,
    voice: State<'_, crate::voice::VoiceController>,
    state: State<'_, AppState>,
) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    // A second press while the overlay is open finishes the selection (the
    // whole screen if nothing was circled); capturing again would grab the
    // overlay itself. Checked before voice: Ask keeps the mic live meanwhile.
    if crate::windows::snip::snip_window_open(&app) {
        if snip.current().is_none() {
            return Err(WindowError::InvalidInput(
                "The previous selection is closing. Try again.".into(),
            ));
        }
        let _ = app.emit_to(crate::windows::snip::SNIP_LABEL, "snip-finish", ());
        return Ok(());
    }
    if voice.status().active_session.is_some() {
        return Err(WindowError::InvalidInput(
            "Finish voice input before selecting a snip.".into(),
        ));
    }
    // Ignore duplicate presses while capture/portal consent is pending.
    let Ok(_capturing) = snip.capture_session.try_lock() else {
        // An error, not a silent Ok: the panel must not wait for a snip-ended that never comes.
        return Err(WindowError::InvalidInput(
            "The previous capture is still finishing. Try again.".into(),
        ));
    };
    // Another capture may have opened the overlay between the first check
    // and acquiring the session lock.
    if crate::windows::snip::snip_window_open(&app) {
        return Ok(());
    }
    let Some(id) = snip.begin() else {
        return Ok(());
    };
    let _ = app.emit_to("panel", "snip-started", id);
    let Some(capturer) = snip.platform.capturer() else {
        snip.choose(id, SnipOutcome::Error);
        emit_snip_error(&app, id, SNIP_UNAVAILABLE);
        end_selection(&app, id);
        return Ok(());
    };
    let started = std::time::Instant::now();
    // Windows excludes the overlay from capture, so it can show before the
    // frame is read. Elsewhere it would land in the frame (and over a portal
    // consent dialog), so it shows only once the frame is held.
    let show_first = cfg!(windows);
    if show_first && !show_snip(&app, &snip, id, started) {
        return Ok(());
    }
    // The saved token, shared with prompt captures, so a snip never re-asks.
    let result = hamnava_core::capture_frame(capturer.as_ref(), state.secrets.clone()).await;
    tracing::info!(ms = started.elapsed().as_millis(), "snip: captured");
    if snip.current() != Some(id) {
        if let Ok(frame) = result {
            crate::windows::snip::discard(Some(frame));
        }
        return Ok(());
    }
    match result {
        Ok(frame) => {
            if !snip.hold_for(id, frame) {
                return Ok(());
            }
        }
        Err(err) => {
            tracing::warn!(%err, "snip capture failed");
            snip.choose(id, SnipOutcome::Error);
            emit_snip_error(&app, id, "Couldn't capture your screen.");
            crate::windows::snip::close_snip_window(&app);
            return Ok(());
        }
    }
    if !show_first && !show_snip(&app, &snip, id, started) {
        return Ok(());
    }
    // The page holds back a finished stroke until the frame exists.
    let _ = app.emit_to(crate::windows::snip::SNIP_LABEL, "snip-armed", id);
    Ok(())
}

/// Shows the overlay for selection `id`; on failure ends the selection and returns false.
fn show_snip(app: &AppHandle, snip: &SnipState, id: u64, started: std::time::Instant) -> bool {
    if let Err(err) = crate::windows::snip::show_snip_window(app, id) {
        tracing::warn!(%err, "failed to open the snip window");
        snip.choose(id, SnipOutcome::Error);
        emit_snip_error(app, id, "Couldn't open the snip window.");
        crate::windows::snip::close_snip_window(app);
        return false;
    }
    tracing::info!(ms = started.elapsed().as_millis(), "snip: window shown");
    true
}

/// Crops the held frame to `rect`, parks it in the snip slot, closes the
/// snip window and sends the pet a `snip-ready` thumbnail.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the snip window. Crop and
/// encode problems close the window and reach the pet as `snip-error`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub async fn snip_commit(
    app: AppHandle,
    window: Window,
    snip: State<'_, SnipState>,
    rect: SnipRectDto,
    tabs: State<'_, crate::windows::agents::TabsState>,
) -> Result<(), WindowError> {
    require_window(&window, SNIP_ONLY)?;
    let Some(id) = snip.current() else {
        return Ok(());
    };
    let Some(frame) = snip.take() else {
        crate::windows::snip::close_snip_window(&app);
        return Ok(());
    };
    let mut crop = hamnava_vision::CropRect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    };
    let monitor = snip.platform.monitor_bounds(frame.monitor);
    let overlay = crate::windows::snip::window_bounds(&window);
    tracing::info!(
        ?monitor,
        ?overlay,
        frame_w = frame.width,
        frame_h = frame.height,
        "snip: geometry"
    );
    let hit = match (overlay, crate::windows::agents::tabs_window_geometry(&app)) {
        (Some(overlay), Some((origin, scale, bounds))) => tabs.hit(
            origin,
            scale,
            bounds,
            crate::windows::agents::circle_on_screen(crop, overlay),
        ),
        _ => crate::windows::agents::CircleHit::Image,
    };
    let circled_ids = match &hit {
        crate::windows::agents::CircleHit::Image => Vec::new(),
        crate::windows::agents::CircleHit::Workers(ids)
        | crate::windows::agents::CircleHit::WorkersAndImage(ids) => ids.clone(),
    };
    if matches!(hit, crate::windows::agents::CircleHit::Workers(_)) {
        // Only tabs were circled: their workers, and no screenshot.
        crate::windows::snip::discard(Some(frame));
        if crate::windows::agents::settle_circle(&snip, id, hit, None) {
            emit_workers_circled(&app, id, &circled_ids).await;
        }
        crate::windows::snip::close_snip_window(&app);
        return Ok(());
    }
    if let (Some(monitor), Some(overlay)) = (monitor, overlay) {
        crop = crate::windows::snip::window_to_monitor(crop, overlay, monitor);
    }
    let placement = monitor.map(|bounds| crate::windows::snip::placement(bounds, crop));
    let encoded = tauri::async_runtime::spawn_blocking(move || {
        hamnava_vision::crop_frame(frame, crop).and_then(hamnava_vision::encode_frame)
    })
    .await;
    if snip.current() != Some(id) {
        return Ok(());
    }
    let Ok(Ok(image)) = encoded else {
        snip.choose(id, SnipOutcome::Error);
        emit_snip_error(&app, id, "That selection didn't work. Try a bigger area.");
        crate::windows::snip::close_snip_window(&app);
        return Ok(());
    };
    let ready = SnipReady {
        selection_id: id,
        thumb: data_url(&image),
        width: image.width,
        height: image.height,
    };
    if !crate::windows::agents::settle_circle(
        &snip,
        id,
        hit,
        Some((
            placement,
            hamnava_llm::ImagePayload {
                jpeg_bytes: image.bytes.expose().to_vec(),
                width: image.width,
                height: image.height,
            },
        )),
    ) {
        return Ok(());
    }
    if let Err(err) = app.emit_to("panel", "snip-ready", ready) {
        tracing::warn!(%err, "failed to emit snip-ready");
    }
    if !circled_ids.is_empty() {
        emit_workers_circled(&app, id, &circled_ids).await;
    }
    crate::windows::snip::close_snip_window(&app);
    Ok(())
}

/// Tells the pet which workers a circle selected, by name, for its chip.
/// A worker that has already left the roster is named by its id.
async fn emit_workers_circled(app: &AppHandle, selection_id: u64, ids: &[hamnava_core::WorkerId]) {
    #[derive(Clone, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct WorkersCircled {
        selection_id: u64,
        workers: Vec<hamnava_core::WorkerLabel>,
    }
    let roster = app.state::<AppState>().session.workers().await;
    let workers = ids
        .iter()
        .map(|id| hamnava_core::WorkerLabel {
            id: *id,
            name: roster
                .iter()
                .find(|worker| worker.id == *id)
                .map_or_else(|| id.to_string(), |worker| worker.name.clone()),
        })
        .collect();
    let payload = WorkersCircled {
        selection_id,
        workers,
    };
    if let Err(err) = app.emit_to("panel", "workers-circled", payload) {
        tracing::warn!(%err, "failed to emit workers-circled");
    }
}

/// Drops the workers circled for the next prompt: the user removed the chip.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] outside the panel.
// Tauri extracts `Window` owned; see `config_get`.
#[allow(clippy::needless_pass_by_value)]
#[command]
pub fn circled_clear(window: Window, snip: State<'_, SnipState>) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    snip.slot.clear_circled();
    Ok(())
}

/// Abandons the snip: zeroizes the frame and closes the window.
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the snip window.
#[allow(clippy::needless_pass_by_value, clippy::unused_async)]
#[command]
pub async fn snip_cancel(
    app: AppHandle,
    window: Window,
    snip: State<'_, SnipState>,
) -> Result<(), WindowError> {
    require_window(&window, SNIP_ONLY)?;
    snip.discard();
    crate::windows::snip::close_snip_window(&app);
    Ok(())
}

/// Drops a pending snip (the pet's chip was removed or the chat closed).
///
/// # Errors
///
/// Returns [`WindowError::Forbidden`] outside the panel window.
#[allow(clippy::needless_pass_by_value, clippy::unused_async)]
#[command]
pub async fn pet_snip_clear(window: Window, snip: State<'_, SnipState>) -> Result<(), WindowError> {
    require_window(&window, PANEL_ONLY)?;
    if let Some(id) = snip.abandon() {
        crate::windows::snip::emit_ended(window.app_handle(), id, SnipOutcome::Cancelled);
        crate::windows::snip::close_snip_window(window.app_handle());
    }
    Ok(())
}

#[cfg(test)]
mod mcp_preset_tests {
    use super::mcp_preset;

    #[tokio::test]
    #[ignore = "downloads Node.js and both curated npm packages"]
    async fn private_runtime_installs_and_probes_both_presets() {
        let parent = tempfile::tempdir().unwrap();
        let runtime = crate::bridge::mcp_runtime::ensure(parent.path().to_owned())
            .await
            .unwrap();
        for name in ["files", "web"] {
            let (package, entry) = mcp_preset(name).unwrap();
            let dir = parent.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            super::npm_install(&dir, package, &runtime).await.unwrap();
            let mut args = vec![dir.join(entry).to_string_lossy().into_owned()];
            if name == "files" {
                args.push(parent.path().to_string_lossy().into_owned());
            }
            let tools = hamnava_core::mcp_settings::probe(
                hamnava_core::McpServerConfig {
                    name: name.into(),
                    command: runtime.node.to_string_lossy().into_owned(),
                    args,
                    env_keys: vec![],
                    enabled_tools: vec![],
                    auto_tools: vec![],
                },
                std::sync::Arc::new(hamnava_secrets::NullSecretStore::new()),
            )
            .await
            .unwrap();
            assert!(!tools.is_empty(), "no tools from {name}");
        }
    }

    #[test]
    fn allowlist_maps_known_presets_and_rejects_others() {
        assert_eq!(
            mcp_preset("web"),
            Some((
                "mcp-fetch-server@1.1.2",
                "node_modules/mcp-fetch-server/dist/index.js"
            ))
        );
        assert!(
            mcp_preset("files").is_some_and(|(pkg, _)| pkg.ends_with("server-filesystem@2.0.0"))
        );
        assert!(mcp_preset("threejs").is_some_and(|(pkg, _)| pkg == "mcp-remote@0.16.5"));
        assert_eq!(mcp_preset("left-pad"), None);
        assert_eq!(mcp_preset("../web"), None);
    }
}
