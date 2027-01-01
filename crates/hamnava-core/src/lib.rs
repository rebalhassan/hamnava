//! `hamnava-core` — the spine. Owns the single `SessionActor`, the
//! `CoreCommand`/`CoreEvent` protocol, the session finite-state machine,
//! and TOML configuration loading.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod actor;
mod agent_run;
mod agent_safety;
mod agent_tools;
pub mod agent_wiring;
pub mod agents;
pub mod canvas_assets;
mod command;
mod config;
pub mod connectors;
// Removed when the agent run starts using it.
#[allow(dead_code)]
mod control_map;
mod conversation;
pub mod dictation_polish;
mod error;
mod event;
mod fsm;
mod head_start;
pub mod mcp_settings;
pub mod memory_extraction;
pub mod paths;
mod prompt;
mod provider_map;
mod reply;
mod reply_marks;
mod reply_segments;
mod snip;
mod types;
mod vision;

pub use actor::{SessionActor, SessionHandle};
pub use agent_tools::toolbox::SearchProxy;
pub use command::{CoreCommand, PromptReceipt, PromptSubmissionError};
pub use config::{
    builtin_tools, config_path, load_config, parse_claude_desktop_json, save_config,
    upgrade_reserved_hotkeys, AgentConfig, AnthropicConfig, ApprovalConfig, BuiltinTool,
    CompatEffort, Config, ConfigError, Effort, FindOnScreenModels, McpConfig, McpImport,
    McpServerConfig, MemoryConfig, OllamaConfig, OpenAiCompatConfig, PanelConfig, PromptConfig,
    ProviderConfig,
};
pub use config::{effective_guard, FilesConfig, SearchConfig};
pub use event::{
    CanvasLookReply, CanvasReply, CanvasResult, CanvasView, ConfirmDetails, CoreEvent, DrawShape,
    Reply, WorkerLabel,
};
pub use fsm::{transition, AgentState, InvalidTransition, SessionState, TransitionEvent};
pub use hamnava_agent::teamwork::WorkerId;
pub use hamnava_agent::{CanvasMode, CanvasSize};
pub use hamnava_audio::{ModelId, VoiceConfig, VoiceMode};
pub use prompt::with_conversation;
pub use reply::{CompletedReply, PointCue, ReplyLifecycle, ReplySegment};
pub use reply_marks::{Mark, MarkFilter, Piece};
pub use reply_segments::ReplySegmenter;
pub use snip::{ImagePlacement, SnipSlot};
pub use types::{
    ActionId, ConfirmDecision, CorrelationId, ErrorKind, MessageId, ProviderId, RiskLevel,
    StepOutcome, TriggerSource, Usage,
};
pub use vision::{capture_frame, request_screen_consent};
