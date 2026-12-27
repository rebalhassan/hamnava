//! Screen capture through `xcap`. Frames stay in memory: never logged, never
//! written to disk (SEC-14).
use crate::geometry::{cursor_points, display_at, displays};
use crate::permissions::{denied, granted, Permission};
use async_trait::async_trait;
use hamnava_platform::{
    CaptureFrame, CaptureRequest, CaptureSession, MonitorIdRef, PlatformError, ScreenCapturer,
};

/// Captures one display at a time.
#[derive(Debug, Default)]
pub struct MacScreenCapturer;

impl MacScreenCapturer {
    /// Creates a capturer.
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl ScreenCapturer for MacScreenCapturer {
    async fn capture_once(
        &self,
        req: CaptureRequest,
        _session: &mut CaptureSession,
    ) -> Result<CaptureFrame, PlatformError> {
        if !granted(Permission::ScreenRecording) {
            return Err(denied(Permission::ScreenRecording));
        }
        if !req.exclude_titles.is_empty() {
            return Err(PlatformError::Unavailable(
                "per-window exclusion is not supported on macOS".into(),
            ));
        }
        tokio::task::spawn_blocking(move || capture_blocking(req.monitor))
            .await
            .map_err(|err| PlatformError::Unavailable(format!("capture task failed: {err}")))?
    }
}

fn capture_blocking(wanted: Option<MonitorIdRef>) -> Result<CaptureFrame, PlatformError> {
    let id = if let Some(id) = wanted {
        id
    } else {
        let (x, y) = cursor_points()?;
        display_at(&displays()?, x, y)
            .ok_or_else(|| PlatformError::Unavailable("the pointer is on no display".into()))?
            .id
    };
    let monitor = xcap::Monitor::all()
        .map_err(xcap_error)?
        .into_iter()
        .find(|monitor| monitor.id().ok() == Some(id))
        .ok_or_else(|| PlatformError::Unavailable(format!("monitor {id} not found")))?;
    let turn = hamnava_platform::capture_turn();
    let image = monitor.capture_image();
    drop(turn);
    let image = image.map_err(xcap_error)?;
    let (width, height) = image.dimensions();
    Ok(CaptureFrame {
        rgba: image.into_raw(),
        width,
        height,
        monitor: id,
    })
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` fn pointer
fn xcap_error(err: xcap::XCapError) -> PlatformError {
    PlatformError::Unavailable(format!("screen capture failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unknown_monitor_is_an_error_value() {
        let req = CaptureRequest {
            monitor: Some(u32::MAX),
            exclude_titles: Vec::new(),
        };
        let err = MacScreenCapturer::new()
            .capture_once(req, &mut CaptureSession::default())
            .await
            .unwrap_err();
        // Without Screen Recording the permission error comes first.
        match err {
            PlatformError::Unavailable(reason) => {
                assert_eq!(reason, "monitor 4294967295 not found");
            }
            PlatformError::PermissionDenied(what) => assert_eq!(what, "Screen Recording"),
            other => panic!("unexpected error: {other}"),
        }
    }

    #[tokio::test]
    async fn excluding_windows_is_refused() {
        let req = CaptureRequest {
            monitor: Some(u32::MAX),
            exclude_titles: vec!["Secret".into()],
        };
        let err = MacScreenCapturer::new()
            .capture_once(req, &mut CaptureSession::default())
            .await
            .unwrap_err();
        match err {
            PlatformError::Unavailable(reason) => {
                assert_eq!(reason, "per-window exclusion is not supported on macOS");
            }
            PlatformError::PermissionDenied(what) => assert_eq!(what, "Screen Recording"),
            other => panic!("unexpected error: {other}"),
        }
    }

    #[tokio::test]
    #[ignore = "live: needs Screen Recording"]
    async fn live_captures_the_display_under_the_cursor() {
        let mut session = CaptureSession::default();
        let req = CaptureRequest {
            monitor: None,
            exclude_titles: Vec::new(),
        };
        let frame = MacScreenCapturer::new()
            .capture_once(req, &mut session)
            .await
            .unwrap();
        assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
        let bounds = hamnava_platform::PlatformBackend::monitor_bounds(
            &crate::MacosBackend::new(),
            frame.monitor,
        )
        .unwrap();
        assert_eq!((frame.width, frame.height), (bounds.width, bounds.height));
        assert!(session.restore_token.is_none());
    }
}
