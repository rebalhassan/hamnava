//! Reads text in a window's picture, on this device.
//!
//! The picture stays in memory and never leaves this computer, and what was read
//! is never logged. The pixels are overwritten as soon as macOS lets go of them.
//! Copies that macOS makes for itself cannot be reached.
use std::time::Duration;

use hamnava_platform::{
    ControlKey, ControlNode, ControlOrigin, ControlRole, MonitorBounds, PlatformError,
};
use tokio::sync::Semaphore;

use crate::frame::Frame;

/// The longest one reading may take, waiting for its turn included.
const LIMIT: Duration = Duration::from_secs(5);

/// Only one reading at a time.
static TURN: Semaphore = Semaphore::const_new(1);

fn unavailable(reason: impl Into<String>) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

/// One recognised line, and where it is in the picture: x, y, width and height
/// from 0 to 1, counted up from the bottom left, as Vision gives them.
struct Line {
    text: String,
    unit: [f64; 4],
}

/// Where a box of the picture is on the screen. The picture's own size drops out,
/// so the display's scale does not matter.
fn to_points([x, y, w, h]: [f64; 4], window: Frame) -> Frame {
    Frame {
        x: x.mul_add(window.w, window.x),
        y: (1.0 - y - h).mul_add(window.h, window.y),
        w: w * window.w,
        h: h * window.h,
    }
}

/// The lines with text in them, the highest first.
fn in_order(mut lines: Vec<Line>) -> Vec<Line> {
    lines.retain(|line| !line.text.trim().is_empty());
    let top = |line: &Line| line.unit[1] + line.unit[3];
    lines.sort_by(|a, b| top(b).total_cmp(&top(a)));
    lines
}

fn node(text: String, index: i32, bounds: MonitorBounds) -> ControlNode {
    ControlNode {
        key: ControlKey(vec![i32::MIN, index]),
        parent: None,
        role: ControlRole::Text,
        name: text,
        value: None,
        automation_id: String::new(),
        bounds,
        enabled: true,
        focused: false,
        password: false,
        checked: None,
        expanded: None,
        verbs: Vec::new(),
        origin: ControlOrigin::RecognisedText,
    }
}

/// Whether a buffer holds exactly a picture of this size, four bytes a pixel.
fn fits(length: usize, width: u32, height: u32) -> bool {
    let needed = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4));
    needed.is_some() && needed == u64::try_from(length).ok()
}

/// Runs `work` on a blocking thread, one at a time, and gives up after `limit`.
/// Work that overruns keeps its turn until it really ends, so the next one
/// cannot start beside it.
async fn bounded<T: Send + 'static>(
    turn: &'static Semaphore,
    limit: Duration,
    work: impl FnOnce() -> Result<T, PlatformError> + Send + 'static,
) -> Result<T, PlatformError> {
    tokio::time::timeout(limit, async {
        let permit = turn
            .acquire()
            .await
            .map_err(|_| unavailable("text recognition is closed"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work()
        })
        .await
        .map_err(|_| unavailable("text recognition stopped"))?
    })
    .await
    .map_err(|_| unavailable("reading the text took too long"))?
}

#[cfg(target_os = "macos")]
pub use native::recognise;

#[cfg(target_os = "macos")]
mod native {
    use std::ffi::c_void;
    use std::ops::Deref;
    use std::ptr::NonNull;
    use std::time::Instant;

    use hamnava_platform::{ControlNode, PlatformError};
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::AnyThread;
    use objc2_core_graphics::{
        CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
        CGImageAlphaInfo,
    };
    use objc2_foundation::{NSArray, NSDictionary};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
    };

    use super::{bounded, fits, in_order, node, to_points, unavailable, Line, LIMIT, TURN};
    use crate::controls::{bounds, check_process};
    use crate::geometry::displays;
    use crate::permissions::{denied, granted, Permission};
    use crate::windows_list::{on_screen, parse_id, Window};

    /// The lines of text in the window's picture, top first. Empty when there are
    /// none.
    pub async fn recognise(window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
        if !granted(Permission::ScreenRecording) {
            return Err(denied(Permission::ScreenRecording));
        }
        let (pid, number) =
            parse_id(window_id).ok_or_else(|| unavailable("invalid window identifier"))?;
        bounded(&TURN, LIMIT, move || autoreleasepool(|_| read(pid, number))).await
    }

    fn read(pid: i32, number: u32) -> Result<Vec<ControlNode>, PlatformError> {
        check_process(pid)?;
        let started = Instant::now();
        let before = listed(pid, number)?;
        let shot = xcap::Window::all()
            .map_err(xcap_error)?
            .into_iter()
            .find(|window| window.id().ok() == Some(number))
            .ok_or_else(|| unavailable("the window is gone"))?;
        let turn = hamnava_platform::capture_turn();
        // Only this window, so nothing of Hamnava's own is in the picture.
        let image = shot.capture_image();
        drop(turn);
        let image = image.map_err(xcap_error)?;
        let (width, height) = image.dimensions();
        let pixels = Pixels(image.into_raw());
        if listed(pid, number)?.frame != before.frame {
            return Err(unavailable("the window moved, read it again"));
        }
        let lines = in_order(lines(pixels, width, height)?);
        let displays = displays()?;
        tracing::info!(
            lines = lines.len(),
            ms = started.elapsed().as_millis(),
            "window text read"
        );
        Ok(lines
            .into_iter()
            .zip(0..)
            .map(|(line, index)| {
                let place = to_points(line.unit, before.frame);
                node(line.text, index, bounds(&displays, Some(place)))
            })
            .collect())
    }

    fn listed(pid: i32, number: u32) -> Result<Window, PlatformError> {
        on_screen()?
            .into_iter()
            .find(|window| window.pid == pid && window.number == number)
            .ok_or_else(|| unavailable("the window is gone"))
    }

    #[allow(clippy::needless_pass_by_value)] // used as a `map_err` fn pointer
    fn xcap_error(error: xcap::XCapError) -> PlatformError {
        unavailable(format!("screen capture failed: {error}"))
    }

    /// A picture's pixels, overwritten when dropped.
    pub(super) struct Pixels(pub(super) Vec<u8>);

    impl Drop for Pixels {
        fn drop(&mut self) {
            self.0.fill(0);
            // Keeps the compiler from leaving that out.
            std::hint::black_box(&self.0);
        }
    }

    /// Called once by Core Graphics, when nothing uses the picture any more.
    unsafe extern "C-unwind" fn release(pixels: *mut c_void, _data: NonNull<c_void>, _size: usize) {
        // SAFETY: `picture` made this pointer with `Box::into_raw`, and Core
        // Graphics gives it back exactly once.
        drop(unsafe { Box::from_raw(pixels.cast::<Pixels>()) });
    }

    fn picture(pixels: Pixels, width: u32, height: u32) -> Option<impl Deref<Target = CGImage>> {
        if width == 0 || height == 0 || !fits(pixels.0.len(), width, height) {
            return None;
        }
        let (width, height) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
        let pixels = Box::new(pixels);
        let (data, size) = (pixels.0.as_ptr().cast::<c_void>(), pixels.0.len());
        let owner = Box::into_raw(pixels);
        // SAFETY: the data stays in place and unchanged until `release` frees its
        // owner, and `size` is its length.
        let provider =
            unsafe { CGDataProvider::with_data(owner.cast(), data, size, Some(release)) };
        let Some(provider) = provider else {
            // SAFETY: without a provider `release` is never called, so this is the
            // only use of the pointer made above.
            drop(unsafe { Box::from_raw(owner) });
            return None;
        };
        let colors = CGColorSpace::new_device_rgb()?;
        // SAFETY: the sizes describe the data exactly, as checked above, and a null
        // `decode` means the usual range.
        unsafe {
            CGImage::new(
                width,
                height,
                8,
                32,
                width * 4,
                Some(&colors),
                CGBitmapInfo(CGImageAlphaInfo::NoneSkipLast.0),
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
    }

    /// Reads a picture of four bytes a pixel: red, green, blue, unused.
    pub(super) fn lines(
        pixels: Pixels,
        width: u32,
        height: u32,
    ) -> Result<Vec<Line>, PlatformError> {
        let image = picture(pixels, width, height)
            .ok_or_else(|| unavailable("the window's picture could not be used"))?;
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        // It would turn names and codes into words.
        request.setUsesLanguageCorrection(false);
        request.setAutomaticallyDetectsLanguage(true);
        // SAFETY: an empty dictionary has no values of a wrong type.
        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                &image,
                &NSDictionary::new(),
            )
        };
        let asked: Retained<VNRequest> =
            Retained::into_super(Retained::into_super(request.clone()));
        handler
            .performRequests_error(&NSArray::from_retained_slice(&[asked]))
            // The code only: a message could quote what was on the screen.
            .map_err(|error| {
                unavailable(format!("text recognition failed (error {})", error.code()))
            })?;
        let Some(found) = request.results() else {
            return Ok(Vec::new());
        };
        Ok(found
            .iter()
            .filter_map(|line| {
                let best = line.topCandidates(1).firstObject()?;
                // SAFETY: only reads the box of a finished result.
                let place = unsafe { line.boundingBox() };
                Some(Line {
                    text: best.string().to_string(),
                    unit: [
                        place.origin.x,
                        place.origin.y,
                        place.size.width,
                        place.size.height,
                    ],
                })
            })
            .collect())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::live::TextEdit;

        #[test]
        fn reads_two_lines_top_first() {
            let pixels = include_bytes!("../tests/fixtures/two-lines.rgba").to_vec();
            let lines = in_order(lines(Pixels(pixels), 240, 100).unwrap());
            let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
            assert_eq!(texts, ["Hello", "World"]);
            let [hello, world] = lines.as_slice() else {
                unreachable!()
            };
            assert!(hello.unit[1] > 0.5 && world.unit[1] < 0.5, "counted up");
        }

        #[tokio::test]
        async fn a_missing_permission_is_named() {
            let error = recognise("1:1").await.unwrap_err();
            match error {
                PlatformError::PermissionDenied(what) => assert_eq!(what, "Screen Recording"),
                // Where it is granted, there is still no such window.
                _ => assert!(granted(Permission::ScreenRecording)),
            }
        }

        #[tokio::test]
        #[ignore = "live: opens a TextEdit window of its own"]
        async fn live_ci_reads_text() {
            let window = TextEdit::open_with("Hello\nWorld\n");
            let started = Instant::now();
            let found = recognise(&window.id()).await.unwrap();
            println!(
                "{} lines in {} ms",
                found.len(),
                started.elapsed().as_millis()
            );
            assert_ne!(found.len(), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::bounds;

    fn line(text: &str, unit: [f64; 4]) -> Line {
        Line {
            text: text.into(),
            unit,
        }
    }

    #[test]
    fn boxes_flip_and_map_to_the_window() {
        let window = Frame {
            x: -1920.0,
            y: 0.0,
            w: 1000.0,
            h: 500.0,
        };
        // Low in the picture is near 0 for Vision and near the bottom here.
        let low = to_points([0.1, 0.0, 0.5, 0.1], window);
        assert_eq!((low.x, low.w, low.h), (-1820.0, 500.0, 50.0));
        assert!((low.y - 450.0).abs() < 1e-9);
        let all = to_points([0.0, 0.0, 1.0, 1.0], window);
        assert_eq!(all, window);
    }

    #[test]
    fn lines_go_from_top_to_bottom_and_empty_ones_are_left_out() {
        let sorted = in_order(vec![
            line("low", [0.1, 0.1, 0.5, 0.1]),
            line(" ", [0.1, 0.4, 0.5, 0.1]),
            line("high", [0.1, 0.8, 0.5, 0.1]),
        ]);
        let texts: Vec<_> = sorted.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["high", "low"]);
    }

    #[test]
    fn a_line_is_text_that_can_only_be_clicked() {
        let node = node("Hello".into(), 3, bounds(&[], None));
        assert_eq!(node.key, ControlKey(vec![i32::MIN, 3]));
        assert_eq!(node.role, ControlRole::Text);
        assert_eq!(node.origin, ControlOrigin::RecognisedText);
        assert!(node.verbs.is_empty() && node.parent.is_none());
    }

    #[test]
    fn a_picture_has_to_fill_its_size() {
        assert!(fits(8, 2, 1) && fits(0, 0, 0));
        assert!(!fits(7, 2, 1) && !fits(9, 2, 1));
        assert!(!fits(0, u32::MAX, u32::MAX));
    }

    #[tokio::test]
    async fn readings_take_turns() {
        static TURN: Semaphore = Semaphore::const_new(1);
        static INSIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let work = || {
            use std::sync::atomic::Ordering::SeqCst;
            let others = INSIDE.fetch_add(1, SeqCst);
            std::thread::sleep(Duration::from_millis(30));
            INSIDE.fetch_sub(1, SeqCst);
            Ok(others)
        };
        let (a, b) = tokio::join!(
            bounded(&TURN, Duration::from_secs(5), work),
            bounded(&TURN, Duration::from_secs(5), work)
        );
        assert_eq!((a.unwrap(), b.unwrap()), (0, 0));
    }

    #[tokio::test]
    async fn a_slow_reading_is_given_up_and_keeps_its_turn() {
        static TURN: Semaphore = Semaphore::const_new(1);
        let slow = bounded(&TURN, Duration::from_millis(30), || {
            std::thread::sleep(Duration::from_millis(300));
            Ok(())
        });
        assert!(slow.await.is_err());
        assert_eq!(TURN.available_permits(), 0, "still running");
        let next = bounded(&TURN, Duration::from_secs(5), || Ok(()));
        assert!(next.await.is_ok());
    }
}
