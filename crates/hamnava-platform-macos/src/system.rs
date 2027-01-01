//! Runs the fixed system commands.
use async_trait::async_trait;
use hamnava_platform::{ActOutcome, PlatformError, SystemCommand, SystemControl};

/// Window commands, settings pages, sound and media keys.
#[derive(Debug, Default)]
pub struct MacSystem;

#[async_trait]
impl SystemControl for MacSystem {
    async fn run(
        &self,
        _command: SystemCommand,
        _window_id: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        Err(PlatformError::Unavailable(
            "system commands are not available on macOS yet".into(),
        ))
    }
}
