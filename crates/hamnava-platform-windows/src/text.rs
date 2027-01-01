//! Text recognition on this device.
use hamnava_platform::{ControlNode, PlatformError};

/// Lines of text in the window's picture.
#[allow(clippy::unused_async)] // The real reader waits for a blocking capture.
pub async fn recognise(_window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
    Ok(Vec::new())
}
