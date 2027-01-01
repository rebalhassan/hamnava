//! Text recognition on this device, for windows whose controls cannot be read.
//!
//! The picture stays in memory and never leaves this computer, and what was
//! read is never logged. The pixels are overwritten after use, with one
//! exception: if Windows is slow to let go of the picture after a reading was
//! cancelled, its pixels may be released without being overwritten.
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hamnava_platform::{
    ControlKey, ControlNode, ControlOrigin, ControlRole, MonitorBounds, PlatformError,
};
use tokio::sync::Semaphore;
use windows::core::Interface;
use windows::Foundation::{AsyncOperationCompletedHandler, Rect};
use windows::Graphics::Imaging::{BitmapBufferAccessMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::{OcrEngine, OcrResult};
use windows::Win32::System::WinRT::IMemoryBufferByteAccess;
use windows_sys::Win32::{
    Foundation::{BOOL, HWND, LPARAM, RECT},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
    UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, GWL_EXSTYLE, WS_EX_TRANSPARENT,
    },
};

/// The longest one reading may take, waiting for its turn included.
const LIMIT: Duration = Duration::from_secs(5);

/// How long a cancelled recognition gets to let go of the picture.
const CANCEL_GRACE: Duration = Duration::from_millis(500);

/// Only one reading at a time.
static TURN: Semaphore = Semaphore::const_new(1);

/// One recognised line, in screen pixels.
struct Line {
    text: String,
    bounds: MonitorBounds,
}

/// Lines of text in the window's picture. Empty when Windows has no language
/// installed that it can recognise.
///
/// # Errors
/// Returns an error if the window is Hamnava's own, minimized or not in
/// front, or if it cannot be captured and read within five seconds.
pub async fn recognise(window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
    let window = window_id
        .parse::<usize>()
        .map_err(|_| unavailable("invalid window identifier"))?;
    let lines = bounded(&TURN, LIMIT, move |deadline| read(window, deadline)).await?;
    Ok(lines
        .into_iter()
        .zip(0..)
        .map(|(line, index)| node(line, index))
        .collect())
}

fn node(line: Line, index: i32) -> ControlNode {
    ControlNode {
        key: ControlKey(vec![i32::MIN, index]),
        parent: None,
        role: ControlRole::Text,
        name: line.text,
        value: None,
        automation_id: String::new(),
        bounds: line.bounds,
        enabled: true,
        focused: false,
        password: false,
        checked: None,
        expanded: None,
        verbs: Vec::new(),
        origin: ControlOrigin::RecognisedText,
    }
}

fn unavailable(reason: &str) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

fn too_slow() -> PlatformError {
    unavailable("reading the text took too long")
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` fn pointer
fn winrt_error(error: windows::core::Error) -> PlatformError {
    // The code only: a message could quote what was on screen.
    PlatformError::Unavailable(format!("text recognition failed: {:?}", error.code()))
}

#[allow(clippy::needless_pass_by_value)] // used as a `map_err` fn pointer
fn xcap_error(error: xcap::XCapError) -> PlatformError {
    PlatformError::Unavailable(format!("screen capture failed: {error}"))
}

/// Runs `work` on a blocking thread, one at a time, and gives up after `limit`.
/// Work that overruns keeps its turn until it really ends, so the next one
/// cannot start beside it.
async fn bounded<T: Send + 'static>(
    turn: &'static Semaphore,
    limit: Duration,
    work: impl FnOnce(Instant) -> Result<T, PlatformError> + Send + 'static,
) -> Result<T, PlatformError> {
    let deadline = Instant::now() + limit;
    tokio::time::timeout(limit, async {
        let permit = turn
            .acquire()
            .await
            .map_err(|_| unavailable("text recognition is closed"))?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            work(deadline)
        })
        .await
        .map_err(|_| unavailable("text recognition stopped"))?
    })
    .await
    .map_err(|_| too_slow())?
}

/// Captures and reads the window. Blocks.
fn read(window: usize, deadline: Instant) -> Result<Vec<Line>, PlatformError> {
    let window = window as HWND;
    front_bounds(window)?;
    let Some(engine) = engine()? else {
        return Ok(Vec::new());
    };
    let longest = OcrEngine::MaxImageDimension().map_err(winrt_error)?;
    let (shot, area, mut covers) = capture(window, deadline)?;
    let (scale, width, height) = fitted((area.width, area.height), longest);
    let picture = Picture::new(width, height).map_err(winrt_error)?;
    picture
        .edit(|bytes, stride| draw(&shot.0, area.width, bytes, stride, (width, height), scale))
        .map_err(winrt_error)?;
    drop(shot);
    let result = run(&engine, &picture, deadline)?;
    drop(picture);
    let lines = lines_of(&result, (width, height), scale, area).map_err(winrt_error)?;
    // Windows may have moved while the text was being read.
    covers.extend(windows_over(window)?);
    Ok(uncovered(lines, &covers))
}

/// The recogniser for the user's languages, or none when none is installed.
fn engine() -> Result<Option<OcrEngine>, PlatformError> {
    match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(engine) => Ok(Some(engine)),
        // Windows succeeds with a null engine when no language fits.
        Err(error) if error.code().is_ok() => Ok(None),
        Err(error) => Err(winrt_error(error)),
    }
}

/// What decides whether a window may be read.
#[derive(Clone, Copy)]
struct WindowState {
    own: bool,
    minimized: bool,
    front: bool,
}

const fn refusal(state: WindowState) -> Option<&'static str> {
    if state.own {
        Some("Hamnava does not read its own windows")
    } else if state.minimized {
        Some("the window is minimized")
    } else if !state.front {
        // Something else could be drawn over it.
        Some("the window is not in front")
    } else {
        None
    }
}

/// The visible bounds of `window`, if it may be read now.
fn front_bounds(window: HWND) -> Result<MonitorBounds, PlatformError> {
    let mut process = 0;
    // SAFETY: these calls validate the handle themselves and keep no pointer;
    // `process` is writable for the call.
    let (thread, minimized, front) = unsafe {
        (
            GetWindowThreadProcessId(window, &raw mut process),
            IsIconic(window) != 0,
            GetForegroundWindow() == window,
        )
    };
    if thread == 0 {
        return Err(unavailable("window is no longer available"));
    }
    let state = WindowState {
        own: process == std::process::id(),
        minimized,
        front,
    };
    refusal(state).map_or_else(
        || visible_bounds(window).ok_or_else(|| unavailable("the window has no visible area")),
        |reason| Err(unavailable(reason)),
    )
}

/// The window without its invisible resize borders, in physical pixels.
fn visible_bounds(window: HWND) -> Option<MonitorBounds> {
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let size = u32::try_from(size_of::<RECT>()).ok()?;
    // SAFETY: `frame` is writable and `size` is its size, as this attribute
    // needs; the call validates the handle.
    let status = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS.unsigned_abs(),
            (&raw mut frame).cast(),
            size,
        )
    };
    if status < 0 {
        return None;
    }
    from_edges(
        frame.left.into(),
        frame.top.into(),
        frame.right.into(),
        frame.bottom.into(),
    )
}

/// Left, top, right and bottom; wide enough never to overflow.
fn edges(bounds: MonitorBounds) -> (i64, i64, i64, i64) {
    let (left, top) = (i64::from(bounds.x), i64::from(bounds.y));
    (
        left,
        top,
        left + i64::from(bounds.width),
        top + i64::from(bounds.height),
    )
}

/// A rectangle with some area, or none.
fn from_edges(left: i64, top: i64, right: i64, bottom: i64) -> Option<MonitorBounds> {
    Some(MonitorBounds {
        x: left.try_into().ok()?,
        y: top.try_into().ok()?,
        width: u32::try_from(right - left)
            .ok()
            .filter(|width| *width > 0)?,
        height: u32::try_from(bottom - top)
            .ok()
            .filter(|height| *height > 0)?,
    })
}

fn overlap(one: MonitorBounds, other: MonitorBounds) -> Option<MonitorBounds> {
    let (one, other) = (edges(one), edges(other));
    from_edges(
        one.0.max(other.0),
        one.1.max(other.1),
        one.2.min(other.2),
        one.3.min(other.3),
    )
}

fn wipe(pixels: &mut [u8]) {
    pixels.fill(0);
    // Keeps the compiler from dropping a fill nobody reads.
    std::hint::black_box(pixels);
}

/// Captured RGBA pixels, overwritten when dropped.
struct Shot(Vec<u8>);

impl Drop for Shot {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// The window's pixels, the part of the screen they show (the window clipped
/// to the monitor it is mostly on), and what covered it at that moment.
fn capture(
    window: HWND,
    deadline: Instant,
) -> Result<(Shot, MonitorBounds, Vec<MonitorBounds>), PlatformError> {
    let turn = hamnava_platform::capture_turn();
    if Instant::now() >= deadline {
        return Err(too_slow());
    }
    // Checked here because waiting for the turn takes time.
    let bounds = front_bounds(window)?;
    let (monitor, screen, area) = xcap::Monitor::all()
        .map_err(xcap_error)?
        .into_iter()
        .filter_map(|monitor| {
            let screen = MonitorBounds {
                x: monitor.x().ok()?,
                y: monitor.y().ok()?,
                width: monitor.width().ok()?,
                height: monitor.height().ok()?,
            };
            Some((monitor, screen, overlap(bounds, screen)?))
        })
        .max_by_key(|(_, _, area)| u64::from(area.width) * u64::from(area.height))
        .ok_or_else(|| unavailable("the window is not on a monitor"))?;
    let image = monitor.capture_region(
        area.x.abs_diff(screen.x),
        area.y.abs_diff(screen.y),
        area.width,
        area.height,
    );
    let covers = windows_over(window);
    drop(turn);
    let image = image.map_err(xcap_error)?;
    let size = image.dimensions();
    let shot = Shot(image.into_raw());
    let covers = covers?;
    if size != (area.width, area.height) {
        return Err(unavailable("the capture has the wrong size"));
    }
    // Another window may have come to the front, or this one moved, meanwhile.
    if front_bounds(window)? != bounds {
        return Err(unavailable("the window moved while it was read"));
    }
    Ok((shot, area, covers))
}

/// Image pixels per screen pixel, and the image size, so that no side is
/// longer than `longest`.
fn fitted((width, height): (u32, u32), longest: u32) -> (f64, u32, u32) {
    let scale = (f64::from(longest) / f64::from(width.max(height).max(1))).min(1.0);
    // In range: the scale is between 0 and 1.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    (scale, side(width), side(height))
}

/// Draws RGBA `source`, `source_width` pixels wide, into BGRA `target`. Each
/// pixel is the average of the source pixels it stands for.
fn draw(
    source: &[u8],
    source_width: u32,
    target: &mut [u8],
    stride: usize,
    (width, height): (u32, u32),
    scale: f64,
) {
    let row_bytes = source_width as usize * 4;
    if scale >= 1.0 {
        // The usual case, kept fast: full size needs no averaging.
        let rows = source.chunks_exact(row_bytes.max(4));
        for (line, out) in rows.zip(target.chunks_mut(stride.max(1))) {
            for (rgba, pixel) in line.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
                if let ([red, green, blue, _], [b, g, r, a]) = (rgba, pixel) {
                    (*b, *g, *r, *a) = (*blue, *green, *red, u8::MAX);
                }
            }
        }
        return;
    }
    // In range: both ends are positive and about the size of the source.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let span = |index: u32| {
        let first = (f64::from(index) / scale).floor() as usize;
        let last = (f64::from(index + 1) / scale).ceil() as usize;
        first..last.max(first + 1)
    };
    let columns: Vec<_> = (0..width).map(span).collect();
    for (row, out) in (0..height).zip(target.chunks_mut(stride.max(1))) {
        for (column, pixel) in columns.iter().zip(out.chunks_exact_mut(4)) {
            let mut sums = [0_u32; 3];
            let mut count = 0;
            for y in span(row) {
                let Some(line) = source.get(y * row_bytes..(y + 1) * row_bytes) else {
                    continue;
                };
                let end = column.end.min(source_width as usize);
                let Some(found) = line.get(column.start * 4..end * 4) else {
                    continue;
                };
                for rgba in found.chunks_exact(4) {
                    for (sum, value) in sums.iter_mut().zip(rgba) {
                        *sum += u32::from(*value);
                    }
                    count += 1;
                }
            }
            let [red, green, blue] =
                sums.map(|sum| u8::try_from(sum / count.max(1)).unwrap_or(u8::MAX));
            pixel.copy_from_slice(&[blue, green, red, u8::MAX]);
        }
    }
}

/// The bitmap Windows reads, overwritten and released when dropped. While a
/// cancelled recognition still holds it, it cannot be overwritten and is only
/// released.
struct Picture(SoftwareBitmap);

impl Picture {
    fn new(width: u32, height: u32) -> windows::core::Result<Self> {
        let side = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        SoftwareBitmap::Create(BitmapPixelFormat::Bgra8, side(width), side(height)).map(Self)
    }

    /// Gives `change` the bitmap's bytes and the length of one row.
    fn edit(&self, change: impl FnOnce(&mut [u8], usize)) -> windows::core::Result<()> {
        let buffer = self.0.LockBuffer(BitmapBufferAccessMode::ReadWrite)?;
        let plane = buffer.GetPlaneDescription(0)?;
        let memory = buffer.CreateReference()?;
        let access: IMemoryBufferByteAccess = memory.cast()?;
        let mut start = std::ptr::null_mut();
        let mut length = 0;
        // SAFETY: both pointers are writable for the call.
        unsafe { access.GetBuffer(&raw mut start, &raw mut length)? };
        if !start.is_null() {
            // SAFETY: Windows returned `length` initialised bytes at `start`.
            // They stay valid while `memory` lives, and the lock on the
            // bitmap makes this the only access until it is closed below.
            let bytes = unsafe { std::slice::from_raw_parts_mut(start, length as usize) };
            let first = usize::try_from(plane.StartIndex).unwrap_or(0);
            if let Some(bytes) = bytes.get_mut(first..) {
                change(bytes, usize::try_from(plane.Stride).unwrap_or(0));
            }
        }
        memory.Close()?;
        buffer.Close()
    }

    fn clear(&self) -> windows::core::Result<()> {
        self.edit(|bytes, _| wipe(bytes))
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        if let Err(error) = self.clear() {
            tracing::warn!(code = ?error.code(), "could not overwrite a picture after reading it");
        }
        let _ = self.0.Close();
    }
}

/// Recognises the text, or cancels at the deadline. If Windows has not stopped
/// [`CANCEL_GRACE`] later, the pixels may be released without being
/// overwritten.
fn run(
    engine: &OcrEngine,
    picture: &Picture,
    deadline: Instant,
) -> Result<OcrResult, PlatformError> {
    let operation = engine.RecognizeAsync(&picture.0).map_err(winrt_error)?;
    let (done, wait) = mpsc::channel();
    operation
        .SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
            let _ = done.send(());
            Ok(())
        }))
        .map_err(winrt_error)?;
    let left = deadline.saturating_duration_since(Instant::now());
    if wait.recv_timeout(left).is_err() {
        let _ = operation.Cancel();
        // The picture can only be overwritten once Windows lets go of it.
        let _ = wait.recv_timeout(CANCEL_GRACE);
        return Err(too_slow());
    }
    operation.GetResults().map_err(winrt_error)
}

fn lines_of(
    result: &OcrResult,
    size: (u32, u32),
    scale: f64,
    area: MonitorBounds,
) -> windows::core::Result<Vec<Line>> {
    // Missing when the text is level.
    let angle = result
        .TextAngle()
        .and_then(|angle| angle.Value())
        .unwrap_or(0.0);
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let words = line
            .Words()?
            .into_iter()
            .map(|word| word.BoundingRect())
            .collect::<windows::core::Result<Vec<_>>>()?;
        let text = line.Text()?.to_string_lossy();
        if let Some(found) = line_box(&words, angle, size).filter(|_| !text.trim().is_empty()) {
            lines.push(Line {
                text,
                bounds: to_screen(found, scale, area),
            });
        }
    }
    Ok(lines)
}

/// The box around a line's words, in image pixels. Windows gives the words as
/// if the picture had been turned level, so the box is turned back clockwise
/// by `angle` degrees about the picture's centre.
fn line_box(words: &[Rect], angle: f64, (width, height): (u32, u32)) -> Option<MonitorBounds> {
    let (mut left, mut top) = (f64::INFINITY, f64::INFINITY);
    let (mut right, mut bottom) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for word in words {
        let (x, y) = (f64::from(word.X), f64::from(word.Y));
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + f64::from(word.Width));
        bottom = bottom.max(y + f64::from(word.Height));
    }
    if left >= right || top >= bottom {
        return None;
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let (middle_x, middle_y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    let (x, y) = (
        (left + right) / 2.0 - middle_x,
        (top + bottom) / 2.0 - middle_y,
    );
    let (half_width, half_height) = ((right - left) / 2.0, (bottom - top) / 2.0);
    let centre_x = x.mul_add(cos, -(y * sin)) + middle_x;
    let centre_y = x.mul_add(sin, y * cos) + middle_y;
    let reach_x = half_width.mul_add(cos.abs(), half_height * sin.abs());
    let reach_y = half_width.mul_add(sin.abs(), half_height * cos.abs());
    // Casts of floats saturate, so a strange box stays a valid number.
    #[allow(clippy::cast_possible_truncation)]
    let edge = |value: f64| i64::from(value as i32);
    from_edges(
        edge((centre_x - reach_x).floor()),
        edge((centre_y - reach_y).floor()),
        edge((centre_x + reach_x).ceil()),
        edge((centre_y + reach_y).ceil()),
    )
}

/// A box in the image as screen pixels, rounded outwards and kept inside
/// `window`. `scale` is image pixels per screen pixel.
fn to_screen(line: MonitorBounds, scale: f64, window: MonitorBounds) -> MonitorBounds {
    // In range: clamped to the window's own size.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let along = |start: i32, length: u32, origin: i32, limit: u32| {
        let (start, limit) = (f64::from(start), f64::from(limit));
        let first = (start / scale).floor().clamp(0.0, limit);
        let last = ((start + f64::from(length)) / scale)
            .ceil()
            .clamp(first, limit);
        (origin.saturating_add(first as i32), (last - first) as u32)
    };
    let (x, width) = along(line.x, line.width, window.x, window.width);
    let (y, height) = along(line.y, line.height, window.y, window.height);
    MonitorBounds {
        x,
        y,
        width,
        height,
    }
}

/// Drops lines whose centre is inside one of `covers`: a click there would
/// land on another window.
fn uncovered(mut lines: Vec<Line>, covers: &[MonitorBounds]) -> Vec<Line> {
    lines.retain(|line| {
        let (left, top, right, bottom) = edges(line.bounds);
        let (x, y) = (left + (right - left) / 2, top + (bottom - top) / 2);
        !covers.iter().any(|cover| {
            let (left, top, right, bottom) = edges(*cover);
            (left..right).contains(&x) && (top..bottom).contains(&y)
        })
    });
    lines
}

/// Whether a window stops clicks. Hamnava's click-through overlays can cover
/// the whole screen, and clicks pass them.
const fn takes_clicks(ex_style: u32) -> bool {
    ex_style & WS_EX_TRANSPARENT == 0
}

/// One top-level window, as far as it matters for clicks.
#[derive(Clone, Copy)]
struct Seen {
    window: usize,
    process: u32,
    visible: bool,
    /// Hidden by Windows although it counts as visible, such as a window on
    /// another virtual desktop.
    cloaked: bool,
    ex_style: u32,
    /// None when it has no area.
    bounds: Option<MonitorBounds>,
}

/// Where another process's window, Hamnava's included, would take a click
/// meant for `target`. None when `target` is not among the windows.
fn covering(front_to_back: &[Seen], target: usize) -> Option<Vec<MonitorBounds>> {
    let place = front_to_back
        .iter()
        .position(|seen| seen.window == target)?;
    let process = front_to_back.get(place)?.process;
    Some(
        front_to_back
            .iter()
            .take(place)
            .filter(|seen| {
                seen.process != process
                    && seen.visible
                    && !seen.cloaked
                    && takes_clicks(seen.ex_style)
            })
            .filter_map(|seen| seen.bounds)
            .collect(),
    )
}

/// What covers `target` now.
fn windows_over(target: HWND) -> Result<Vec<MonitorBounds>, PlatformError> {
    covering(&top_level_windows()?, target as usize)
        .ok_or_else(|| unavailable("window is no longer available"))
}

fn is_cloaked(window: HWND) -> bool {
    let mut cloaked = 0_u32;
    // SAFETY: `cloaked` is writable and 4 bytes long, as this attribute
    // needs; the call validates the handle.
    let status = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED.unsigned_abs(),
            (&raw mut cloaked).cast(),
            4,
        )
    };
    status >= 0 && cloaked != 0
}

/// Every top-level window, front to back.
fn top_level_windows() -> Result<Vec<Seen>, PlatformError> {
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        let mut process = 0;
        // SAFETY: EnumWindows supplies the handle; `process` is writable.
        let (visible, ex_style) = unsafe {
            GetWindowThreadProcessId(window, &raw mut process);
            (
                IsWindowVisible(window) != 0,
                GetWindowLongPtrW(window, GWL_EXSTYLE),
            )
        };
        // Extended styles are the low 32 bits.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ex_style = ex_style as u32;
        let seen = Seen {
            window: window as usize,
            process,
            visible,
            cloaked: is_cloaked(window),
            ex_style,
            bounds: visible_bounds(window),
        };
        // SAFETY: `data` is the Vec below, borrowed by nothing else during
        // the synchronous enumeration.
        unsafe { &mut *(data as *mut Vec<Seen>) }.push(seen);
        1
    }
    let mut found: Vec<Seen> = Vec::new();
    // SAFETY: the Vec outlives the synchronous enumeration, and the callback
    // does not keep its pointer. Windows go from front to back.
    if unsafe { EnumWindows(Some(collect), (&raw mut found) as LPARAM) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST;

    const fn rect(x: i32, y: i32, width: u32, height: u32) -> MonitorBounds {
        MonitorBounds {
            x,
            y,
            width,
            height,
        }
    }

    const fn word(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            X: x,
            Y: y,
            Width: width,
            Height: height,
        }
    }

    fn line(bounds: MonitorBounds) -> Line {
        Line {
            text: "line".into(),
            bounds,
        }
    }

    #[test]
    fn boxes_map_back_to_screen_pixels() {
        let window = rect(-1920, 0, 1920, 1080);
        assert_eq!(
            to_screen(rect(100, 50, 200, 10), 0.5, window),
            rect(-1720, 100, 400, 20)
        );
    }

    #[test]
    fn boxes_round_outwards_and_stay_in_the_window() {
        let window = rect(10, 20, 1000, 500);
        // 10 / 0.75 = 13.3 and 21 / 0.75 = 28.
        assert_eq!(
            to_screen(rect(10, 10, 11, 11), 0.75, window),
            rect(23, 33, 15, 15)
        );
        assert_eq!(
            to_screen(rect(-5, 490, 2000, 40), 1.0, window),
            rect(10, 510, 1000, 10)
        );
    }

    #[test]
    fn lines_under_hamnava_are_dropped() {
        let pet = rect(100, 100, 200, 200);
        let under = line(rect(150, 190, 100, 20));
        let beside = line(rect(290, 190, 100, 20));
        let kept = uncovered(vec![under, beside], &[pet]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].bounds, rect(290, 190, 100, 20));
    }

    #[test]
    fn click_through_windows_cover_nothing() {
        assert!(!takes_clicks(WS_EX_TRANSPARENT));
        assert!(!takes_clicks(WS_EX_TRANSPARENT | WS_EX_TOPMOST));
        assert!(takes_clicks(WS_EX_TOPMOST));
        assert!(takes_clicks(0));
    }

    const TARGET: usize = 1;

    /// A visible window of another app over the line at (150, 190).
    const fn other_app() -> Seen {
        Seen {
            window: 2,
            process: 20,
            visible: true,
            cloaked: false,
            ex_style: WS_EX_TOPMOST,
            bounds: Some(rect(100, 100, 200, 200)),
        }
    }

    const fn target() -> Seen {
        Seen {
            window: TARGET,
            process: 10,
            ex_style: 0,
            bounds: Some(rect(0, 0, 1000, 800)),
            ..other_app()
        }
    }

    /// How many lines stay when the screen holds these windows.
    fn kept(front_to_back: &[Seen]) -> usize {
        let covers = covering(front_to_back, TARGET).unwrap();
        uncovered(vec![line(rect(150, 190, 100, 20))], &covers).len()
    }

    #[test]
    fn another_apps_window_in_front_drops_the_line() {
        assert_eq!(kept(&[other_app(), target()]), 0);
    }

    #[test]
    fn windows_that_cannot_take_the_click_drop_nothing() {
        let click_through = Seen {
            ex_style: WS_EX_TRANSPARENT,
            ..other_app()
        };
        let cloaked = Seen {
            cloaked: true,
            ..other_app()
        };
        let hidden = Seen {
            visible: false,
            ..other_app()
        };
        let empty = Seen {
            bounds: None,
            ..other_app()
        };
        for window in [click_through, cloaked, hidden, empty] {
            assert_eq!(kept(&[window, target()]), 1);
        }
    }

    #[test]
    fn the_targets_own_popup_stays_readable() {
        let popup = Seen {
            process: target().process,
            ..other_app()
        };
        assert_eq!(kept(&[popup, target()]), 1);
    }

    #[test]
    fn a_window_behind_the_target_drops_nothing() {
        assert_eq!(kept(&[target(), other_app()]), 1);
    }

    #[test]
    fn a_target_that_is_gone_has_no_known_covers() {
        assert!(covering(&[other_app()], TARGET).is_none());
    }

    #[test]
    fn covers_from_before_and_after_reading_both_count() {
        let first = line(rect(0, 0, 10, 10));
        let second = line(rect(100, 0, 10, 10));
        let free = line(rect(200, 0, 10, 10));
        let covers = [rect(0, 0, 20, 20), rect(90, 0, 30, 20)];
        let kept = uncovered(vec![first, second, free], &covers);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].bounds.x, 200);
    }

    #[test]
    fn only_another_apps_front_window_is_read() {
        let ready = WindowState {
            own: false,
            minimized: false,
            front: true,
        };
        assert!(refusal(ready).is_none());
        assert!(refusal(WindowState { own: true, ..ready }).is_some());
        assert!(refusal(WindowState {
            minimized: true,
            ..ready
        })
        .is_some());
        assert!(refusal(WindowState {
            front: false,
            ..ready
        })
        .is_some());
    }

    #[test]
    fn windows_are_clipped_to_their_monitor() {
        let monitor = rect(0, 0, 1920, 1080);
        assert_eq!(
            overlap(rect(-8, -8, 1000, 2000), monitor),
            Some(rect(0, 0, 992, 1080))
        );
        assert_eq!(overlap(rect(1920, 0, 10, 10), monitor), None);
    }

    #[test]
    fn a_line_covers_all_its_words() {
        let words = [word(10.5, 20.0, 30.0, 10.0), word(50.0, 18.2, 20.1, 12.0)];
        assert_eq!(
            line_box(&words, 0.0, (200, 100)),
            Some(rect(10, 18, 61, 13))
        );
        assert_eq!(line_box(&[], 0.0, (200, 100)), None);
    }

    #[test]
    fn a_tilted_line_is_turned_about_the_picture_centre() {
        // Right of the centre; a clockwise quarter turn puts it below.
        let found = line_box(&[word(140.0, 95.0, 20.0, 10.0)], 90.0, (200, 200)).unwrap();
        let centre = (
            f64::from(found.x) + f64::from(found.width) / 2.0,
            f64::from(found.y) + f64::from(found.height) / 2.0,
        );
        assert!((centre.0 - 100.0).abs() <= 1.0 && (centre.1 - 150.0).abs() <= 1.0);
    }

    #[test]
    fn large_pictures_shrink_to_the_limit() {
        assert_eq!(fitted((1920, 1080), 10_000), (1.0, 1920, 1080));
        assert_eq!(fitted((4000, 1000), 2000), (0.5, 2000, 500));
        assert_eq!(fitted((5000, 1), 2500), (0.5, 2500, 1));
    }

    #[test]
    fn shrinking_averages_and_swaps_red_and_blue() {
        let source = [10, 20, 30, 0, 30, 40, 50, 0];
        let mut target = [0; 8];
        draw(&source, 2, &mut target, 8, (2, 1), 1.0);
        assert_eq!(target, [30, 20, 10, 255, 50, 40, 30, 255]);
        let mut target = [0; 4];
        draw(&source, 2, &mut target, 4, (1, 1), 0.5);
        assert_eq!(target, [40, 30, 20, 255]);
    }

    #[test]
    fn the_picture_is_overwritten_after_use() {
        let mut pixels = vec![7; 64];
        wipe(&mut pixels);
        assert_eq!(pixels, vec![0; 64]);

        let bitmap = Picture::new(4, 2).unwrap();
        bitmap.edit(|bytes, _| bytes.fill(7)).unwrap();
        bitmap.clear().unwrap();
        bitmap
            .edit(|bytes, _| assert!(bytes.iter().all(|byte| *byte == 0)))
            .unwrap();
    }

    #[tokio::test]
    async fn two_readings_never_overlap() {
        static TURN: Semaphore = Semaphore::const_new(1);
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let work = |_| {
            assert_eq!(RUNNING.fetch_add(1, Ordering::SeqCst), 0);
            std::thread::sleep(Duration::from_millis(30));
            RUNNING.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        };
        let (first, second) = tokio::join!(
            bounded(&TURN, Duration::from_secs(5), work),
            bounded(&TURN, Duration::from_secs(5), work)
        );
        assert!(first.is_ok() && second.is_ok());
    }

    #[tokio::test]
    async fn a_slow_reading_is_given_up_but_keeps_its_turn() {
        static TURN: Semaphore = Semaphore::const_new(1);
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let slow = bounded(&TURN, Duration::from_millis(50), move |_| {
            let _ = wait.recv();
            Ok(())
        });
        assert!(slow.await.is_err());
        assert_eq!(TURN.available_permits(), 0);
        release.send(()).unwrap();
        assert!(bounded(&TURN, Duration::from_secs(5), |_| Ok(()))
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn bad_window_ids_are_refused() {
        assert!(recognise("not a window").await.is_err());
        assert!(recognise("0").await.is_err());
    }

    /// Black words on white, drawn in memory: RGBA, 800 by 200.
    fn drawn_words() -> Vec<u8> {
        use windows_sys::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
            PatBlt, SelectObject, TextOutW, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
            WHITENESS,
        };
        let words: Vec<u16> = "Save the document".encode_utf16().collect();
        let face: Vec<u16> = "Arial\0".encode_utf16().collect();
        let mut bits = std::ptr::null_mut();
        // SAFETY: every pointer outlives its call, the header describes the
        // 800 by 200 by 4 bytes that are copied before the bitmap is deleted,
        // and each object is unselected before it is deleted.
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).unwrap(),
                biWidth: 800,
                biHeight: -200,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let canvas = CreateCompatibleDC(std::ptr::null_mut());
            let bitmap = CreateDIBSection(
                canvas,
                &raw const info,
                DIB_RGB_COLORS,
                &raw mut bits,
                std::ptr::null_mut(),
                0,
            );
            assert!(!bits.is_null());
            let font = CreateFontW(48, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, face.as_ptr());
            let old_bitmap = SelectObject(canvas, bitmap);
            let old_font = SelectObject(canvas, font);
            PatBlt(canvas, 0, 0, 800, 200, WHITENESS);
            TextOutW(
                canvas,
                200,
                80,
                words.as_ptr(),
                i32::try_from(words.len()).unwrap(),
            );
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), 800 * 200 * 4).to_vec();
            SelectObject(canvas, old_font);
            SelectObject(canvas, old_bitmap);
            DeleteObject(font);
            DeleteObject(bitmap);
            DeleteDC(canvas);
            pixels
        }
    }

    #[test]
    fn drawn_words_are_read_where_they_are() {
        let Some(engine) = engine().unwrap() else {
            println!("skipped: no recognition language installed");
            return;
        };
        let source = drawn_words();
        let area = rect(-1920, 40, 800, 200);
        for scale in [1.0, 0.5] {
            let size = if scale < 1.0 { (400, 100) } else { (800, 200) };
            let picture = Picture::new(size.0, size.1).unwrap();
            picture
                .edit(|bytes, stride| draw(&source, 800, bytes, stride, size, scale))
                .unwrap();
            let result = run(&engine, &picture, Instant::now() + LIMIT).unwrap();
            let lines = lines_of(&result, size, scale, area).unwrap();
            assert_eq!(lines.len(), 1);
            assert!(lines[0].text.to_lowercase().contains("document"));
            let (left, top, right, bottom) = edges(lines[0].bounds);
            // Drawn from (200, 80) in the picture, 48 pixels tall.
            assert!((-1725..=-1710).contains(&left) && right < -1300);
            assert!((115..140).contains(&top) && (145..=175).contains(&bottom));
        }
    }

    /// Prints only how much was read and how long it took.
    #[tokio::test]
    #[ignore = "reads the front window of this PC"]
    async fn live_reads_text() {
        // SAFETY: no arguments; the handle is only used as a number.
        let front = unsafe { GetForegroundWindow() } as usize;
        let started = Instant::now();
        let count = recognise(&front.to_string()).await.unwrap().len();
        println!("{} lines, {} ms", count, started.elapsed().as_millis());
        assert!(count > 0);
    }
}
