//! Which app a click at a point would go to.
use std::time::Duration;

use hamnava_platform::PlatformError;
use windows_sys::Win32::{
    Foundation::{HWND as RawWindow, POINT},
    UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT},
};

use super::read::{process_of, unavailable};
use crate::windows_list::program_of;

/// Far longer than Windows needs to answer.
const WAIT: Duration = Duration::from_millis(500);

/// Whether the app at the point is the one that was meant, and not Hamnava.
fn goes_to(at: Option<u32>, app: u32, own: u32) -> bool {
    app != 0 && app != own && at == Some(app)
}

/// Whether the app at the point is Hamnava, this process or another one of the
/// same program. Nothing at the point is not.
fn is_own(
    at: Option<u32>,
    own: u32,
    program_of: impl Fn(u32) -> String,
) -> Result<bool, PlatformError> {
    let unknown = || unavailable("the window at that point is not known");
    match at {
        // It closed meanwhile, or Windows did not name its process.
        Some(0) => Err(unknown()),
        Some(at) if at != own => {
            let (there, hamnava) = (program_of(at), program_of(own));
            if there.is_empty() || hamnava.is_empty() {
                return Err(unknown());
            }
            Ok(there.eq_ignore_ascii_case(&hamnava))
        }
        at => Ok(at.is_some()),
    }
}

/// The process of the top-level window that a click here would reach. Measured
/// on Windows 11 with windows of other processes:
/// - A click-through window (`WS_EX_TRANSPARENT` with `WS_EX_LAYERED`, as
///   Hamnava's overlays are) is passed over, as by the click itself. With only
///   one of the two styles a window counts.
/// - A disabled top-level window counts, although it ignores the click.
/// - A hung app is not asked, so the answer still takes about a millisecond.
///   After some seconds Windows may show a window of its own in its place, which
///   then counts as another app.
fn process_at(x: i32, y: i32) -> Option<u32> {
    // SAFETY: no pointers; a window that closes meanwhile gives null or 0.
    let root = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
    (!root.is_null()).then(|| process_of(root))
}

pub(super) async fn takes_click(window_id: &str, x: i32, y: i32) -> Result<bool, PlatformError> {
    let window = window_id
        .parse::<usize>()
        .map_err(|_| unavailable("invalid window identifier"))?;
    look(move || {
        let app = process_of(window as RawWindow);
        if app == 0 {
            return Err(unavailable("the window is gone"));
        }
        Ok(goes_to(process_at(x, y), app, std::process::id()))
    })
    .await
}

pub(super) async fn hamnava_takes_click(x: i32, y: i32) -> Result<bool, PlatformError> {
    look(move || is_own(process_at(x, y), std::process::id(), program_of)).await
}

/// Not on the controls thread, which an app can keep busy.
async fn look(
    ask: impl FnOnce() -> Result<bool, PlatformError> + Send + 'static,
) -> Result<bool, PlatformError> {
    match tokio::time::timeout(WAIT, tokio::task::spawn_blocking(ask)).await {
        Ok(Ok(result)) => result,
        _ => Err(unavailable("Windows did not say where a click would go")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{tests::open_window, WindowsControls};
    use super::*;
    use hamnava_platform::ControlSource;
    use windows_sys::Win32::UI::{
        HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::{
            GetClassNameW, GetSystemMetrics, PostMessageW, SetWindowLongPtrW, SetWindowPos,
            GWL_EXSTYLE, HWND_TOPMOST, SM_CYSCREEN, SWP_NOACTIVATE, WM_CLOSE, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        },
    };

    #[test]
    fn a_click_counts_only_in_the_same_app() {
        let (own, app, other) = (1, 2, 3);
        assert!(goes_to(Some(app), app, own));
        assert!(!goes_to(Some(other), app, own));
        // No window there, or one that closed meanwhile.
        assert!(!goes_to(None, app, own));
        assert!(!goes_to(Some(0), app, own));
    }

    #[test]
    fn hamnavas_own_windows_never_count() {
        assert!(!goes_to(Some(1), 2, 1));
        assert!(!goes_to(Some(1), 1, 1));
    }

    #[test]
    fn hamnavas_windows_are_known_by_process_and_program() {
        let (own, twin, other, nameless) = (1, 2, 3, 4);
        let is_own = |at| {
            is_own(at, own, |process| {
                match process {
                    1 => "hamnava",
                    2 => "Hamnava",
                    3 => "explorer",
                    _ => "",
                }
                .into()
            })
        };
        assert!(is_own(Some(own)).unwrap());
        assert!(is_own(Some(twin)).unwrap(), "a second Hamnava");
        assert!(!is_own(Some(other)).unwrap());
        assert!(!is_own(None).unwrap());
        assert!(is_own(Some(0)).is_err());
        assert!(is_own(Some(nameless)).is_err(), "it could be Hamnava");
    }

    #[test]
    fn a_process_is_named_by_its_program() {
        let exe = std::env::current_exe().unwrap();
        let stem = exe.file_stem().unwrap().to_string_lossy();
        assert_eq!(program_of(std::process::id()), stem);
        assert_eq!(program_of(0), "");
    }

    #[tokio::test]
    async fn a_point_on_no_window_is_not_hamnavas() {
        let source = WindowsControls::new();
        assert!(!source.hamnava_takes_click(-30_000, -30_000).await.unwrap());
    }

    #[tokio::test]
    async fn a_window_that_is_gone_or_odd_is_an_error() {
        let source = WindowsControls::new();
        for id in ["", "abc", "0", "-1"] {
            assert!(source.takes_click(id, 0, 0).await.is_err(), "{id}");
        }
    }

    /// It is made to stay in front: Windows ignores that wish later, when it comes
    /// from a program that is not the one in use.
    const PLAIN: &str = "
[QuietForm]::InFront = $true
$form = New-Object QuietForm
$form.Text = $env:HAMNAVA_TEST_TITLE
$form.ShowInTaskbar = $false
$form.Add_FormClosing({ Start-Sleep 60 })
[Windows.Forms.Application]::Run($form)
";

    /// The lower left of the screen, or `aside` windows to the right of it. On
    /// the other side Windows shows its notifications above everything.
    fn spot(aside: i32) -> (i32, i32) {
        // SAFETY: no pointers.
        let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        (20 + 320 * aside, height - 320)
    }

    /// The kind of window at a point, never its title.
    fn class_at(x: i32, y: i32) -> String {
        let mut class = [0_u16; 64];
        // SAFETY: the API validates the handle; class holds 64 writable units.
        let length = unsafe {
            let root = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
            GetClassNameW(root, class.as_mut_ptr(), 64)
        };
        String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)])
    }

    fn place(window: RawWindow, aside: i32) {
        let (x, y) = spot(aside);
        // SAFETY: a window of a process this test started; no pointers.
        let placed = unsafe { SetWindowPos(window, HWND_TOPMOST, x, y, 300, 200, SWP_NOACTIVATE) };
        assert_ne!(placed, 0);
    }

    fn style(window: RawWindow, style: u32) {
        let style = isize::try_from(style | WS_EX_TOPMOST | WS_EX_NOACTIVATE).unwrap();
        // SAFETY: as above.
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style) };
    }

    #[tokio::test]
    #[ignore = "Opens two small windows of its own, without the focus"]
    async fn live_a_covered_point_does_not_take_the_click() {
        // SAFETY: no pointers; failure means it is set already. The app is per
        // monitor aware too, so points are physical pixels.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let title = format!("Hamnava click test {}", std::process::id());
        let (_below, id) = open_window(PLAIN, &title).await;
        let (_above, cover) = open_window(PLAIN, &format!("{title} cover")).await;
        let window = id.parse::<usize>().unwrap() as RawWindow;
        let cover = cover.parse::<usize>().unwrap() as RawWindow;
        let source = WindowsControls::new();
        let (x, y) = spot(0);
        let (x, y) = (x + 100, y + 100);
        let look = |what: &'static str| {
            let (source, id) = (&source, &id);
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let started = std::time::Instant::now();
                let inside = source.takes_click(id, x, y).await;
                let took = started.elapsed();
                println!("{what}: {inside:?} in {took:?}");
                assert!(took < Duration::from_millis(100));
                inside.unwrap()
            }
        };
        place(cover, 1);
        place(window, 0);
        let open = look("open").await;
        assert!(open, "something else is in front: {}", class_at(x, y));
        place(cover, 0);
        assert!(!look("covered").await);
        style(cover, WS_EX_TRANSPARENT | WS_EX_LAYERED);
        assert!(look("click-through").await);
        style(cover, WS_EX_TRANSPARENT);
        assert!(!look("transparent only").await);
        style(cover, WS_EX_LAYERED);
        assert!(!look("layered only").await);
        style(cover, 0);
        // SAFETY: a window of a process this test started.
        unsafe { EnableWindow(cover, 0) };
        assert!(!look("covered by a disabled window").await);
        // SAFETY: as above.
        unsafe { PostMessageW(cover, WM_CLOSE, 0, 0) };
        assert!(!look("covered by a hung window").await);
        tokio::time::sleep(Duration::from_secs(7)).await;
        assert!(!look("covered by a window hung for long").await);
        place(window, 0);
        place(cover, 1);
        assert!(look("open again").await);
        // SAFETY: as above.
        unsafe { EnableWindow(window, 0) };
        assert!(look("itself disabled").await);
        // SAFETY: as above.
        unsafe { EnableWindow(window, 1) };
        // SAFETY: as above.
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        assert!(look("itself hung").await);
        // A point on no window.
        assert!(!source.takes_click(&id, -30_000, -30_000).await.unwrap());
    }
}
