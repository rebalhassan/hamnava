//! Built-in desktop tool implementations.
// Tool adapters are intentionally crate-private; they are not a public API.
#![allow(clippy::redundant_pub_crate)]
pub(crate) mod clipboard;
pub(crate) mod files;
pub(crate) mod find;
pub(crate) mod mcp;
pub(crate) mod memory_tools;
pub(crate) mod toolbox;
pub(crate) mod url;
pub(crate) mod web;

pub(crate) use toolbox::{perform_tool, ToolBox, ToolOutcome};
#[cfg(test)]
pub(crate) mod test_server;
