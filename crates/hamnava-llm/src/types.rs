//! Provider-agnostic request/response shapes.

use serde::{Deserialize, Serialize};

/// Identifies which backend a [`crate::Provider`] implementation is.
/// Distinct from `hamnava_core::ProviderId` — see Global Constraints on
/// why `hamnava-llm` cannot reuse that type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderId {
    /// A locally running Ollama server.
    Ollama,
    /// The Anthropic API.
    Anthropic,
    /// Any OpenAI-compatible HTTP API.
    OpenAiCompat,
    /// A user-configured HTTP/JSON API endpoint.
    CustomApi,
    /// Hamnava's starter-credits proxy (Anthropic wire format).
    Credits,
}

/// What a provider supports, reported once and never changing for the
/// lifetime of a `Provider` instance.
#[derive(Debug, Clone, Copy)]
pub struct Capabilities {
    /// Whether `ChatRequest::image` is honored.
    pub vision: bool,
    /// Whether `ChatRequest::tool_schema` is honored.
    pub tools: bool,
    /// Always `true` for the three backends this crate ships — kept as a
    /// field rather than dropped because a future non-streaming backend
    /// (e.g. a batch API) would need to report `false` here.
    pub streaming: bool,
    /// The model's context window, in tokens.
    pub max_context: u32,
}

/// One request to a provider.
///
/// `system_prompt` is product-owned and never user-editable (SEC-40);
/// `memory_context` is `None` until `hamnava-memory` (M5) exists;
/// `image` is `None` until `hamnava-vision` (M4) exists; `tool_schema`
/// is `None` outside agent mode (M6).
#[derive(Debug, Clone, Serialize)]
pub struct ChatRequest {
    /// The system prompt.
    pub system_prompt: String,
    /// A pre-rendered `<memory_context trust="data">` block, if memory
    /// retrieval ran for this turn.
    pub memory_context: Option<String>,
    /// The user's message text for this turn.
    pub user_turn: String,
    /// An attached screen capture, if `attach_screen` was set.
    pub image: Option<ImagePayload>,
    /// Tool definitions, present only in agent mode.
    pub tool_schema: Option<Vec<ToolDef>>,
    /// The maximum tokens the response may use.
    pub max_tokens: u32,
}

/// The part of a [`ChatRequest`] that is known before the user's words:
/// everything except `memory_context` and `user_turn`.
///
/// `image` is `None` both when the turn has no image and when the image is
/// not known yet (it can follow through `PreparedChat::send_image`).
#[derive(Debug, Clone)]
pub struct ChatPrefix {
    /// The system prompt.
    pub system_prompt: String,
    /// The attached image, when already known.
    pub image: Option<ImagePayload>,
    /// Tool definitions, present only in agent mode.
    pub tool_schema: Option<Vec<ToolDef>>,
    /// The maximum tokens the response may use.
    pub max_tokens: u32,
}

impl ChatPrefix {
    /// The prefix of `req`.
    ///
    /// # Examples
    /// ```
    /// let req = hamnava_llm::ChatRequest {
    ///     system_prompt: "s".into(),
    ///     memory_context: None,
    ///     user_turn: "hello".into(),
    ///     image: None,
    ///     tool_schema: None,
    ///     max_tokens: 64,
    /// };
    /// assert_eq!(hamnava_llm::ChatPrefix::of(&req).max_tokens, 64);
    /// ```
    #[must_use]
    pub fn of(req: &ChatRequest) -> Self {
        Self {
            system_prompt: req.system_prompt.clone(),
            image: req.image.clone(),
            tool_schema: req.tool_schema.clone(),
            max_tokens: req.max_tokens,
        }
    }
}

/// An already-downscaled, already-encoded screen capture, ready to attach
/// to a [`ChatRequest`]. Built by `hamnava-vision` (M4) — this crate
/// only carries it.
#[derive(Debug, Clone, Serialize)]
pub struct ImagePayload {
    /// JPEG-encoded bytes.
    pub jpeg_bytes: Vec<u8>,
    /// Width in pixels, post-downscale.
    pub width: u32,
    /// Height in pixels, post-downscale.
    pub height: u32,
}

/// One tool definition offered to the model in agent mode.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ToolDef {
    /// The tool's name, matched against `ChatEvent::ToolCall::name`.
    pub name: String,
    /// Human-readable purpose of the tool.
    pub description: String,
    /// A JSON Schema describing the tool's arguments.
    pub input_schema: serde_json::Value,
}

/// Token accounting for one completed response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// Tokens consumed by the prompt.
    pub input_tokens: u32,
    /// Tokens consumed by the response.
    pub output_tokens: u32,
}

/// Why a response stream ended.
///
/// `Other` is a deliberate catch-all: three backends have three
/// different reason vocabularies (Anthropic's `stop_reason`, `OpenAI`'s
/// `finish_reason`, Ollama's `done_reason`), and a provider reporting a
/// value this crate hasn't enumerated should degrade to *some* answer
/// rather than fail the whole response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// The model finished its turn normally.
    EndTurn,
    /// The response hit `max_tokens`.
    MaxTokens,
    /// The model is calling a tool and expects a result back.
    ToolUse,
    /// The provider's content filter stopped generation.
    ContentFiltered,
    /// A reason this crate doesn't have a named variant for, preserved
    /// verbatim from the provider's own field.
    Other(String),
}

/// One event in a streaming completion. See `DESIGN_Core.md` §8.3 for
/// what this deliberately does *not* contain (partial tool-call JSON —
/// each backend accumulates that internally).
#[derive(Debug, Clone)]
pub enum ChatEvent {
    /// The stream opened; carries the provider's own message id.
    Started {
        /// The provider-assigned message id.
        message_id: String,
    },
    /// A chunk of streamed response text.
    TextDelta {
        /// The text chunk.
        text: String,
    },
    /// A complete, parsed tool call.
    ToolCall {
        /// The tool call's id (used to correlate a later tool result).
        id: String,
        /// The tool's name.
        name: String,
        /// The tool's arguments, already parsed from accumulated JSON.
        input: serde_json::Value,
    },
    /// Token usage for the response so far or in total, depending on
    /// when the backend reports it.
    Usage(Usage),
    /// The stream finished.
    Done {
        /// Why the stream ended.
        stop_reason: StopReason,
    },
}
