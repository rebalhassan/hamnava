//! Frontend<->core bridge: Tauri commands in, `CoreEvent`s out, both
//! gated by the per-window label guard (SEC-24).
pub mod account_commands;
pub mod commands;
pub mod connector_commands;
mod custom_api;
pub mod draw_commands;
pub mod events;
pub mod files_commands;
mod mcp_runtime;
pub mod model_setup;
pub mod permission_commands;
pub mod stage_commands;
pub mod threads;
pub mod tts_commands;
pub mod voice_commands;
pub mod window_guard;
