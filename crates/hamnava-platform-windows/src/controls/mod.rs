//! Reads and uses app controls through UI Automation.
use async_trait::async_trait;
use hamnava_platform::{
    ActOutcome, ControlKey, ControlNode, ControlSource, ControlTarget, ControlVerb, PlatformError,
    WindowControls,
};

/// The controls of other apps' windows.
pub struct WindowsControls;

impl WindowsControls {
    pub const fn new() -> Self {
        Self
    }
}

fn pending() -> PlatformError {
    PlatformError::Unavailable("reading controls is not available yet".into())
}

#[async_trait]
impl ControlSource for WindowsControls {
    async fn read(&self, _window_id: &str) -> Result<WindowControls, PlatformError> {
        Err(pending())
    }
    async fn read_part(
        &self,
        _window_id: &str,
        _key: &ControlKey,
    ) -> Result<WindowControls, PlatformError> {
        Err(pending())
    }
    async fn act(
        &self,
        _target: &ControlTarget,
        _verb: ControlVerb,
        _text: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        Err(pending())
    }
    async fn recognise_text(&self, window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
        crate::text::recognise(window_id).await
    }
}
