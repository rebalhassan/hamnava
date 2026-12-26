//! Declarative custom HTTP/JSON provider and verified wire-format adapters.

mod config;
mod provider;
mod response;
mod stream;
mod template;

pub use config::{CustomApiConfig, CustomApiFormat};
pub use provider::{custom_api_credential, custom_api_key_for_endpoint, CustomApiProvider};

const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOOL_BYTES: usize = 256 * 1024;

#[cfg(test)]
use crate::{ChatEvent, ChatRequest, ImagePayload, StopReason, ToolDef};
#[cfg(test)]
use response::decode_json;
#[cfg(test)]
use stream::StreamDecoder;
#[cfg(test)]
use template::build_request;
#[cfg(test)]
mod edge_tests;
#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;
