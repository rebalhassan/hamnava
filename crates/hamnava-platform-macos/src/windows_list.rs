//! Lists, focuses and inspects other apps' windows.
//!
//! A window id is `"<pid>:<window number>"`. Window numbers come from
//! `CoreGraphics` and focus comes from Accessibility, and no public API links
//! the two. [`identify`] links them by frame, then by title when frames tie;
//! when that leaves any doubt the window has no id, so nothing is raised or
//! typed into on a guess.
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXFocusedWindowAttribute, kAXFrontmostAttribute, kAXMainAttribute, kAXTitleAttribute,
    kAXWindowsAttribute,
};
use async_trait::async_trait;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::geometry::CGRect;
use core_graphics::window::{
    copy_window_info, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer,
    kCGWindowListExcludeDesktopElements, kCGWindowListOptionAll, kCGWindowListOptionOnScreenOnly,
    kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID, CGWindowListOption,
};
use hamnava_platform::{
    InputSafetySnapshot, MonitorBounds, PlatformError, WindowManager, WindowSummary,
};

use crate::ax::{frontmost, is_own, items, require_permission, within, Element};
use crate::frame::Frame;

/// Window control through `CoreGraphics` and Accessibility.
#[derive(Debug, Default)]
pub struct MacWindowManager;

/// Another app's ordinary window, as `CoreGraphics` reports it.
#[derive(Debug, Clone)]
pub struct Window {
    /// 0 is the normal one; menus and overlays are above it.
    pub layer: i32,
    pub pid: i32,
    pub number: u32,
    pub app: String,
    /// Empty without the Screen Recording permission.
    pub title: String,
    pub frame: Frame,
}

impl Window {
    /// The id callers see, the same in `list` and `foreground`.
    pub fn id(&self) -> String {
        format!("{}:{}", self.pid, self.number)
    }
}

fn unavailable(message: &str) -> PlatformError {
    PlatformError::Unavailable(message.into())
}

/// Process id and window number.
pub fn parse_id(id: &str) -> Option<(i32, u32)> {
    let (pid, number) = id.split_once(':')?;
    let pid = pid.parse().ok().filter(|pid| *pid > 0)?;
    Some((pid, number.parse().ok()?))
}

/// Visible windows on the normal layer, front to back, without our own.
pub fn on_screen() -> Result<Vec<Window>, PlatformError> {
    let mut windows = all_on_screen()?;
    windows.retain(|window| window.layer == 0 && !is_own(window.pid));
    Ok(windows)
}

/// Every visible window, front to back: menus, overlays and our own too.
pub fn all_on_screen() -> Result<Vec<Window>, PlatformError> {
    windows_with(kCGWindowListOptionOnScreenOnly)
}

/// Every window there is, minimized ones and those of other Spaces too.
pub fn all_anywhere() -> Result<Vec<Window>, PlatformError> {
    windows_with(kCGWindowListOptionAll)
}

fn windows_with(options: CGWindowListOption) -> Result<Vec<Window>, PlatformError> {
    let list = copy_window_info(
        options | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    )
    .ok_or_else(|| unavailable("macOS couldn't list the windows"))?;
    Ok(items(&list)
        .iter()
        .filter_map(|item| window(&item.downcast::<CFDictionary>()?))
        .collect())
}

fn window(info: &CFDictionary) -> Option<Window> {
    // SAFETY: constant strings the framework owns for the whole process.
    let (layer, alpha, pid, number, app, title, bounds) = unsafe {
        (
            kCGWindowLayer,
            kCGWindowAlpha,
            kCGWindowOwnerPID,
            kCGWindowNumber,
            kCGWindowOwnerName,
            kCGWindowName,
            kCGWindowBounds,
        )
    };
    let number_of = |key| field(info, key)?.downcast::<CFNumber>();
    let text_of = |key| Some(field(info, key)?.downcast::<CFString>()?.to_string());
    let invisible = number_of(alpha)
        .and_then(|alpha| alpha.to_f64())
        .is_some_and(|alpha| alpha <= 0.0);
    if invisible {
        return None;
    }
    let pid = number_of(pid)?.to_i32()?;
    let rect = CGRect::from_dict_representation(&field(info, bounds)?.downcast()?)?;
    Some(Window {
        layer: number_of(layer)?.to_i32()?,
        pid,
        number: u32::try_from(number_of(number)?.to_i64()?).ok()?,
        app: text_of(app).filter(|app| !app.is_empty())?,
        title: text_of(title).unwrap_or_default(),
        frame: Frame {
            x: rect.origin.x,
            y: rect.origin.y,
            w: rect.size.width,
            h: rect.size.height,
        },
    })
}

fn field(info: &CFDictionary, key: CFStringRef) -> Option<CFType> {
    let value = *info.find(key.cast::<std::ffi::c_void>())?;
    if value.is_null() {
        return None;
    }
    // SAFETY: window dictionaries hold live CF objects; the get rule retains it.
    Some(unsafe { CFType::wrap_under_get_rule(value) })
}

/// The one listed window of `pid` that is the Accessibility window with this
/// frame and title, or `None` when none or several could be.
fn identify<'list>(
    windows: &'list [Window],
    pid: i32,
    frame: &Frame,
    title: Option<&str>,
) -> Option<&'list Window> {
    let near = |a: f64, b: f64| (a - b).abs() <= 1.0;
    let same: Vec<_> = windows
        .iter()
        .filter(|window| {
            let other = &window.frame;
            window.pid == pid
                && near(other.x, frame.x)
                && near(other.y, frame.y)
                && near(other.w, frame.w)
                && near(other.h, frame.h)
        })
        .collect();
    if let [only] = same.as_slice() {
        return Some(only);
    }
    let title = title.filter(|title| !title.is_empty())?;
    let mut titled = same.into_iter().filter(|window| window.title == title);
    let only = titled.next()?;
    titled.next().is_none().then_some(only)
}

/// The listed window behind an Accessibility window of `pid`.
pub fn listed<'list>(
    windows: &'list [Window],
    pid: i32,
    window: &Element,
) -> Result<Option<&'list Window>, PlatformError> {
    let Some(frame) = window.frame()? else {
        return Ok(None);
    };
    let title = window.text(kAXTitleAttribute)?;
    Ok(identify(windows, pid, &frame, title.as_deref()))
}

fn foreground_id(deadline: Instant) -> Result<Option<String>, PlatformError> {
    let Some((pid, app)) = frontmost(deadline)? else {
        return Ok(None);
    };
    focused_id(pid, &app)
}

/// The id of the window that an app works on now: a sheet or a panel in front of
/// its main window, or that one.
pub fn focused_id(pid: i32, app: &Element) -> Result<Option<String>, PlatformError> {
    let Some(window) = app.element(kAXFocusedWindowAttribute)? else {
        return Ok(None);
    };
    Ok(listed(&on_screen()?, pid, &window)?.map(Window::id))
}

/// The Accessibility window behind a listed window of `pid`.
///
/// An open Save panel is a sheet that the app does not list, but names as its
/// focused window, and it is matched by its frame like any window (question 5 of
/// `docs/notes/mac-live-checks.md`).
pub fn ax_window(
    windows: &[Window],
    pid: i32,
    number: u32,
    deadline: Instant,
) -> Result<Element, PlatformError> {
    let app = Element::application(pid, deadline)?;
    let is_it = |window: &Element| {
        Ok::<_, PlatformError>(
            listed(windows, pid, window)?.is_some_and(|found| found.number == number),
        )
    };
    let mut matches = Vec::new();
    for window in app.elements(kAXWindowsAttribute)? {
        if is_it(&window)? {
            matches.push(window);
        }
    }
    if matches.is_empty() {
        if let Some(window) = app.element(kAXFocusedWindowAttribute)? {
            if is_it(&window)? {
                matches.push(window);
            }
        }
    }
    match matches.pop() {
        Some(only) if matches.is_empty() => Ok(only),
        None => Err(unavailable("the window is gone or minimized")),
        Some(_) => Err(unavailable("that window can't be told apart from another")),
    }
}

fn focus_window(pid: i32, number: u32, deadline: Instant) -> Result<(), PlatformError> {
    let windows = on_screen()?;
    let target = windows
        .iter()
        .find(|window| window.pid == pid && window.number == number)
        .ok_or_else(|| unavailable("window is no longer available"))?;
    let id = target.id();
    let in_front = || matches!(foreground_id(deadline), Ok(Some(now)) if now == id);
    if in_front() {
        return Ok(());
    }
    let app = Element::application(pid, deadline)?;
    let window = ax_window(&windows, pid, number, deadline)?;
    // Apps may refuse any one of these and still end up in front, so the check
    // below decides, not their results.
    let _ = window.set_true(kAXMainAttribute);
    let _ = app.set_true(kAXFrontmostAttribute);
    let _ = window.raise();
    while Instant::now() < deadline {
        if in_front() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(unavailable("macOS did not focus the target window"))
}

/// Runs blocking window calls off the async threads.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, PlatformError> + Send + 'static,
) -> Result<T, PlatformError> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|_| unavailable("window worker failed"))?
}

#[async_trait]
impl WindowManager for MacWindowManager {
    async fn input_safety(&self) -> Result<InputSafetySnapshot, PlatformError> {
        crate::input_safety::snapshot().await
    }
    async fn find_element(
        &self,
        description: &str,
    ) -> Result<Option<MonitorBounds>, PlatformError> {
        crate::elements::find_element(description).await
    }
    async fn element_at(&self, x: i32, y: i32) -> Result<Option<MonitorBounds>, PlatformError> {
        crate::elements::element_at(x, y).await
    }
    async fn foreground(&self) -> Result<Option<String>, PlatformError> {
        require_permission()?;
        blocking(|| foreground_id(within(Duration::from_millis(500)))).await
    }
    async fn list(&self) -> Result<Vec<WindowSummary>, PlatformError> {
        blocking(|| {
            Ok(on_screen()?
                .into_iter()
                .map(|window| WindowSummary {
                    id: window.id(),
                    title: window.title,
                    app: window.app,
                })
                .collect())
        })
        .await
    }
    async fn focus(&self, id: &str) -> Result<(), PlatformError> {
        let (pid, number) = parse_id(id).ok_or_else(|| unavailable("invalid window identifier"))?;
        require_permission()?;
        blocking(move || focus_window(pid, number, within(Duration::from_secs(2)))).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_platform::InputSensitivity;

    fn at(number: u32, x: f64, title: &str) -> Window {
        Window {
            layer: 0,
            pid: 7,
            number,
            app: "App".into(),
            title: title.into(),
            frame: Frame {
                x,
                y: 0.0,
                w: 100.0,
                h: 50.0,
            },
        }
    }

    #[test]
    fn a_window_is_identified_by_frame_then_title_and_never_guessed() {
        let number = |windows: &[Window], pid, x, title| {
            identify(windows, pid, &at(0, x, "").frame, title).map(|window| window.number)
        };
        let apart = [at(1, 0.0, ""), at(2, 30.0, "")];
        assert_eq!(number(&apart, 7, 30.5, Some("anything")), Some(2));
        assert_eq!(number(&apart, 7, 60.0, None), None);
        assert_eq!(number(&apart, 8, 0.0, None), None); // another app's window
        let stacked = [at(1, 0.0, "One"), at(2, 0.0, "Two")];
        assert_eq!(number(&stacked, 7, 0.0, Some("Two")), Some(2));
        assert_eq!(number(&stacked, 7, 0.0, Some("Three")), None);
        assert_eq!(number(&stacked, 7, 0.0, None), None);
        let twins = [at(1, 0.0, "Same"), at(2, 0.0, "Same")];
        assert_eq!(number(&twins, 7, 0.0, Some("Same")), None);
        let untitled = [at(1, 0.0, ""), at(2, 0.0, "")]; // no Screen Recording
        assert_eq!(number(&untitled, 7, 0.0, Some("")), None);
    }

    #[test]
    fn listed_ids_parse_back() {
        assert_eq!(parse_id(&at(42, 0.0, "").id()), Some((7, 42)));
    }

    #[tokio::test]
    async fn focusing_a_malformed_id_is_an_error_value() {
        for id in ["", "abc", "12", "12:x", "-1:5", "0:5", "1:2:3", "1:-2"] {
            assert_eq!(parse_id(id), None, "{id}");
            assert!(MacWindowManager.focus(id).await.is_err());
        }
    }

    #[tokio::test]
    #[ignore = "live: needs Accessibility and Screen Recording, with Finder open"]
    async fn live_lists_windows_and_reads_focus() {
        let windows = MacWindowManager.list().await.unwrap();
        assert!(windows.iter().any(|w| w.app == "Finder"));
        let snapshot = MacWindowManager.input_safety().await.unwrap();
        assert_ne!(snapshot.sensitivity, InputSensitivity::Unsupported);
    }

    #[tokio::test]
    #[ignore = "live: brings a Finder window to the front; needs Accessibility and Screen Recording"]
    async fn live_focus_brings_finder_forward() {
        let windows = MacWindowManager.list().await.unwrap();
        let finder = windows.iter().find(|w| w.app == "Finder").unwrap();
        MacWindowManager.focus(&finder.id).await.unwrap();
        let now = MacWindowManager.foreground().await.unwrap();
        assert_eq!(now.as_deref(), Some(finder.id.as_str()));
    }
}
