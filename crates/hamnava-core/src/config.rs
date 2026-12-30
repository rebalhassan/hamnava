//! TOML configuration, loaded from `$XDG_CONFIG_HOME/hamnava/config.toml`.
//! Every field is defaulted so a missing or partial file still boots.
//! Unknown keys are denied — a typo in a security setting must fail loudly
//! rather than silently take the default. See `DESIGN_Core.md` §5.5.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use crate::error::ConfigError;
use crate::types::ProviderId;

/// Computes `$XDG_CONFIG_HOME/hamnava/config.toml`, falling back to
/// `$HOME/.config/hamnava/config.toml` per the XDG base directory spec
/// when `XDG_CONFIG_HOME` is unset.
///
/// # Examples
/// ```
/// use hamnava_core::config_path;
///
/// let path = config_path();
/// assert!(path.ends_with("hamnava/config.toml"));
/// ```
#[must_use]
pub fn config_path() -> PathBuf {
    let path = crate::paths::config_dir().join("config.toml");
    crate::paths::migrate_legacy(&path, Path::new(".config/hamnava/config.toml"));
    path
}

/// Loads `Config` from `path`. A missing file yields `Config::default()`.
///
/// # Errors
/// Returns `ConfigError::Io` if `path` exists but can't be read, or
/// `ConfigError::Parse` if its contents aren't valid TOML for this schema
/// (including unknown keys, which `#[serde(deny_unknown_fields)]` rejects).
///
/// # Examples
/// ```
/// use hamnava_core::load_config;
///
/// let config = load_config(std::path::Path::new("/nonexistent/config.toml"))
///     .expect("a missing file loads defaults");
/// assert_eq!(config.panel.width, 56);
/// ```
pub fn load_config(path: &Path) -> Result<Config, ConfigError> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Config::default());
        }
        Err(source) => {
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    let config: Config = toml::from_str(&contents)?;
    config.provider.validate_custom_api()?;
    Ok(config)
}

/// Serializes `config` to TOML and writes it to `path`, creating the
/// parent directory first if it doesn't exist yet.
///
/// # Errors
/// Returns `ConfigError::Serialize` if `config` fails to serialize (not
/// expected for a well-formed `Config`), or `ConfigError::Io` if the
/// parent directory can't be created or the file can't be written.
///
/// # Examples
/// ```
/// use hamnava_core::{save_config, Config};
///
/// let mut path = std::env::temp_dir();
/// path.push(format!("hamnava-core-save-config-doctest-{}", std::process::id()));
/// save_config(&path, &Config::default()).expect("write succeeds");
/// std::fs::remove_file(&path).ok();
/// ```
pub fn save_config(path: &Path, config: &Config) -> Result<(), ConfigError> {
    config.provider.validate_custom_api()?;
    let toml = toml::to_string_pretty(config)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    // Crash-safe: write a sibling temp file, sync it, then rename over `path`.
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp_name);
    let io_err = |source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    };
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, toml.as_bytes())?;
        file.sync_all()
    };
    if let Err(source) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(source));
    }
    std::fs::rename(&tmp, path).map_err(|source| {
        let _ = std::fs::remove_file(&tmp);
        io_err(source)
    })
}

/// The full, defaulted application configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Local MCP server declarations, with no environment values.
    pub mcp: McpConfig,
    /// Local voice input settings.
    pub voice: hamnava_audio::VoiceConfig,
    /// Independent cloud voice output settings and consent.
    pub tts: hamnava_audio::TtsConfig,
    /// LLM provider selection and per-provider settings.
    pub provider: ProviderConfig,
    /// Panel window placement and hotkey.
    pub panel: PanelConfig,
    /// Agent loop limits and availability.
    pub agent: AgentConfig,
    /// Background worker limits.
    pub agents: AgentsConfig,
    /// Web search for agents. The user's own Tavily key lives in the secret
    /// store, never here.
    pub search: SearchConfig,
    /// The folders file tools may touch.
    pub files: FilesConfig,
    /// Memory retrieval and write settings.
    pub memory: MemoryConfig,
    /// The user-editable parts of the system prompt.
    pub prompt: PromptConfig,
    /// Retired per-tool approvals, still read so older files load; ignored.
    /// Computer use is now granted once per app session instead.
    pub approvals: ApprovalConfig,
}

/// Actions the user chose to stop confirming. MCP tools keep using
/// `McpServerConfig::auto_tools`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ApprovalConfig {
    /// Built-in tools set to Always allow; each must be in `PREAPPROVABLE_TOOLS`.
    #[serde(deserialize_with = "without_retired_tools")]
    pub builtin_auto: Vec<String>,
    /// Built-in tools set to Ask, even where they run unconfirmed by default.
    #[serde(deserialize_with = "without_retired_tools")]
    pub builtin_ask: Vec<String>,
    /// Built-in tools set to Never; the model is not offered them.
    #[serde(deserialize_with = "without_retired_tools")]
    pub builtin_never: Vec<String>,
}

/// Tools that no longer exist. A setting saved for one is dropped on read,
/// not carried to its replacement: `find_on_screen` only looked, while its
/// replacement `click_on` clicks, so an old Always allow must not apply.
const RETIRED_TOOLS: [&str; 1] = ["find_on_screen"];

fn without_retired_tools<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    let mut tools = Vec::<String>::deserialize(deserializer)?;
    tools.retain(|tool| !RETIRED_TOOLS.contains(&tool.as_str()));
    Ok(tools)
}

impl ApprovalConfig {
    /// Checks every entry is a configurable built-in tool listed at most once.
    ///
    /// # Errors
    /// Returns a user-facing message naming the first invalid tool.
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::ApprovalConfig;
    /// let approvals = ApprovalConfig { builtin_auto: vec!["click".into()], ..Default::default() };
    /// assert!(approvals.validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for tool in self
            .builtin_auto
            .iter()
            .chain(&self.builtin_ask)
            .chain(&self.builtin_never)
        {
            if !hamnava_agent::PREAPPROVABLE_TOOLS.contains(&tool.as_str()) {
                return Err(format!("{tool} can't be configured."));
            }
            if !seen.insert(tool) {
                return Err(format!("{tool} has more than one setting."));
            }
        }
        Ok(())
    }
}

/// One configurable built-in tool as the Tools settings page lists it.
#[derive(Debug, Clone, Serialize)]
pub struct BuiltinTool {
    /// Tool name, as stored in [`ApprovalConfig`].
    pub name: String,
    /// What the tool does, as the model is told.
    pub description: String,
    /// Whether the tool asks first when the user has not chosen.
    pub asks_by_default: bool,
}

/// Every built-in tool the user can set to Always allow, Ask or Never.
///
/// # Errors
/// Returns [`hamnava_agent::AgentError::PolicyFile`] if the bundled policy fails to load.
///
/// # Examples
/// ```
/// let tools = hamnava_core::builtin_tools().unwrap();
/// assert!(tools.iter().any(|t| t.name == "click" && t.asks_by_default));
/// ```
pub fn builtin_tools() -> Result<Vec<BuiltinTool>, hamnava_agent::AgentError> {
    use hamnava_agent::policy::rules::{PolicyFile, RuleAction};
    let policy = PolicyFile::load_bundled()?;
    Ok(hamnava_agent::schema::builtin_schemas()
        .into_iter()
        .filter(|tool| hamnava_agent::PREAPPROVABLE_TOOLS.contains(&tool.name.as_str()))
        .map(|tool| BuiltinTool {
            asks_by_default: policy.defaults.get(&tool.name) != Some(&RuleAction::Auto),
            name: tool.name,
            description: tool.description,
        })
        .collect())
}

/// Local stdio servers, disabled until individual tools are enabled.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct McpConfig {
    /// Configured servers, at most twenty.
    pub servers: Vec<McpServerConfig>,
    /// Apps connected on the Connectors page.
    pub connectors: Vec<crate::connectors::ConnectorState>,
}
/// One server configuration. Secret values belong only in the keychain.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct McpServerConfig {
    /// Unique lowercase identifier.
    pub name: String,
    /// Executable name or path.
    pub command: String,
    /// Separate executable arguments, never a shell expression.
    #[serde(default)]
    pub args: Vec<String>,
    /// Names of environment variables stored in the keychain.
    #[serde(default)]
    pub env_keys: Vec<String>,
    /// Tool names explicitly enabled by the user.
    #[serde(default)]
    pub enabled_tools: Vec<String>,
    /// Enabled tool names explicitly allowed without confirmation.
    #[serde(default)]
    pub auto_tools: Vec<String>,
}
impl McpConfig {
    /// Validates names, server count, commands, and permission subsets.
    ///
    /// # Errors
    /// Returns a plain validation error for invalid or duplicate declarations.
    pub fn validate(&self) -> Result<(), String> {
        if self.servers.len() > 20 {
            return Err("at most 20 MCP servers are allowed".into());
        }
        let mut names = std::collections::HashSet::new();
        for server in &self.servers {
            if server.name.is_empty()
                || server.name.len() > 32
                || !server
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c))
            {
                return Err(
                    "MCP server names use 1–32 lowercase letters, digits, underscores or hyphens"
                        .into(),
                );
            }
            if !names.insert(&server.name) {
                return Err("MCP server names must be unique".into());
            }
            if server.command.trim().is_empty()
                || server.command.contains('\0')
                || server.args.iter().any(|arg| arg.contains('\0'))
            {
                return Err("MCP executable and arguments must be valid".into());
            }
            if server
                .env_keys
                .iter()
                .any(|key| key.is_empty() || key.contains(['=', '\0']))
            {
                return Err("invalid MCP environment variable name".into());
            }
            if server
                .auto_tools
                .iter()
                .any(|tool| !server.enabled_tools.contains(tool))
            {
                return Err("always-allow tools must also be enabled".into());
            }
        }
        Ok(())
    }
}
/// Import results separate non-secret config from keychain environment values.
pub type McpImport = Vec<(McpServerConfig, Vec<(String, String)>)>;
/// Parses Claude Desktop's mcpServers format without persisting secrets.
///
/// # Errors
/// Returns a redacted error for malformed or invalid declarations.
pub fn parse_claude_desktop_json(text: &str) -> Result<McpImport, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Import {
        #[serde(rename = "mcpServers")]
        servers: std::collections::BTreeMap<String, ImportedServer>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ImportedServer {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: std::collections::BTreeMap<String, String>,
    }
    let import: Import =
        serde_json::from_str(text).map_err(|_| "invalid Claude Desktop MCP JSON")?;
    let imported: McpImport = import
        .servers
        .into_iter()
        .map(|(name, server)| {
            (
                McpServerConfig {
                    name,
                    command: server.command,
                    args: server.args,
                    env_keys: server.env.keys().cloned().collect(),
                    enabled_tools: Vec::new(),
                    auto_tools: Vec::new(),
                },
                server.env.into_iter().collect(),
            )
        })
        .collect();
    McpConfig {
        servers: imported.iter().map(|(server, _)| server.clone()).collect(),
        connectors: Vec::new(),
    }
    .validate()?;
    Ok(imported)
}

/// Which LLM provider is active, plus every provider's own settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ProviderConfig {
    /// The currently active provider.
    pub active: ProviderId,
    /// Starter credits are on: requests go to the Hamnava proxy whatever `active` says.
    pub credits_enabled: bool,
    /// Settings for the local Ollama provider.
    pub ollama: OllamaConfig,
    /// Settings for the Anthropic provider.
    pub anthropic: AnthropicConfig,
    /// Settings for a user-supplied OpenAI-compatible provider.
    pub openai_compat: OpenAiCompatConfig,
    /// Credential-free custom endpoint settings and destination-bound consent.
    pub custom_api: hamnava_llm::CustomApiConfig,
    /// Optional cheaper vision models, scoped to each provider.
    pub find_on_screen_models: FindOnScreenModels,
}

/// Per-provider models for visual location; an empty ID reuses the main model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FindOnScreenModels {
    /// Local Ollama model tag.
    pub ollama: String,
    /// Anthropic model ID.
    pub anthropic: String,
    /// OpenAI-compatible model ID, using the same endpoint and credentials.
    #[serde(rename = "open_ai_compat")]
    pub openai_compat: String,
    /// Custom API model ID, using the same format and destination-bound key.
    pub custom_api: String,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            active: ProviderId::Ollama,
            credits_enabled: false,
            ollama: OllamaConfig::default(),
            anthropic: AnthropicConfig::default(),
            openai_compat: OpenAiCompatConfig::default(),
            custom_api: hamnava_llm::CustomApiConfig::default(),
            find_on_screen_models: FindOnScreenModels::default(),
        }
    }
}

impl ProviderConfig {
    /// The provider requests actually go to.
    ///
    /// # Examples
    /// ```
    /// let mut p = hamnava_core::ProviderConfig::default();
    /// p.credits_enabled = true;
    /// assert_eq!(p.effective_active(), hamnava_core::ProviderId::Credits);
    /// ```
    #[must_use]
    pub const fn effective_active(&self) -> ProviderId {
        if self.credits_enabled {
            ProviderId::Credits
        } else {
            self.active
        }
    }

    /// Validates custom settings when configured or selected.
    ///
    /// # Errors
    /// Rejects unsafe endpoints, headers, templates and response mappings.
    ///
    /// # Examples
    /// ```
    /// assert!(hamnava_core::ProviderConfig::default().validate_custom_api().is_ok());
    /// ```
    pub fn validate_custom_api(&self) -> Result<(), hamnava_llm::ProviderError> {
        if self.active == ProviderId::CustomApi || !self.custom_api.endpoint.is_empty() {
            self.custom_api.validate()?;
        }
        Ok(())
    }
}

/// Settings for the local Ollama provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OllamaConfig {
    /// The Ollama server's HTTP endpoint.
    pub endpoint: String,
    /// The model to request.
    pub model: String,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "llama3.1:8b".to_string(),
        }
    }
}

/// `output_config.effort` per D-07 — Anthropic thinking stays enabled;
/// cost is controlled with this instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    /// Lowest thinking effort.
    Low,
    /// Below-default thinking effort.
    Medium,
    /// Default thinking effort.
    High,
    /// Above-default thinking effort.
    XHigh,
    /// Maximum thinking effort.
    Max,
}

/// How hard a model behind an OpenAI-compatible API thinks before it replies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatEffort {
    /// No thinking, where the model allows that.
    Off,
    /// Lowest thinking effort.
    Low,
    /// Middle thinking effort.
    Medium,
    /// Highest thinking effort.
    High,
}

/// Settings for the Anthropic provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AnthropicConfig {
    /// The model to request.
    pub model: String,
    /// The requested thinking effort.
    pub effort: Effort,
    /// Whether the user has acknowledged that requests to this provider
    /// leave the device (SEC-12's first-use gate). `false` until
    /// `acknowledge_disclosure` sets it.
    pub disclosure_acknowledged: bool,
}

impl Default for AnthropicConfig {
    fn default() -> Self {
        Self {
            model: "claude-opus-5".to_string(),
            effort: Effort::High,
            disclosure_acknowledged: false,
        }
    }
}

/// Settings for a user-supplied OpenAI-compatible provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct OpenAiCompatConfig {
    /// The provider's base URL, validated at load.
    pub base_url: String,
    /// The model to request.
    pub model: String,
    /// See `AnthropicConfig::disclosure_acknowledged`.
    pub disclosure_acknowledged: bool,
    /// Ask `OpenAI` for priority processing: faster replies at a higher price.
    /// Only sent to `api.openai.com`.
    pub fast: bool,
    /// The requested thinking effort. `None` leaves the choice to Hamnava
    /// and the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<CompatEffort>,
}

/// Panel window placement and hotkey.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PanelConfig {
    /// Where the pet anchors on first launch, before it has ever been
    /// dragged (`x`/`y` are `None`).
    pub anchor: String,
    /// Pet window width in logical pixels.
    pub width: u32,
    /// Pet window height in logical pixels.
    pub height: u32,
    /// The global hotkey that shows the pet and toggles its chat bar.
    pub hotkey: String,
    /// The global hotkey that shows the pet and starts a screen snip.
    pub snip_hotkey: String,
    /// Global emergency shortcut that stops the active response or agent run.
    pub abort_hotkey: String,
    /// Whether meetings, recordings and other apps' screenshots show Hamnava's
    /// overlays. Its permission prompts stay hidden either way.
    pub show_in_captures: bool,
    /// The pet's last dragged-to horizontal position, in physical
    /// pixels. `None` until the user drags it for the first time, at
    /// which point the anchor-corner default no longer applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    /// The pet's last dragged-to vertical position, in physical pixels.
    /// See [`PanelConfig::x`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

impl PanelConfig {
    /// Sprite edge length in logical pixels. Saved configs hold whatever
    /// default they were written with, so the older 48/56/64/96 px defaults
    /// read as today's size.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_core::PanelConfig;
    ///
    /// assert_eq!(PanelConfig::default().sprite(), 74);
    /// ```
    #[must_use]
    pub fn sprite(&self) -> u32 {
        match self.width.max(self.height) {
            48 | 56 | 64 | 96 => 74,
            size => size,
        }
    }
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            anchor: "bottom-right".to_string(),
            width: 56,
            height: 56,
            hotkey: default_hotkey().to_string(),
            snip_hotkey: default_snip_hotkey().to_string(),
            abort_hotkey: "Ctrl+Alt+X".to_string(),
            show_in_captures: false,
            x: None,
            y: None,
        }
    }
}

/// Replaces saved Windows hotkeys that collide with OS or snipping apps.
///
/// Older configs used `Super+Space`, `Ctrl+Shift+Space`, or `Alt+Super`
/// for chat, and `Alt+Shift+S` for snip.
/// Returns whether anything changed.
///
/// # Examples
///
/// ```
/// use hamnava_core::{upgrade_reserved_hotkeys, PanelConfig};
///
/// let mut panel = PanelConfig::default();
/// assert!(!upgrade_reserved_hotkeys(&mut panel));
/// ```
pub fn upgrade_reserved_hotkeys(panel: &mut PanelConfig) -> bool {
    if cfg!(windows) {
        return upgrade_windows_hotkeys(panel);
    }
    false
}

fn upgrade_windows_hotkeys(panel: &mut PanelConfig) -> bool {
    let chat_changed = panel.hotkey.eq_ignore_ascii_case("Super+Space")
        || panel.hotkey.eq_ignore_ascii_case("Ctrl+Shift+Space")
        || panel.hotkey.eq_ignore_ascii_case("Alt+Super");
    if chat_changed {
        panel.hotkey = "Alt+A".to_string();
    }
    // Alt+Shift+S can also launch an OS/third-party snipping overlay.
    // RegisterHotKey does not suppress independent keyboard hooks.
    // Earlier defaults, before talking settled on Alt+C.
    let snip_changed = [
        "Alt+Shift+S",
        "Ctrl+Alt+Shift+S",
        "Ctrl+Alt+Space",
        "Ctrl+Super",
    ]
    .iter()
    .any(|old| panel.snip_hotkey.eq_ignore_ascii_case(old));
    if snip_changed {
        panel.snip_hotkey = default_snip_hotkey().to_string();
    }
    chat_changed || snip_changed
}

/// Two-key agent shortcut using a regular trigger key on Windows.
#[cfg(windows)]
const fn default_hotkey() -> &'static str {
    "Alt+A"
}

/// Option+Space: Spotlight owns Command+Space.
#[cfg(target_os = "macos")]
const fn default_hotkey() -> &'static str {
    "Alt+Space"
}

#[cfg(not(any(windows, target_os = "macos")))]
const fn default_hotkey() -> &'static str {
    "Super+Space"
}

/// The one hotkey to talk to Hamnava: hold, speak, optionally circle, let go.
/// Two keys, easy to hold while talking.
#[cfg(any(windows, target_os = "macos"))]
const fn default_snip_hotkey() -> &'static str {
    "Alt+C"
}

#[cfg(not(any(windows, target_os = "macos")))]
const fn default_snip_hotkey() -> &'static str {
    "Super+Shift+S"
}

/// Agent loop limits and availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AgentConfig {
    /// Reserved and no longer consulted: agent mode is chosen per message
    /// from the chat bar. Kept so existing config files still load.
    pub available: bool,
    /// Maximum steps the agent loop may take before stopping.
    pub max_steps: u32,
    /// Maximum wall-clock seconds the agent loop may run.
    pub max_seconds: u32,
    /// Maximum consecutive step failures before the loop pauses.
    pub max_consecutive_failures: u32,
    /// Maximum confirm-class questions the loop may ask in one run.
    pub max_questions: u32,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            available: false,
            max_steps: 30,
            max_seconds: 180,
            max_consecutive_failures: 5,
            max_questions: 3,
        }
    }
}

/// The folders the user granted to file tools.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FilesConfig {
    /// Granted folders. Empty means `Documents/Hamnava`, created on first use.
    pub granted: Vec<PathBuf>,
}

/// The guard file tools run under.
///
/// The roots are the granted folders, or a created `Documents/Hamnava`
/// when none is granted (the config is not written). Hamnava's own config
/// and data folders are denied on top of the
/// credential stores.
///
/// # Errors
/// [`hamnava_tools::ToolsError::Io`] when `Documents/Hamnava` cannot be
/// created, and [`hamnava_tools::ToolsError::GrantUnavailable`] when there
/// is no Documents or home folder to put it in.
///
/// # Examples
/// ```no_run
/// let guard = hamnava_core::effective_guard(&hamnava_core::FilesConfig::default()).unwrap();
/// assert_eq!(guard.roots().len(), 1);
/// ```
pub fn effective_guard(
    cfg: &FilesConfig,
) -> Result<hamnava_tools::PathGuard, hamnava_tools::ToolsError> {
    let documents = dirs::document_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Documents")))
        .ok_or_else(|| hamnava_tools::ToolsError::GrantUnavailable {
            folder: "Documents".to_owned(),
        })?;
    guard_in(cfg, &documents)
}

/// [`effective_guard`] with the Documents folder given.
pub fn guard_in(
    cfg: &FilesConfig,
    documents: &Path,
) -> Result<hamnava_tools::PathGuard, hamnava_tools::ToolsError> {
    let granted = if cfg.granted.is_empty() {
        let folder = documents.join("Hamnava");
        std::fs::create_dir_all(&folder)?;
        vec![folder]
    } else {
        cfg.granted.clone()
    };
    let mut denied = hamnava_tools::default_denied();
    denied.push(crate::paths::config_dir());
    denied.push(crate::paths::data_dir());
    Ok(hamnava_tools::PathGuard::new(granted, denied))
}

/// Web search for the agent and its workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SearchConfig {
    /// Offer `web_search` at all. Through credits when they are on,
    /// otherwise with the user's own Tavily key.
    pub enabled: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Limits for background workers. No token or money cap: a worker's
/// spend is bounded by its steps, its time and the user's credits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AgentsConfig {
    /// Most workers running or waiting for approval at once.
    pub max_workers: u32,
    /// Steps one worker run may take.
    pub worker_max_steps: u32,
    /// Wall-clock seconds one worker run may take, not counting time spent
    /// waiting for the user.
    pub worker_max_seconds: u32,
    /// Consecutive failed steps before a worker stops as blocked.
    pub worker_max_consecutive_failures: u32,
    /// Times one worker may be revived by a message after it ended.
    pub max_revivals: u32,
    /// Spawns or revivals allowed between two user-started turns.
    pub unattended_spawn_budget: u32,
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            max_workers: 4,
            worker_max_steps: 80,
            worker_max_seconds: 900,
            worker_max_consecutive_failures: 5,
            max_revivals: 3,
            unattended_spawn_budget: 4,
        }
    }
}

/// The two parts of the system prompt the user may edit. Everything else
/// in the prompt, including the safety rules, stays product-owned and is
/// placed after these so nothing written here can override it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PromptConfig {
    /// The assistant's personality. Defaults to the persona Hamnava
    /// shipped with, so nothing changes until this is edited.
    pub soul: String,
    /// A second free-form part; its purpose is not decided yet.
    pub part_two: String,
}

impl Default for PromptConfig {
    fn default() -> Self {
        Self {
            soul: "Be a warm, witty friend: use light humor when it fits, be \
                   encouraging and genuinely helpful, and stay kind, not mean."
                .to_string(),
            part_two: String::new(),
        }
    }
}

/// Memory retrieval and write settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MemoryConfig {
    /// Whether memory retrieval and writes are enabled.
    pub enabled: bool,
    /// Number of memory nodes retrieved per prompt.
    pub retrieval_top_k: u32,
    /// Token budget spent on retrieved memory context.
    pub token_budget: u32,
    /// Minimum confidence required before a node is committed (not tentative).
    pub write_confidence_threshold: f32,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            retrieval_top_k: 8,
            token_budget: 1500,
            write_confidence_threshold: 0.75,
        }
    }
}

#[cfg(test)]
mod tests {
    mod files_config;

    #[test]
    fn credits_toggle_overrides_the_selected_provider() {
        let mut provider = ProviderConfig {
            active: ProviderId::Anthropic,
            ..ProviderConfig::default()
        };
        assert_eq!(provider.effective_active(), ProviderId::Anthropic);
        provider.credits_enabled = true;
        assert_eq!(provider.effective_active(), ProviderId::Credits);
    }

    #[test]
    fn old_config_files_load_with_credits_off() {
        let config: Config = toml::from_str("[provider]\nactive = \"ollama\"\n").unwrap();
        assert!(!config.provider.credits_enabled);
    }
    #[test]
    fn find_models_round_trip_per_provider_and_old_configs_default_to_no_override() {
        let old: super::Config = toml::from_str("").unwrap();
        let value = serde_json::to_value(old).unwrap();
        assert_eq!(
            value["provider"]["find_on_screen_models"],
            serde_json::json!({
                "ollama": "", "anthropic": "", "open_ai_compat": "", "custom_api": ""
            })
        );
        let config: super::Config = toml::from_str(
            r#"
[provider.find_on_screen_models]
ollama = "small-local"
anthropic = "claude-haiku"
open_ai_compat = "gpt-4.1-mini"
custom_api = "gemini-flash"
"#,
        )
        .unwrap();
        let saved = toml::to_string(&config).unwrap();
        let restored: super::Config = toml::from_str(&saved).unwrap();
        assert_eq!(restored, config);
    }

    #[test]
    fn approvals_reject_tools_outside_the_preapprovable_set() {
        let mut approvals = super::ApprovalConfig::default();
        approvals.builtin_auto.push("click".into());
        approvals.builtin_auto.push("open_url".into());
        approvals.builtin_never.push("observe".into());
        assert!(approvals.validate().is_ok());
        approvals.builtin_ask.push("done".into());
        assert!(approvals.validate().is_err());
    }

    #[test]
    fn approvals_reject_a_tool_with_two_settings() {
        let mut approvals = super::ApprovalConfig::default();
        approvals.builtin_auto.push("click".into());
        approvals.builtin_never.push("click".into());
        assert!(approvals.validate().is_err());
    }

    #[test]
    fn configs_without_approvals_still_load() {
        let config: super::Config = toml::from_str("").unwrap();
        assert_eq!(config.approvals.builtin_auto.len(), 0);
    }

    #[test]
    fn output_defaults_do_not_mean_cloud_authorization() {
        for source in ["", "[panel]\nhotkey = \"Ctrl+K\"\n"] {
            let cfg: super::Config = toml::from_str(source).unwrap();
            let value = serde_json::to_value(&cfg).unwrap();
            assert_eq!(value["tts"]["enabled"], true);
            assert!(value["tts"]["voice_id"].is_null());
            assert_eq!(value["tts"]["disclosure_acknowledged"], false);
            let encoded = toml::to_string(&cfg).unwrap();
            assert_eq!(toml::from_str::<super::Config>(&encoded).unwrap(), cfg);
        }
    }

    #[test]
    fn output_config_round_trip_preserves_independent_input_and_llm_settings() {
        let cfg: super::Config = toml::from_str(
            "[tts]\nenabled = false\nvoice_id = \"voice_1\"\ndisclosure_acknowledged = true\n",
        )
        .unwrap();
        let encoded = toml::to_string(&cfg).unwrap();
        let restored: super::Config = toml::from_str(&encoded).unwrap();
        assert_eq!(restored, cfg);
        assert_eq!(restored.voice, super::Config::default().voice);
        assert_eq!(restored.provider, super::Config::default().provider);
        let value = serde_json::to_value(restored).unwrap();
        assert_eq!(value["tts"]["voice_id"], "voice_1");
        assert_eq!(value["tts"]["enabled"], false);
        assert_eq!(value["tts"]["disclosure_acknowledged"], true);
        assert!(toml::from_str::<super::Config>("[tts]\ndisclosur_acknowledged = true").is_err());
    }

    #[test]
    fn old_config_gets_voice_defaults() {
        let cfg: super::Config = toml::from_str("[panel]\nhotkey = \"Ctrl+K\"\n").unwrap();
        let value = serde_json::to_value(cfg).unwrap();
        assert_eq!(value["voice"]["hotkey"], "Ctrl+Alt+Space");
        let recommended = if cfg!(windows) {
            "cohere_nano"
        } else {
            "base_en_q5"
        };
        assert_eq!(value["voice"]["model"], recommended);
        assert_eq!(value["voice"]["enabled"], true);
    }

    use super::*;

    #[test]
    fn hamnava_stays_out_of_meetings_unless_asked() {
        let old: PanelConfig = toml::from_str("anchor = \"top-left\"").unwrap();
        assert!(!old.show_in_captures);
        let on: PanelConfig = toml::from_str("show_in_captures = true").unwrap();
        assert!(on.show_in_captures);
    }

    #[test]
    fn a_setting_saved_for_a_retired_tool_is_dropped_not_rejected() {
        let approvals: ApprovalConfig = toml::from_str(
            "builtin_auto = [\"find_on_screen\", \"click\"]\nbuiltin_never = [\"find_on_screen\"]",
        )
        .unwrap();
        assert_eq!(approvals.builtin_auto, ["click"]);
        assert_eq!(approvals.builtin_never.len(), 0);
        assert!(approvals.validate().is_ok());
    }
    use std::io::Write;

    fn unique_temp_path(name: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!(
            "hamnava-core-config-test-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        path
    }

    #[test]
    fn missing_file_loads_full_defaults() {
        let path = unique_temp_path("missing");
        let config = load_config(&path).expect("missing file loads defaults");
        assert_eq!(config.provider.active, ProviderId::Ollama);
        assert_eq!(config.provider.ollama.endpoint, "http://127.0.0.1:11434");
        assert_eq!(config.panel.width, 56);
        assert_eq!(config.panel.height, 56);
        assert!(!config.agent.available);
        assert_eq!(config.agent.max_steps, 30);
        assert!(config.memory.enabled);
        assert!((config.memory.write_confidence_threshold - 0.75).abs() < f32::EPSILON);
    }

    #[test]
    fn partial_file_fills_in_missing_fields_with_defaults() {
        let path = unique_temp_path("partial");
        let mut file = std::fs::File::create(&path).expect("create temp config file");
        writeln!(file, "[panel]\nwidth = 600\n").expect("write temp config file");

        let config = load_config(&path).expect("partial file loads with defaults");
        assert_eq!(config.panel.width, 600);
        assert_eq!(config.panel.height, 56); // untouched, still default
        assert_eq!(config.provider.active, ProviderId::Ollama); // untouched section

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn reserved_super_space_is_upgraded_only_on_windows() {
        let mut panel = PanelConfig {
            hotkey: "Super+Space".to_string(),
            ..PanelConfig::default()
        };
        assert_eq!(upgrade_reserved_hotkeys(&mut panel), cfg!(windows));
        let expected = if cfg!(windows) {
            "Alt+A"
        } else {
            "Super+Space"
        };
        assert_eq!(panel.hotkey, expected);
    }

    #[test]
    fn old_windows_chat_defaults_are_migrated_without_changing_custom_hotkeys() {
        for old in ["Super+Space", "Ctrl+Shift+Space", "Alt+Super", "alt+super"] {
            let mut panel = PanelConfig {
                hotkey: old.into(),
                snip_hotkey: "Ctrl+K".into(),
                ..PanelConfig::default()
            };
            assert!(upgrade_windows_hotkeys(&mut panel));
            assert_eq!(panel.hotkey, "Alt+A");
            assert!(!upgrade_windows_hotkeys(&mut panel));
        }
        let mut panel = PanelConfig {
            hotkey: "Ctrl+K".into(),
            snip_hotkey: "Ctrl+S".into(),
            ..PanelConfig::default()
        };
        assert!(!upgrade_windows_hotkeys(&mut panel));
        assert_eq!(panel.hotkey, "Ctrl+K");
    }

    #[cfg(windows)]
    #[test]
    fn windows_defaults_use_alt_a_for_chat_and_avoid_snip_conflicts() {
        assert_eq!(PanelConfig::default().hotkey, "Alt+A");
        assert_eq!(PanelConfig::default().snip_hotkey, "Alt+C");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_defaults_use_option() {
        assert_eq!(Config::default().panel.hotkey, "Alt+Space");
        assert_eq!(Config::default().panel.snip_hotkey, "Alt+C");
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn linux_defaults_use_super() {
        assert_eq!(PanelConfig::default().hotkey, "Super+Space");
        assert_eq!(PanelConfig::default().snip_hotkey, "Super+Shift+S");
    }

    #[test]
    fn old_windows_snip_default_is_migrated_without_changing_custom_hotkeys() {
        let mut panel = PanelConfig {
            snip_hotkey: "Alt+Shift+S".to_string(),
            ..PanelConfig::default()
        };
        assert!(upgrade_windows_hotkeys(&mut panel));
        assert_eq!(panel.snip_hotkey, default_snip_hotkey());
        panel.snip_hotkey = "Ctrl+Alt+Shift+S".to_string();
        assert!(upgrade_windows_hotkeys(&mut panel));
        assert_eq!(panel.snip_hotkey, default_snip_hotkey());

        panel.snip_hotkey = "Ctrl+K".to_string();
        assert!(!upgrade_windows_hotkeys(&mut panel));
        assert_eq!(panel.snip_hotkey, "Ctrl+K");
    }

    #[test]
    fn legacy_panel_gets_a_persisted_stop_shortcut() {
        let cfg: Config = toml::from_str("[panel]\nhotkey = \"Ctrl+K\"\n").unwrap();
        let value = serde_json::to_value(&cfg).unwrap();
        assert_eq!(value["panel"]["abort_hotkey"], "Ctrl+Alt+X");
        let restored: Config = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(restored).unwrap()["panel"]["abort_hotkey"],
            "Ctrl+Alt+X"
        );
    }

    #[test]
    fn panel_without_snip_hotkey_gets_the_default() {
        let cfg: Config = toml::from_str("[panel]\nhotkey = \"Ctrl+K\"\n").unwrap();
        assert_eq!(cfg.panel.hotkey, "Ctrl+K");
        assert_eq!(cfg.panel.snip_hotkey, default_snip_hotkey());
    }

    #[test]
    fn default_panel_has_no_saved_position() {
        let config = Config::default();
        assert_eq!(config.panel.x, None);
        assert_eq!(config.panel.y, None);
        assert_eq!(config.panel.width, 56);
        assert_eq!(config.panel.height, 56);
    }

    #[test]
    fn saved_position_round_trips_and_old_configs_without_it_still_load() {
        let path = unique_temp_path("pet-position");

        // A pre-existing config.toml written before x/y existed must still
        // load with x/y defaulting to None (not error on missing keys).
        let mut file = std::fs::File::create(&path).expect("create temp config file");
        writeln!(file, "[panel]\nanchor = \"bottom-right\"\n").expect("write temp config file");
        let loaded = load_config(&path).expect("config without x/y still loads");
        assert_eq!(loaded.panel.x, None);
        assert_eq!(loaded.panel.y, None);

        // Once set, x/y round-trip through save_config/load_config.
        let mut config = Config::default();
        config.panel.x = Some(120);
        config.panel.y = Some(340);
        save_config(&path, &config).expect("save succeeds");
        let reloaded = load_config(&path).expect("load succeeds");
        assert_eq!(reloaded.panel.x, Some(120));
        assert_eq!(reloaded.panel.y, Some(340));

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn unknown_top_level_key_is_rejected() {
        let path = unique_temp_path("typo");
        let mut file = std::fs::File::create(&path).expect("create temp config file");
        writeln!(file, "[provider]\nactivee = \"ollama\"\n").expect("write temp config file");

        let result = load_config(&path);
        assert!(
            matches!(result, Err(ConfigError::Parse(_))),
            "a typo'd key must fail loudly, not silently take the default: {result:?}"
        );

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn round_trips_the_documented_full_example() {
        let path = unique_temp_path("full");
        let toml = r#"
[provider]
active = "anthropic"

[provider.ollama]
endpoint = "http://127.0.0.1:11434"
model = "llama3.1:8b"

[provider.anthropic]
model = "claude-opus-5"
effort = "high"

[provider.openai_compat]
base_url = ""
model = ""

[panel]
anchor = "bottom-right"
width = 420
height = 520
hotkey = "Super+Space"

[agent]
available = false
max_steps = 30
max_seconds = 180
max_consecutive_failures = 5
max_questions = 3

[memory]
enabled = true
retrieval_top_k = 8
token_budget = 1500
write_confidence_threshold = 0.75
"#;
        std::fs::write(&path, toml).expect("write temp config file");

        let config = load_config(&path).expect("documented example must load");
        assert_eq!(config.provider.active, ProviderId::Anthropic);
        assert_eq!(config.provider.anthropic.effort, Effort::High);

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn a_config_file_without_a_prompt_section_gets_the_default_prompt_parts() {
        let path = unique_temp_path("no-prompt-section");
        std::fs::write(&path, "[panel]\nwidth = 400\n").expect("write");
        let config = load_config(&path).expect("loads");
        assert!(
            config.prompt.soul.contains("warm, witty friend"),
            "the default soul is today's persona, so nothing changes until edited"
        );
        assert_eq!(config.prompt.part_two, "");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn mcp_import_separates_secrets_and_validates_permissions() {
        let parsed = parse_claude_desktop_json(r#"{"mcpServers":{"everything":{"command":"npx","args":["-y","@modelcontextprotocol/server-everything"],"env":{"TOKEN":"s3cret"}}}}"#).unwrap();
        assert_eq!(parsed[0].0.env_keys, ["TOKEN"]);
        assert_eq!(parsed[0].1, [("TOKEN".into(), "s3cret".into())]);
        let mut mcp = McpConfig {
            servers: vec![parsed[0].0.clone()],
            connectors: vec![],
        };
        assert!(mcp.validate().is_ok());
        mcp.servers[0].auto_tools.push("echo".into());
        assert!(mcp.validate().is_err());
        mcp.servers[0].enabled_tools.push("echo".into());
        assert!(mcp.validate().is_ok());
        for bad in ["Fs", "a b"] {
            mcp.servers[0].name = bad.into();
            assert!(mcp.validate().is_err());
        }
        mcp.servers[0].name = "everything".into();
        mcp.servers.push(mcp.servers[0].clone());
        assert!(mcp.validate().is_err());
        assert!(!toml::to_string(&parsed[0].0).unwrap().contains("s3cret"));
    }

    #[test]
    fn prompt_parts_round_trip_including_multiline_text() {
        let path = unique_temp_path("prompt-round-trip");
        let mut config = Config::default();
        config.prompt.soul = "Dry and brief.\nNever use emoji.".into();
        config.prompt.part_two = "I am a student; explain simply.".into();
        save_config(&path, &config).expect("save");
        assert_eq!(load_config(&path).expect("load"), config);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn save_config_round_trips_through_load_config() {
        let path = unique_temp_path("save-round-trip");
        let mut config = Config::default();
        config.panel.width = 777;
        config.provider.active = ProviderId::Anthropic;

        save_config(&path, &config).expect("save succeeds");
        let loaded = load_config(&path).expect("load succeeds");

        assert_eq!(loaded, config);
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn agents_defaults_are_four_workers_eighty_steps_nine_hundred_seconds() {
        let config: super::Config = toml::from_str("").unwrap();
        let expected = super::AgentsConfig {
            max_workers: 4,
            worker_max_steps: 80,
            worker_max_seconds: 900,
            worker_max_consecutive_failures: 5,
            max_revivals: 3,
            unattended_spawn_budget: 4,
        };
        assert_eq!(config.agents, expected);
        assert_eq!(super::Config::default().agents, expected);
    }

    #[test]
    fn search_is_on_by_default_and_can_be_turned_off_without_a_key_field() {
        let config: super::Config = toml::from_str("").unwrap();
        assert!(config.search.enabled);
        let off: super::Config = toml::from_str("[search]\nenabled = false\n").unwrap();
        assert!(!off.search.enabled);
        // The key lives in the secret store, never in the file.
        assert!(toml::from_str::<super::Config>("[search]\napi_key = \"tvly-x\"\n").is_err());
    }

    #[test]
    fn an_agents_section_round_trips_and_rejects_unknown_keys() {
        let config: super::Config = toml::from_str("[agents]\nmax_workers = 2\n").unwrap();
        assert_eq!(config.agents.max_workers, 2);
        assert_eq!(config.agents.worker_max_steps, 80);
        assert_eq!(config.agents.unattended_spawn_budget, 4);
        let text = toml::to_string(&config).unwrap();
        let again: super::Config = toml::from_str(&text).unwrap();
        assert_eq!(again.agents, config.agents);
        assert!(toml::from_str::<super::Config>("[agents]\nbogus = 1\n").is_err());
    }

    #[test]
    fn save_config_creates_missing_parent_directories() {
        let mut path = unique_temp_path("save-nested");
        path.push("nested");
        path.push("config.toml");

        save_config(&path, &Config::default()).expect("save creates parent dirs");
        assert!(path.exists());

        std::fs::remove_file(&path).ok();
    }
}
