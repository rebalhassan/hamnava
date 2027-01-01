//! Reads text in a window's picture, on this device.
use hamnava_platform::{ControlNode, PlatformError};

/// The lines of text in the window's picture.
#[allow(clippy::unused_async)] // the recognition that replaces this waits
pub async fn recognise(_window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
    Err(PlatformError::Unavailable(
        "text recognition is not available on macOS yet".into(),
    ))
}
