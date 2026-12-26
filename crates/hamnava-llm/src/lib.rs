//! LLM provider abstraction: the `Provider` trait plus three real
//! backends (Ollama, Anthropic, OpenAI-compatible). See
//! `DESIGN_Core.md` §8.3/§8.4.
#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod anthropic;
mod custom_api;
mod error;
mod model_catalog;
mod ollama;
mod openai_compat;
mod openai_responses;
mod provider;
mod registry;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod types;
mod vision_probe;

/// Test-only re-exports of each backend's fixture-driven parser entry
/// point, under distinct names since all three modules independently
/// name theirs `parse_fixture_for_testing`. Test scaffolding, not part
/// of the crate's real API surface — hidden from generated docs.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub mod testing_internal {
    pub use crate::anthropic::parse_fixture_for_testing as anthropic_parse_fixture;
    pub use crate::ollama::parse_fixture_for_testing as ollama_parse_fixture;
    pub use crate::openai_compat::parse_fixture_for_testing as openai_compat_parse_fixture;
}

pub use anthropic::AnthropicProvider;
pub use custom_api::{
    custom_api_credential, custom_api_key_for_endpoint, CustomApiConfig, CustomApiFormat,
    CustomApiProvider,
};
pub use error::ProviderError;
pub use model_catalog::{list_models, ModelCatalogSource};
pub use ollama::OllamaProvider;
pub use openai_compat::OpenAiCompatProvider;
pub use provider::{finish_or_complete, PreparedChat, Provider};
pub use registry::{ProviderRegistry, ProviderSettings};
pub use types::{
    Capabilities, ChatEvent, ChatPrefix, ChatRequest, ImagePayload, ProviderId, StopReason,
    ToolDef, Usage,
};
pub use vision_probe::{probe_image_support, VisionProbeError};
