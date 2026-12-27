//! C4 on Windows: one-shot capture of a monitor through `xcap`
//! (DXGI/GDI). No portal and no consent dialog, so `CaptureSession` is
//! left untouched.

use async_trait::async_trait;
use hamnava_platform::{
    CaptureFrame, CaptureRequest, CaptureSession, MonitorIdRef, PlatformError, ScreenCapturer,
};
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
};

/// Captures whole monitors on Windows.
#[derive(Debug, Default)]
pub struct WindowsScreenCapturer;

impl WindowsScreenCapturer {
    /// Creates a capturer.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform_windows::WindowsScreenCapturer;
    ///
    /// let capturer = WindowsScreenCapturer::new();
    /// drop(capturer);
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[async_trait]
impl ScreenCapturer for WindowsScreenCapturer {
    async fn capture_once(
        &self,
        req: CaptureRequest,
        _session: &mut CaptureSession,
    ) -> Result<CaptureFrame, PlatformError> {
        tokio::task::spawn_blocking(move || capture_blocking(req.monitor))
            .await
            .map_err(|err| PlatformError::Unavailable(format!("capture task failed: {err}")))?
    }
}

fn capture_blocking(wanted: Option<MonitorIdRef>) -> Result<CaptureFrame, PlatformError> {
    let monitor = if let Some(id) = wanted {
        xcap::Monitor::all()
            .map_err(xcap_error)?
            .into_iter()
            .find(|m| m.id().ok() == Some(id))
            .ok_or_else(|| PlatformError::Unavailable(format!("monitor {id} not found")))?
    } else {
        let (x, y) = cursor_position()?;
        xcap::Monitor::from_point(x, y).map_err(xcap_error)?
    };
    let id = monitor.id().map_err(xcap_error)?;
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

pub fn cursor_position() -> Result<(i32, i32), PlatformError> {
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is a valid, writable POINT for the duration of the call.
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return Err(PlatformError::Io(std::io::Error::last_os_error()));
    }
    Ok((point.x, point.y))
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` fn pointer
fn xcap_error(err: xcap::XCapError) -> PlatformError {
    PlatformError::Unavailable(format!("screen capture failed: {err}"))
}

/// Hides the window `hwnd` from every screen capture, including ours.
///
/// Keeps the pet out of its own screenshots. Needs Windows 10 2004+; on
/// older builds this returns an error callers should log and ignore.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] if `SetWindowDisplayAffinity` fails
/// (invalid handle or unsupported Windows build).
///
/// # Examples
///
/// ```no_run
/// let _ = hamnava_platform_windows::exclude_from_capture(0);
/// ```
pub fn exclude_from_capture(hwnd: isize) -> Result<(), PlatformError> {
    // SAFETY: SetWindowDisplayAffinity validates the handle itself and
    // fails (returns 0) on an invalid one; nothing is read through it.
    if unsafe { SetWindowDisplayAffinity(hwnd as _, WDA_EXCLUDEFROMCAPTURE) } == 0 {
        return Err(PlatformError::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capture_errors_are_values() {
        let capturer = WindowsScreenCapturer::new();
        let mut session = CaptureSession::default();
        let req = CaptureRequest {
            monitor: Some(u32::MAX),
            exclude_titles: Vec::new(),
        };
        let err = capturer.capture_once(req, &mut session).await.unwrap_err();
        assert!(matches!(err, PlatformError::Unavailable(_)));
    }

    #[tokio::test]
    async fn captures_the_monitor_under_the_cursor() {
        let capturer = WindowsScreenCapturer::new();
        let mut session = CaptureSession::default();
        let req = CaptureRequest {
            monitor: None,
            exclude_titles: Vec::new(),
        };
        let frame = capturer.capture_once(req, &mut session).await.unwrap();
        assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
        assert!(session.restore_token.is_none());
    }
}
