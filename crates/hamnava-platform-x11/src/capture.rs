//! C4 screen capture via `XShm` (no portal on X11 -- `CaptureSession`'s
//! `restore_token` is never set or read here).

use async_trait::async_trait;
use hamnava_platform::{
    CaptureFrame, CaptureRequest, CaptureSession, PlatformError, ScreenCapturer,
};

/// Screen capturer backed by `XShm`.
pub struct X11ScreenCapturer;

impl X11ScreenCapturer {
    /// Constructs a new capturer.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for X11ScreenCapturer {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ScreenCapturer for X11ScreenCapturer {
    async fn capture_once(
        &self,
        _req: CaptureRequest,
        _session: &mut CaptureSession,
    ) -> Result<CaptureFrame, PlatformError> {
        // XGetImage/XShmGetImage against the root window into a shared
        // memory segment, copied into an owned Vec<u8>, segment detached
        // immediately after. No portal, no restore_token.
        Err(PlatformError::Unavailable(
            "x11 XShm capture not yet implemented on this branch".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capture_probe_skips_without_a_display_server() {
        if std::env::var("DISPLAY").is_err() {
            eprintln!("skipping: no X11 DISPLAY in this environment");
            return;
        }
        let capturer = X11ScreenCapturer::new();
        let mut session = CaptureSession::default();
        let req = CaptureRequest {
            monitor: None,
            exclude_titles: Vec::new(),
        };
        // Only asserts the call completes without panicking; a live
        // display server may or may not grant capture permission in CI.
        let _ = capturer.capture_once(req, &mut session).await;
    }
}
