//! The fixed system commands on Windows: the front window, a settings page, the
//! volume and the media keys.
use crate::{input_safety::Apartment, windows_list::WindowsWindowManager};
use async_trait::async_trait;
use hamnava_platform::{
    ActOutcome, MonitorBounds, PlatformError, SettingsPage, SystemCommand, SystemControl,
    WindowManager,
};
use std::time::Duration;
use windows::Win32::{
    Media::Audio::{
        eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator,
    },
    System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
        Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    },
    UI::{
        Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
            KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
            VK_MEDIA_PREV_TRACK,
        },
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindow, IsZoomed, SetWindowPos,
            ShowWindowAsync, SHOW_WINDOW_CMD, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER,
            SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL,
        },
    },
};

/// The widest invisible window border compensated for, in pixels.
const MAX_BORDER: i32 = 64;
/// How far an edge may be off and still count as placed, in pixels.
const TOLERANCE: i32 = 2;

/// Runs system commands on Windows.
pub struct WindowsSystem;

#[async_trait]
impl SystemControl for WindowsSystem {
    async fn run(
        &self,
        command: SystemCommand,
        window_id: Option<&str>,
    ) -> Result<ActOutcome, PlatformError> {
        if command.needs_window() {
            let window = target_window(window_id).await?;
            return blocking(move || window_command(window as HWND, command)).await;
        }
        blocking(move || match command {
            SystemCommand::OpenSettings(page) => open_settings(page),
            SystemCommand::SetVolume(percent) => {
                let (_apartment, endpoint) = endpoint()?;
                set_volume(&endpoint, f32::from(percent.min(100)) / 100.0)
            }
            SystemCommand::Mute => set_mute(true),
            SystemCommand::Unmute => set_mute(false),
            SystemCommand::PlayPause => press(VK_MEDIA_PLAY_PAUSE),
            SystemCommand::NextTrack => press(VK_MEDIA_NEXT_TRACK),
            SystemCommand::PreviousTrack => press(VK_MEDIA_PREV_TRACK),
            SystemCommand::Minimize
            | SystemCommand::Maximize
            | SystemCommand::Restore
            | SystemCommand::LeftHalf
            | SystemCommand::RightHalf => Err(unavailable("this command needs a window")),
        })
        .await
    }
}

fn unavailable(message: &str) -> PlatformError {
    PlatformError::Unavailable(message.into())
}

async fn blocking(
    work: impl FnOnce() -> Result<ActOutcome, PlatformError> + Send + 'static,
) -> Result<ActOutcome, PlatformError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| unavailable("the system command failed"))?
}

/// Confirmed if reading back proved it, otherwise only sent.
const fn outcome(proved: bool) -> ActOutcome {
    if proved {
        ActOutcome::Confirmed
    } else {
        ActOutcome::Sent
    }
}

/// The process that owns `window`, or 0 if there is no such window.
fn process_of(window: usize) -> u32 {
    let mut process = 0;
    // SAFETY: the API validates the handle; process is writable for this call.
    unsafe { GetWindowThreadProcessId(window as HWND, &raw mut process) };
    process
}

/// Checks that `id` is a listed window of another program.
async fn target_window(id: Option<&str>) -> Result<usize, PlatformError> {
    let window = id
        .ok_or_else(|| unavailable("this command needs a window"))?
        .parse::<usize>()
        .map_err(|_| unavailable("invalid window identifier"))?;
    if process_of(window) == std::process::id() {
        return Err(unavailable("Hamnava's own window cannot be changed"));
    }
    let id = window.to_string();
    if !WindowsWindowManager
        .list()
        .await?
        .iter()
        .any(|listed| listed.id == id)
    {
        return Err(unavailable("window is no longer available"));
    }
    Ok(window)
}

fn window_command(window: HWND, command: SystemCommand) -> Result<ActOutcome, PlatformError> {
    match command {
        SystemCommand::Minimize => {
            show(window, SW_MINIMIZE)?;
            Ok(outcome(settled(|| minimized(window))))
        }
        SystemCommand::Maximize => {
            show(window, SW_MAXIMIZE)?;
            Ok(outcome(settled(|| maximized(window) && !minimized(window))))
        }
        SystemCommand::Restore => restore(window).map(outcome),
        SystemCommand::LeftHalf => place(window, false),
        SystemCommand::RightHalf => place(window, true),
        _ => Err(unavailable("not a window command")),
    }
}

/// Asks for a window state without waiting for the app, which may be hung.
fn show(window: HWND, state: SHOW_WINDOW_CMD) -> Result<(), PlatformError> {
    // SAFETY: the API validates the handle and takes no pointers.
    if unsafe { ShowWindowAsync(window, state) } == 0 {
        return Err(unavailable("Windows declined to change that window"));
    }
    Ok(())
}

fn minimized(window: HWND) -> bool {
    // SAFETY: the API validates the handle and takes no pointers.
    unsafe { IsIconic(window) != 0 }
}

fn maximized(window: HWND) -> bool {
    // SAFETY: the API validates the handle and takes no pointers.
    unsafe { IsZoomed(window) != 0 }
}

/// Waits up to half a second for `check`.
fn settled(check: impl Fn() -> bool) -> bool {
    for _ in 0..50 {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    check()
}

/// Undoes one step, minimized or maximized; true once it is seen to be undone.
fn restore(window: HWND) -> Result<bool, PlatformError> {
    let was_minimized = minimized(window);
    show(window, SW_RESTORE)?;
    Ok(settled(|| {
        // A closed window is neither minimized nor maximized, so ask for it too.
        // SAFETY: the API only looks the handle up.
        (unsafe { IsWindow(window) }) != 0
            && !minimized(window)
            && (was_minimized || !maximized(window))
    }))
}

fn place(window: HWND, right: bool) -> Result<ActOutcome, PlatformError> {
    // Read before restoring: the restored position can be on another monitor.
    let target = half(work_area(window)?, right);
    // A window minimized while maximized comes back maximized: two steps.
    for _ in 0..2 {
        if (minimized(window) || maximized(window)) && !restore(window)? {
            return Err(unavailable(
                "the window did not restore, so it was not moved",
            ));
        }
    }
    // The border is measured while the window may still be animating or on a
    // monitor with another scale, so measure and place a second time if needed.
    for _ in 0..2 {
        let frame = window_rect(window)?;
        let to = outer(target, frame, visible_rect(window).unwrap_or(frame));
        // SAFETY: the API validates the handle; the insert-after handle is unused
        // because of SWP_NOZORDER, and no pointers are passed.
        let moved = unsafe {
            SetWindowPos(
                window,
                std::ptr::null_mut(),
                to.left,
                to.top,
                to.right.saturating_sub(to.left),
                to.bottom.saturating_sub(to.top),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        };
        if moved == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if settled(|| {
            visible_rect(window)
                .or_else(|| window_rect(window).ok())
                .is_some_and(|now| near(now, edges(target), TOLERANCE))
        }) {
            return Ok(ActOutcome::Confirmed);
        }
    }
    // An app may have a minimum size or refuse to be resized.
    Ok(ActOutcome::Sent)
}

/// The left or right half of `work`. The right half takes the odd pixel.
const fn half(work: MonitorBounds, right: bool) -> MonitorBounds {
    let left_width = work.width / 2;
    if right {
        MonitorBounds {
            x: work.x.saturating_add_unsigned(left_width),
            width: work.width - left_width,
            ..work
        }
    } else {
        MonitorBounds {
            width: left_width,
            ..work
        }
    }
}

const fn edges(bounds: MonitorBounds) -> RECT {
    RECT {
        left: bounds.x,
        top: bounds.y,
        right: bounds.x.saturating_add_unsigned(bounds.width),
        bottom: bounds.y.saturating_add_unsigned(bounds.height),
    }
}

/// Where the window must go for its visible part to fill `target`. Windows
/// frames have invisible borders: `window` includes them, `visible` does not.
fn outer(target: MonitorBounds, window: RECT, visible: RECT) -> RECT {
    let border = |outside: i32, inside: i32| inside.saturating_sub(outside).clamp(0, MAX_BORDER);
    let target = edges(target);
    RECT {
        left: target
            .left
            .saturating_sub(border(window.left, visible.left)),
        top: target.top.saturating_sub(border(window.top, visible.top)),
        right: target
            .right
            .saturating_add(border(visible.right, window.right)),
        bottom: target
            .bottom
            .saturating_add(border(visible.bottom, window.bottom)),
    }
}

fn near(a: RECT, b: RECT, tolerance: i32) -> bool {
    [
        (a.left, b.left),
        (a.top, b.top),
        (a.right, b.right),
        (a.bottom, b.bottom),
    ]
    .into_iter()
    .all(|(a, b)| a.abs_diff(b) <= tolerance.unsigned_abs())
}

const EMPTY: RECT = RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
};

fn window_rect(window: HWND) -> Result<RECT, PlatformError> {
    let mut rect = EMPTY;
    // SAFETY: the API validates the handle; rect is writable for this call.
    if unsafe { GetWindowRect(window, &raw mut rect) } == 0 {
        return Err(unavailable("window is no longer available"));
    }
    Ok(rect)
}

/// The window without its invisible borders, if Windows can tell.
fn visible_rect(window: HWND) -> Option<RECT> {
    let mut rect = EMPTY;
    let size = u32::try_from(size_of::<RECT>()).ok()?;
    let attribute = u32::try_from(DWMWA_EXTENDED_FRAME_BOUNDS).ok()?;
    // SAFETY: this attribute writes one RECT; rect is writable and size is its size.
    let result = unsafe { DwmGetWindowAttribute(window, attribute, (&raw mut rect).cast(), size) };
    (result >= 0).then_some(rect)
}

/// The monitor the window is on, without the taskbar.
fn work_area(window: HWND) -> Result<MonitorBounds, PlatformError> {
    let mut info = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>())
            .map_err(|_| unavailable("the screen could not be read"))?,
        rcMonitor: EMPTY,
        rcWork: EMPTY,
        dwFlags: 0,
    };
    // SAFETY: MonitorFromWindow always returns a monitor with this flag; info is
    // writable and its size field is set.
    if unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &raw mut info,
        )
    } == 0
    {
        return Err(unavailable("the screen could not be read"));
    }
    let work = info.rcWork;
    Ok(MonitorBounds {
        x: work.left,
        y: work.top,
        width: work.right.abs_diff(work.left),
        height: work.bottom.abs_diff(work.top),
    })
}

/// The one address each page has. Nothing else can be opened.
const fn settings_address(page: SettingsPage) -> &'static str {
    match page {
        SettingsPage::Display => "ms-settings:display",
        SettingsPage::Sound => "ms-settings:sound",
        SettingsPage::Bluetooth => "ms-settings:bluetooth",
        SettingsPage::Network => "ms-settings:network",
        SettingsPage::Wifi => "ms-settings:network-wifi",
        SettingsPage::Apps => "ms-settings:appsfeatures",
        SettingsPage::Notifications => "ms-settings:notifications",
        SettingsPage::Power => "ms-settings:powersleep",
        SettingsPage::Storage => "ms-settings:storagesense",
        SettingsPage::Personalization => "ms-settings:personalization",
        SettingsPage::Privacy => "ms-settings:privacy",
        SettingsPage::Update => "ms-settings:windowsupdate",
        SettingsPage::DateTime => "ms-settings:dateandtime",
        SettingsPage::Language => "ms-settings:regionlanguage",
        SettingsPage::About => "ms-settings:about",
    }
}

fn open_settings(page: SettingsPage) -> Result<ActOutcome, PlatformError> {
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
    let (verb, address) = (wide("open"), wide(settings_address(page)));
    // SAFETY: verb and address are NUL-terminated and live through this call;
    // other pointer arguments are explicitly optional and null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            address.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(unavailable("Windows couldn't open that settings page"));
    }
    Ok(ActOutcome::Sent)
}

fn sound_error(error: &windows::core::Error) -> PlatformError {
    PlatformError::Unavailable(format!("the sound output cannot be changed: {error}"))
}

/// The default sound output. Keep the apartment until the endpoint is dropped.
fn endpoint() -> Result<(Apartment, IAudioEndpointVolume), PlatformError> {
    // SAFETY: worker-local COM apartment; failure does not construct the guard.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
        .map_err(|error| sound_error(&error))?;
    let apartment = Apartment;
    // SAFETY: system class in the initialized apartment; every interface is owned
    // and dropped on this thread before the apartment guard.
    let endpoint = unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .and_then(|devices| devices.GetDefaultAudioEndpoint(eRender, eConsole))
            .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
    }
    .map_err(|error| sound_error(&error))?;
    Ok((apartment, endpoint))
}

/// Sets the volume, 0.0 to 1.0, and leaves mute as it is.
fn set_volume(endpoint: &IAudioEndpointVolume, level: f32) -> Result<ActOutcome, PlatformError> {
    // SAFETY: live endpoint in this thread's apartment; the event context is optional.
    unsafe { endpoint.SetMasterVolumeLevelScalar(level, std::ptr::null()) }
        .map_err(|error| sound_error(&error))?;
    // SAFETY: as above; read-only.
    let now = unsafe { endpoint.GetMasterVolumeLevelScalar() };
    Ok(outcome(now.is_ok_and(|now| same_volume(now, level))))
}

/// Whether two levels are within one percent, with room for float rounding.
fn same_volume(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.0101
}

fn set_mute(mute: bool) -> Result<ActOutcome, PlatformError> {
    let (_apartment, endpoint) = endpoint()?;
    // SAFETY: live endpoint in this thread's apartment; the event context is optional.
    unsafe { endpoint.SetMute(mute, std::ptr::null()) }.map_err(|error| sound_error(&error))?;
    // SAFETY: as above; read-only.
    let now = unsafe { endpoint.GetMute() };
    Ok(outcome(now.is_ok_and(|now| now.as_bool() == mute)))
}

/// One key going down and up.
fn key_tap(key: VIRTUAL_KEY) -> [INPUT; 2] {
    [0, KEYEVENTF_KEYUP].map(|up| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: 0,
                dwFlags: KEYEVENTF_EXTENDEDKEY | up,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    })
}

fn press(key: VIRTUAL_KEY) -> Result<ActOutcome, PlatformError> {
    let tap = key_tap(key);
    let size =
        i32::try_from(size_of::<INPUT>()).map_err(|_| unavailable("the media key failed"))?;
    // SAFETY: tap holds exactly two initialized keyboard events.
    let sent = unsafe { SendInput(2, tap.as_ptr(), size) };
    if sent == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if let (1, [_, release]) = (sent, &tap) {
        // SAFETY: one initialized key-up event; never leave the key held down.
        unsafe { SendInput(1, release, size) };
    }
    Ok(ActOutcome::Sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::{
        HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        WindowsAndMessaging::{CreateWindowExW, DestroyWindow},
    };

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn every_settings_page_has_a_fixed_address() {
        let expected = [
            ("display", "ms-settings:display"),
            ("sound", "ms-settings:sound"),
            ("bluetooth", "ms-settings:bluetooth"),
            ("network", "ms-settings:network"),
            ("wifi", "ms-settings:network-wifi"),
            ("apps", "ms-settings:appsfeatures"),
            ("notifications", "ms-settings:notifications"),
            ("power", "ms-settings:powersleep"),
            ("storage", "ms-settings:storagesense"),
            ("personalization", "ms-settings:personalization"),
            ("privacy", "ms-settings:privacy"),
            ("update", "ms-settings:windowsupdate"),
            ("date_time", "ms-settings:dateandtime"),
            ("language", "ms-settings:regionlanguage"),
            ("about", "ms-settings:about"),
        ];
        assert_eq!(
            SettingsPage::ALL.map(|(name, page)| (name, settings_address(page))),
            expected
        );
    }

    #[test]
    fn a_half_fills_the_work_area_side() {
        let area = |x, y, width, height| MonitorBounds {
            x,
            y,
            width,
            height,
        };
        for (work, left, right) in [
            (
                area(0, 0, 1920, 1040),
                area(0, 0, 960, 1040),
                area(960, 0, 960, 1040),
            ),
            // Odd width: the halves meet and together cover the area.
            (
                area(0, 40, 1367, 728),
                area(0, 40, 683, 728),
                area(683, 40, 684, 728),
            ),
            // A monitor left of the primary one.
            (
                area(-2561, -200, 2561, 1400),
                area(-2561, -200, 1280, 1400),
                area(-1281, -200, 1281, 1400),
            ),
        ] {
            assert_eq!(half(work, false), left);
            assert_eq!(half(work, true), right);
        }
    }

    #[test]
    fn invisible_borders_are_added_around_the_target() {
        let target = MonitorBounds {
            x: -1281,
            y: 0,
            width: 1281,
            height: 1040,
        };
        let window = rect(100, 100, 900, 700);
        let visible = rect(107, 100, 893, 693);
        assert!(near(
            outer(target, window, visible),
            rect(-1288, 0, 7, 1047),
            0
        ));
        // A stale or nonsense frame never moves the window far away.
        assert!(near(
            outer(target, window, rect(5000, -5000, 5800, 0)),
            edges(target),
            MAX_BORDER
        ));
    }

    #[test]
    fn a_rectangle_is_near_only_when_every_edge_is() {
        let target = rect(0, 0, 100, 100);
        assert!(near(rect(2, -2, 102, 98), target, 2));
        assert!(!near(rect(0, 0, 100, 103), target, 2));
        assert!(!near(
            rect(i32::MIN, 0, 100, 100),
            rect(i32::MAX, 0, 100, 100),
            2
        ));
    }

    #[test]
    fn volume_is_confirmed_within_one_percent() {
        assert!(same_volume(0.30, 0.30));
        assert!(same_volume(0.295, 0.30));
        assert!(!same_volume(0.32, 0.30));
    }

    #[test]
    fn media_keys_are_one_tap() {
        let tap = key_tap(VK_MEDIA_NEXT_TRACK);
        // SAFETY: key_tap builds keyboard events, so ki is the initialised field.
        let keys = tap.map(|event| unsafe { event.Anonymous.ki });
        assert!(keys.iter().all(|key| key.wVk == VK_MEDIA_NEXT_TRACK));
        assert_eq!(
            keys.map(|key| key.dwFlags & KEYEVENTF_KEYUP),
            [0, KEYEVENTF_KEYUP]
        );
    }

    #[tokio::test]
    async fn a_window_command_needs_a_listed_window() {
        for id in [None, Some(""), Some("notepad"), Some("-1"), Some("1")] {
            for command in [
                SystemCommand::Minimize,
                SystemCommand::Maximize,
                SystemCommand::Restore,
                SystemCommand::LeftHalf,
                SystemCommand::RightHalf,
            ] {
                assert!(
                    WindowsSystem.run(command, id).await.is_err(),
                    "{command:?} {id:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn hamnavas_own_window_is_refused() {
        let class: Vec<u16> = "STATIC".encode_utf16().chain(Some(0)).collect();
        // SAFETY: class is NUL-terminated and a system class; all other pointers are
        // optional. The hidden window is destroyed below on this same thread.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!window.is_null());
        let result = WindowsSystem
            .run(
                SystemCommand::Minimize,
                Some(&(window as usize).to_string()),
            )
            .await;
        // SAFETY: created above on this thread and destroyed once.
        unsafe { DestroyWindow(window) };
        assert!(result.unwrap_err().to_string().contains("Hamnava"));
    }

    #[test]
    #[ignore = "needs a sound device; sets the volume to the value it already has"]
    fn live_volume_reads_back() {
        let (_apartment, endpoint) = endpoint().unwrap();
        // SAFETY: live endpoint interface in this thread's apartment; read-only.
        let (before, muted) = unsafe {
            (
                endpoint.GetMasterVolumeLevelScalar().unwrap(),
                endpoint.GetMute().unwrap(),
            )
        };
        assert_eq!(
            set_volume(&endpoint, before).unwrap(),
            ActOutcome::Confirmed
        );
        // SAFETY: as above.
        assert_eq!(unsafe { endpoint.GetMute() }.unwrap(), muted);
    }

    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[tokio::test]
    #[ignore = "opens its own window for a few seconds and moves only that one"]
    async fn live_window_commands_are_confirmed() {
        // The app is per-monitor aware; a test binary is not.
        // SAFETY: no pointers to owned memory; failure means it is already set.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let child = Child(
            std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-Command",
                    "Add-Type -AssemblyName System.Windows.Forms; \
                     $f = New-Object System.Windows.Forms.Form; \
                     $f.Text = 'Hamnava test window'; [void]$f.ShowDialog()",
                ])
                .spawn()
                .unwrap(),
        );
        let mut id = None;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            id = WindowsWindowManager
                .list()
                .await
                .unwrap()
                .into_iter()
                .find(|window| {
                    window.title == "Hamnava test window"
                        && process_of(window.id.parse().unwrap()) == child.0.id()
                })
                .map(|window| window.id);
            if id.is_some() {
                break;
            }
        }
        let id = id.expect("the test window opened");
        for command in [
            SystemCommand::LeftHalf,
            SystemCommand::Maximize,
            // From maximized, and then from minimized-while-maximized.
            SystemCommand::RightHalf,
            SystemCommand::Maximize,
            SystemCommand::Minimize,
            SystemCommand::LeftHalf,
            SystemCommand::Minimize,
            SystemCommand::Restore,
        ] {
            assert_eq!(
                WindowsSystem.run(command, Some(&id)).await.unwrap(),
                ActOutcome::Confirmed,
                "{command:?}"
            );
        }
    }
}
