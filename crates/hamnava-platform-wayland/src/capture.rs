//! Single-frame `ScreenCast` portal capture. KDE chooses the monitor; pixels
//! remain in memory and the portal session is closed after each capture.

use std::{cell::RefCell, io::Cursor, os::fd::OwnedFd, rc::Rc, time::Duration};

use ashpd::desktop::{
    screencast::{CursorMode, Screencast, SourceType},
    PersistMode,
};
use async_trait::async_trait;
use hamnava_platform::{
    CaptureFrame, CaptureRequest, CaptureSession, PlatformError, ScreenCapturer,
};
use pipewire::{
    context::ContextBox,
    main_loop::MainLoopBox,
    spa::{
        param::{
            format::{FormatProperties, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
            ParamType,
        },
        pod::{object, property, serialize::PodSerializer, Pod, Value},
        utils::{Direction, SpaTypes},
    },
    stream::{StreamBox, StreamFlags, StreamState},
};

/// Screen capturer backed by the `ScreenCast` portal and `PipeWire`.
pub struct WaylandScreenCapturer;

impl WaylandScreenCapturer {
    /// Constructs a capturer without connecting to the portal.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_platform::{PlatformBackend, ScreenCapturer};
    /// use hamnava_platform_wayland::WaylandBackend;
    /// let capturer = WaylandBackend::new().capturer();
    /// assert!(capturer.is_some());
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Default for WaylandScreenCapturer {
    fn default() -> Self {
        Self::new()
    }
}

fn portal_error(error: impl std::fmt::Display) -> PlatformError {
    PlatformError::Portal(error.to_string())
}

#[async_trait]
impl ScreenCapturer for WaylandScreenCapturer {
    #[allow(clippy::significant_drop_tightening)] // LATEST_TOKEN is held on purpose
    async fn capture_once(
        &self,
        req: CaptureRequest,
        state: &mut CaptureSession,
    ) -> Result<CaptureFrame, PlatformError> {
        // Wayland forbids selecting a monitor by global pointer position or
        // excluding arbitrary windows. Don't silently honor impossible requests.
        if req.monitor.is_some() || !req.exclude_titles.is_empty() {
            return Err(PlatformError::Unavailable(
                "Wayland capture uses the portal-selected monitor and cannot exclude windows"
                    .into(),
            ));
        }
        // Held for the whole capture: a second capture waits here instead of stacking a dialog.
        let mut latest = LATEST_TOKEN.lock().await;
        let token = latest.clone().or_else(|| state.restore_token.clone());
        let proxy = Screencast::new().await.map_err(portal_error)?;
        let session = proxy.create_session().await.map_err(portal_error)?;
        let negotiation = async {
            proxy
                .select_sources(
                    &session,
                    CursorMode::Hidden,
                    SourceType::Monitor.into(),
                    false,
                    token.as_deref(),
                    PersistMode::ExplicitlyRevoked,
                )
                .await
                .map_err(portal_error)?
                .response()
                .map_err(portal_error)?;
            let response = proxy
                .start(&session, None)
                .await
                .map_err(portal_error)?
                .response()
                .map_err(portal_error)?;
            let node = response
                .streams()
                .first()
                .ok_or_else(|| portal_error("portal returned no monitor stream"))?
                .pipe_wire_node_id();
            *latest = response.restore_token().map(str::to_owned);
            state.restore_token.clone_from(&latest);
            let fd = proxy
                .open_pipe_wire_remote(&session)
                .await
                .map_err(portal_error)?;
            Ok::<_, PlatformError>((fd, node))
        };
        let negotiated = tokio::time::timeout(Duration::from_secs(120), negotiation)
            .await
            .map_err(|_| portal_error("screen selection timed out"))
            .and_then(std::convert::identity);
        let result = match negotiated {
            Ok((fd, node)) => capture_hidden(fd, node).await,
            Err(error) => Err(error),
        };
        // Close on success, denied permission, negotiation failure and timeout.
        // The worker owns its FD, is bounded by its own timer, and is always joined.
        match tokio::time::timeout(Duration::from_secs(5), session.close()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "could not close capture portal session"),
            Err(_) => tracing::warn!("capture portal session close timed out"),
        }
        result
    }
}

/// The newest restore token the portal issued. Tokens are single-use, so the
/// prompt and snip paths must share one, never spend an older copy of it.
static LATEST_TOKEN: tokio::sync::Mutex<Option<String>> = tokio::sync::Mutex::const_new(None);

/// Captures currently holding Hamnava's windows hidden.
#[derive(Debug, Default)]
struct HideCount(usize);

impl HideCount {
    /// Counts a capture in; `true` when it is the one that must hide.
    fn enter(&mut self) -> bool {
        self.0 = self.0.saturating_add(1);
        self.0 == 1
    }

    /// Counts a capture out; `true` when it is the last and must show again.
    fn leave(&mut self) -> bool {
        let was = self.0;
        self.0 = was.saturating_sub(1);
        was == 1
    }
}

/// Held across the hide/show D-Bus calls, so they reach the shell in count order.
static HIDES: tokio::sync::Mutex<HideCount> = tokio::sync::Mutex::const_new(HideCount(0));

/// Counts the capture out when dropped, so a cancelled one can't leave the pet invisible.
struct Unhide(Option<crate::shell::GnomeShell>);

impl Drop for Unhide {
    fn drop(&mut self) {
        if let (Some(shell), Ok(runtime)) = (self.0.take(), tokio::runtime::Handle::try_current()) {
            runtime.spawn(async move {
                let mut hides = HIDES.lock().await;
                if hides.leave() {
                    shell.set_hidden(false).await;
                }
            });
        }
    }
}

/// Captures one frame with Hamnava's own windows hidden where GNOME allows it.
pub async fn capture_hidden(fd: OwnedFd, node: u32) -> Result<CaptureFrame, PlatformError> {
    let shell = crate::shell::GnomeShell::shared().await;
    let _unhide = match shell {
        Some(shell) => {
            let mut hides = HIDES.lock().await;
            // Counted in and armed with no await between: a cancelled run still counts out.
            let first = hides.enter();
            let unhide = Unhide(Some(shell.clone()));
            if first && shell.set_hidden(true).await {
                // One repaint, so the frame no longer contains them.
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            drop(hides);
            unhide
        }
        None => Unhide(None),
    };
    tokio::task::spawn_blocking(move || capture_frame(fd, node))
        .await
        .map_err(portal_error)?
}

pub fn capture_frame(fd: OwnedFd, node: u32) -> Result<CaptureFrame, PlatformError> {
    pipewire::init();
    let mainloop = Rc::new(MainLoopBox::new(None).map_err(portal_error)?);
    let context = ContextBox::new(mainloop.loop_(), None).map_err(portal_error)?;
    let core = context.connect_fd(fd, None).map_err(portal_error)?;
    let stream = StreamBox::new(
        &core,
        "hamnava-screen-capture",
        pipewire::properties::properties! {
            *pipewire::keys::MEDIA_TYPE => "Video",
            *pipewire::keys::MEDIA_CATEGORY => "Capture",
            *pipewire::keys::MEDIA_ROLE => "Screen",
        },
    )
    .map_err(portal_error)?;
    let format = Rc::new(RefCell::new(VideoInfoRaw::new()));
    let result = Rc::new(RefCell::new(None));
    let format_changed = Rc::clone(&format);
    let format_process = Rc::clone(&format);
    let result_process = Rc::clone(&result);
    let result_state = Rc::clone(&result);
    let loop_process = Rc::clone(&mainloop);
    let loop_state = Rc::clone(&mainloop);
    let listener = stream
        .add_local_listener::<()>()
        .state_changed(move |_, (), _, state| {
            if let StreamState::Error(error) = state {
                *result_state.borrow_mut() = Some(Err(portal_error(error)));
                loop_state.quit();
            }
        })
        .param_changed(move |_, (), id, pod| {
            if id == ParamType::Format.as_raw() {
                if let Some(pod) = pod {
                    // An invalid format remains Unknown and will be rejected.
                    let mut info = VideoInfoRaw::new();
                    if info.parse(pod).is_ok() {
                        *format_changed.borrow_mut() = info;
                    }
                }
            }
        })
        .process(move |stream, ()| {
            if result_process.borrow().is_some() {
                return;
            }
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            // Empty buffers can arrive before the compositor has painted a frame.
            if data.chunk().size() == 0 {
                return;
            }
            let info = *format_process.borrow();
            let captured = mapped_frame(data, info);
            *result_process.borrow_mut() = Some(captured);
            loop_process.quit();
        })
        .register()
        .map_err(portal_error)?;
    let loop_timer = Rc::clone(&mainloop);
    let timer = mainloop.loop_().add_timer(move |_| loop_timer.quit());
    timer
        .update_timer(Some(Duration::from_secs(10)), None)
        .into_result()
        .map_err(portal_error)?;
    // Restrict negotiation to packed, four-byte formats. In particular, do not
    // offer DMA-BUF modifiers: the one-frame reader needs CPU-mapped data.
    let value = Value::Object(object! {
        SpaTypes::ObjectParamFormat, ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Choice, Enum, Id,
            VideoFormat::BGRx, VideoFormat::BGRx, VideoFormat::BGRA, VideoFormat::RGBx, VideoFormat::RGBA),
    });
    let (bytes, _) =
        PodSerializer::serialize(Cursor::new(Vec::new()), &value).map_err(portal_error)?;
    let bytes = bytes.into_inner();
    let pod = Pod::from_bytes(&bytes).ok_or_else(|| portal_error("invalid format pod"))?;
    stream
        .connect(
            Direction::Input,
            Some(node),
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
            &mut [pod],
        )
        .map_err(portal_error)?;
    mainloop.run();
    drop(listener);
    let captured = result
        .borrow_mut()
        .take()
        .unwrap_or_else(|| Err(portal_error("PipeWire frame capture timed out")));
    captured
}

fn mapped_frame(
    data: &mut pipewire::spa::buffer::Data,
    info: VideoInfoRaw,
) -> Result<CaptureFrame, PlatformError> {
    let blue_first = match info.format() {
        VideoFormat::BGRx | VideoFormat::BGRA => true,
        VideoFormat::RGBx | VideoFormat::RGBA => false,
        _ => return Err(portal_error("unsupported PipeWire pixel format")),
    };
    let (offset, size, stride) = (
        data.chunk().offset(),
        data.chunk().size(),
        data.chunk().stride(),
    );
    let bytes = data
        .data()
        .ok_or_else(|| portal_error("PipeWire frame is not CPU mapped"))?;
    let size_pixels = info.size();
    let rgba = crate::pixels::rgba(
        bytes,
        offset,
        size,
        stride,
        size_pixels.width,
        size_pixels.height,
        blue_first,
    )?;
    Ok(CaptureFrame {
        rgba,
        width: size_pixels.width,
        height: size_pixels.height,
        monitor: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_hides_show_only_when_the_last_ends() {
        let mut count = HideCount::default();
        assert!(count.enter(), "first capture hides");
        assert!(!count.enter(), "second capture is already hidden");
        assert!(!count.leave(), "first capture ending keeps them hidden");
        assert!(count.leave(), "last capture ending shows them");
    }

    #[tokio::test]
    async fn rejects_unsupported_monitor_selection_before_connecting() {
        let result = WaylandScreenCapturer::new()
            .capture_once(
                CaptureRequest {
                    monitor: Some(2),
                    exclude_titles: Vec::new(),
                },
                &mut CaptureSession::default(),
            )
            .await;
        assert!(matches!(result, Err(PlatformError::Unavailable(_))));
    }

    #[tokio::test]
    #[ignore = "requires a live KDE Wayland session and portal consent"]
    async fn captures_real_frame() {
        let mut session = CaptureSession::default();
        for _ in 0..2 {
            let frame = WaylandScreenCapturer::new()
                .capture_once(
                    CaptureRequest {
                        monitor: None,
                        exclude_titles: Vec::new(),
                    },
                    &mut session,
                )
                .await
                .unwrap();
            assert!(frame.width > 0 && frame.height > 0);
            assert_eq!(
                frame.rgba.len() as u64,
                u64::from(frame.width) * u64::from(frame.height) * 4
            );
        }
    }
}
