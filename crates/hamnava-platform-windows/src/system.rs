//! The fixed system commands on Windows.
use async_trait::async_trait;
use hamnava_platform::{ActOutcome, PlatformError, SystemCommand, SystemControl};

/// Runs system commands on Windows.
pub struct WindowsSystem;

#[async_trait]
impl SystemControl for WindowsSystem {
    async fn run(
        &self,
        _command: SystemCommand,
        _window_id: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        Err(PlatformError::Unavailable(
            "system commands are not available yet".into(),
        ))
    }
}
