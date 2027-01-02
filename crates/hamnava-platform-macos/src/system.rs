//! Runs the fixed system commands.
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

use hamnava_platform::worker::Failure;
use hamnava_platform::{ActOutcome, PlatformError, SettingsPage, SystemCommand};

use crate::frame::Frame;
use crate::undone::unknown;

/// The address of a settings page, for `open`. A Mac has no page for apps.
///
/// Apple does not document these. The live test
/// `live_opens_each_settings_page` is the check.
const fn settings_url(page: SettingsPage) -> Option<&'static str> {
    Some(match page {
        SettingsPage::Display => "x-apple.systempreferences:com.apple.Displays-Settings.extension",
        SettingsPage::Sound => "x-apple.systempreferences:com.apple.Sound-Settings.extension",
        SettingsPage::Bluetooth => "x-apple.systempreferences:com.apple.BluetoothSettings",
        SettingsPage::Network => "x-apple.systempreferences:com.apple.Network-Settings.extension",
        SettingsPage::Wifi => "x-apple.systempreferences:com.apple.wifi-settings-extension",
        SettingsPage::Apps => return None,
        SettingsPage::Notifications => {
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
        }
        SettingsPage::Power => "x-apple.systempreferences:com.apple.Battery-Settings.extension",
        SettingsPage::Storage => "x-apple.systempreferences:com.apple.settings.Storage",
        SettingsPage::Personalization => {
            "x-apple.systempreferences:com.apple.Appearance-Settings.extension"
        }
        SettingsPage::Privacy => {
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension"
        }
        SettingsPage::Update => {
            "x-apple.systempreferences:com.apple.Software-Update-Settings.extension"
        }
        SettingsPage::DateTime => {
            "x-apple.systempreferences:com.apple.Date-Time-Settings.extension"
        }
        SettingsPage::Language => {
            "x-apple.systempreferences:com.apple.Localization-Settings.extension"
        }
        SettingsPage::About => "x-apple.systempreferences:com.apple.SystemProfiler.AboutExtension",
    })
}

/// The left or right half of `work`, in whole points. The right half takes the
/// odd one.
fn half(work: Frame, right: bool) -> Frame {
    let left = (work.w / 2.0).floor();
    if right {
        Frame {
            x: work.x + left,
            w: work.w - left,
            ..work
        }
    } else {
        Frame { w: left, ..work }
    }
}

/// `AppKit` counts up from the bottom of the main display, Accessibility down
/// from its top. Turns either into the other.
fn flip(rect: Frame, main_height: f64) -> Frame {
    Frame {
        y: main_height - rect.y - rect.h,
        ..rect
    }
}

/// A display, and the part of it that menu bar and Dock leave free.
#[derive(Debug, Clone, Copy)]
struct Screen {
    full: Frame,
    visible: Frame,
}

/// The free area of the screen that shows most of the window.
fn visible_area(screens: &[Screen], window: Frame) -> Option<Frame> {
    let shown = |screen: &Screen| {
        let part = screen.full.intersect(&window);
        if part.has_area() {
            part.w * part.h
        } else {
            0.0
        }
    };
    screens
        .iter()
        .max_by(|a, b| shown(a).total_cmp(&shown(b)))
        .filter(|screen| shown(screen) > 0.0)
        .map(|screen| screen.visible)
}

/// Whether the window ended where it should, rounding aside.
fn near(now: Frame, wanted: Frame) -> bool {
    [
        (now.x, wanted.x),
        (now.y, wanted.y),
        (now.w, wanted.w),
        (now.h, wanted.h),
    ]
    .iter()
    .all(|(now, wanted)| (now - wanted).abs() <= 2.0)
}

/// A window and the frame it had before the last maximize or half.
type Saved = Option<(String, Frame)>;

fn saved_for(saved: &Saved, window_id: &str) -> Option<Frame> {
    saved
        .as_ref()
        .filter(|(id, _)| id == window_id)
        .map(|(_, frame)| *frame)
}

/// What to keep after a command for a window that was at `before`. A frame is
/// given up only for a move that worked, or once the window is back in it.
fn next_saved(
    saved: Saved,
    window_id: &str,
    before: Frame,
    command: SystemCommand,
    worked: bool,
) -> Saved {
    if !worked {
        saved
    } else if command == SystemCommand::Restore {
        None
    } else {
        Some((window_id.to_owned(), before))
    }
}

/// Waits for a program to end. One that takes longer than `limit` is stopped,
/// and `None` then says that it may have done its work or not.
fn wait_for(child: &mut Child, limit: Duration) -> std::io::Result<Option<ExitStatus>> {
    const TICK: Duration = Duration::from_millis(20);
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        std::thread::sleep(TICK);
    }
    child.kill()?;
    // Takes its entry off the list of programs, but never waits for that.
    std::thread::sleep(TICK);
    let _ = child.try_wait();
    Ok(None)
}

/// Confirmed when reading back proved it, otherwise only sent.
const fn outcome(proved: bool) -> ActOutcome {
    if proved {
        ActOutcome::Confirmed
    } else {
        ActOutcome::Sent
    }
}

/// What an error says that Core Audio gave for a change. Only with two codes it is
/// certain that nothing was done: the output has no such property, or it cannot be
/// changed.
pub fn sound_error(status: i32) -> PlatformError {
    const UNKNOWN_PROPERTY: i32 = i32::from_be_bytes(*b"who?");
    const UNSUPPORTED: i32 = i32::from_be_bytes(*b"unop");
    let why = format!("macOS could not change the sound (error {status})");
    if matches!(status, UNKNOWN_PROPERTY | UNSUPPORTED) {
        PlatformError::Unavailable(why)
    } else {
        unknown(&why)
    }
}

/// A change that was under way when the wait ended may have been made.
fn sound_result(result: Result<bool, Failure>) -> Result<ActOutcome, PlatformError> {
    match result {
        Ok(proved) => Ok(outcome(proved)),
        Err(Failure::Refused(error)) => Err(error),
        Err(Failure::TimedOut) => Err(PlatformError::Unavailable(
            "the sound output did not answer in time; nothing was done".into(),
        )),
        Err(Failure::Unfinished) => Ok(ActOutcome::Sent),
    }
}

/// The media keys of `ev_keymap.h`: play, next and previous.
const PLAY: u8 = 16;
const NEXT: u8 = 17;
const PREVIOUS: u8 = 18;

/// How the system event of a media key carries the key and its direction. Long
/// used by many apps, but not documented by Apple.
const fn media_data(key: u8, down: bool) -> isize {
    let state = if down { 0x0A } else { 0x0B };
    (key as isize) << 16 | state << 8
}

/// A volume in percent, as macOS counts it.
fn level(percent: u8) -> f32 {
    f32::from(percent.min(100)) / 100.0
}

/// Whether macOS may get this as a volume. Not a number is not.
pub fn is_level(level: f32) -> bool {
    (0.0..=1.0).contains(&level)
}

#[cfg(target_os = "macos")]
pub use native::MacSystem;

#[cfg(target_os = "macos")]
mod native {
    use std::process::Command;
    use std::sync::{LazyLock, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use async_trait::async_trait;
    use hamnava_platform::worker::{Caller, Worker};
    use hamnava_platform::{ActOutcome, PlatformError, SettingsPage, SystemCommand, SystemControl};
    use objc2::rc::autoreleasepool;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSScreen};
    use objc2_core_graphics::{CGEvent, CGEventTapLocation};
    use objc2_foundation::{NSPoint, NSRect};

    use super::{
        flip, half, level, media_data, near, next_saved, saved_for, settings_url, sound_result,
        visible_area, wait_for, Saved, Screen, NEXT, PLAY, PREVIOUS,
    };
    use crate::ax::{frame, require_permission, within, Attribute, Element};
    use crate::controls::open_window;
    use crate::frame::Frame;
    use crate::main_thread;
    use crate::session::require_session;
    use crate::undone::{none_done, sent, unknown, Undone};
    use crate::volume;
    use crate::windows_list::{ax_window, on_screen, Window};

    /// The longest one window command may take.
    const WINDOW_TIME: Duration = Duration::from_secs(3);
    /// The longest one call may wait for the app.
    const CALL_TIME: Duration = Duration::from_secs(1);
    /// How long to look for the result. Some apps animate.
    const SETTLE_TIME: Duration = Duration::from_millis(600);

    /// The longest `open` may take.
    const OPEN_TIME: Duration = Duration::from_secs(5);
    /// The longest a change of the sound may take.
    const SOUND_TIME: Duration = Duration::from_secs(3);

    /// Core Audio has no time limit of its own, so it gets one thread, and while
    /// that is stuck every further change is refused.
    static SOUND: LazyLock<Worker<()>> = LazyLock::new(|| Worker::new("sound commands"));

    /// The frame to go back to, of the last window only. A minimized window is
    /// not brought back here: by then another window is in front.
    static SAVED: Mutex<Saved> = Mutex::new(None);

    fn unavailable(reason: &str) -> PlatformError {
        PlatformError::Unavailable(reason.into())
    }

    /// Window commands, settings pages, sound and media keys.
    #[derive(Debug, Default)]
    pub struct MacSystem;

    #[async_trait]
    impl SystemControl for MacSystem {
        async fn run(
            &self,
            command: SystemCommand,
            window_id: Option<&str>,
        ) -> Result<ActOutcome, PlatformError> {
            match command {
                SystemCommand::SetVolume(percent) => {
                    return sound(move |caller| {
                        volume::set(level(percent), || caller.begin_action())
                    })
                    .await;
                }
                SystemCommand::Mute | SystemCommand::Unmute => {
                    let on = command == SystemCommand::Mute;
                    return sound(move |caller| volume::mute(on, || caller.begin_action())).await;
                }
                _ => {}
            }
            let window_id = window_id.map(str::to_owned);
            tokio::task::spawn_blocking(move || {
                // This thread has no pool of its own to empty.
                autoreleasepool(|_| run(command, window_id.as_deref()))
            })
            .await
            // It ended in the middle of its work.
            .map_err(|_| unknown("the system command failed"))?
        }
    }

    async fn sound(
        change: impl FnOnce(&Caller) -> Result<bool, PlatformError> + Send + 'static,
    ) -> Result<ActOutcome, PlatformError> {
        sound_result(
            SOUND
                .run(SOUND_TIME, move |(), caller| {
                    require_session()?;
                    change(caller)
                })
                .await,
        )
    }

    fn run(command: SystemCommand, window_id: Option<&str>) -> Result<ActOutcome, PlatformError> {
        require_session()?;
        match command {
            SystemCommand::OpenSettings(page) => open_settings(page),
            SystemCommand::SetVolume(_) | SystemCommand::Mute | SystemCommand::Unmute => {
                Err(unavailable("the sound has a thread of its own"))
            }
            SystemCommand::PlayPause => press(PLAY),
            SystemCommand::NextTrack => press(NEXT),
            SystemCommand::PreviousTrack => press(PREVIOUS),
            SystemCommand::Minimize
            | SystemCommand::Maximize
            | SystemCommand::Restore
            | SystemCommand::LeftHalf
            | SystemCommand::RightHalf => {
                let id = window_id.ok_or_else(|| unavailable("this command needs a window"))?;
                window_command(command, id)
            }
        }
    }

    fn open_settings(page: SettingsPage) -> Result<ActOutcome, PlatformError> {
        let mut open = Command::new("/usr/bin/open")
            .arg(settings_url(page).unwrap_or("/Applications"))
            .spawn()?;
        match wait_for(&mut open, OPEN_TIME)? {
            Some(status) if !status.success() => Err(unavailable("macOS could not open that page")),
            // Without an answer the page may still have opened.
            _ => Ok(ActOutcome::Sent),
        }
    }

    fn press(key: u8) -> Result<ActOutcome, PlatformError> {
        require_permission()?;
        let event = |down| {
            let data = media_data(key, down);
            // The second half of the data is the same as the event's flags.
            let flags = NSEventModifierFlags(data.unsigned_abs() & 0xFF00);
            NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                NSEventType::SystemDefined,
                NSPoint::new(0.0, 0.0),
                flags,
                0.0,
                0,
                None,
                8, // the subtype of these keys
                data,
                -1,
            )
            .and_then(|event| event.CGEvent())
            .ok_or_else(|| unavailable("macOS did not make the key event"))
        };
        // Both before the first is posted, so that no key can stay down.
        let (down, up) = (event(true)?, event(false)?);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
        Ok(ActOutcome::Sent)
    }

    fn window_command(command: SystemCommand, id: &str) -> Result<ActOutcome, PlatformError> {
        require_permission()?;
        let Window { pid, number, .. } = open_window(id)?;
        let window = ax_window(&on_screen()?, pid, number, within(WINDOW_TIME))?
            .until(within(WINDOW_TIME), CALL_TIME)?;
        if command == SystemCommand::Minimize {
            return minimize(&window);
        }
        let now = frame_of(&window).ok_or_else(|| unavailable("the window has no place"))?;
        if command == SystemCommand::Restore {
            let saved = SAVED.lock().unwrap_or_else(PoisonError::into_inner).clone();
            let Some(before) = saved_for(&saved, id) else {
                return Ok(ActOutcome::Unsupported);
            };
            return place_and_keep(&window, id, command, now, before);
        }
        let work = visible_area(&screens()?, now)
            .ok_or_else(|| unavailable("the window is on no screen"))?;
        let wanted = match command {
            SystemCommand::LeftHalf => half(work, false),
            SystemCommand::RightHalf => half(work, true),
            _ => work,
        };
        if near(now, wanted) {
            // Keep the frame from before: this one is not worth going back to.
            return Ok(ActOutcome::Confirmed);
        }
        place_and_keep(&window, id, command, now, wanted)
    }

    fn place_and_keep(
        window: &Element,
        id: &str,
        command: SystemCommand,
        now: Frame,
        wanted: Frame,
    ) -> Result<ActOutcome, PlatformError> {
        let outcome = place(window, wanted)?;
        // It may have moved without ending exactly there.
        let worked = outcome == ActOutcome::Confirmed
            || frame_of(window).is_some_and(|after| !near(after, now));
        let mut saved = SAVED.lock().unwrap_or_else(PoisonError::into_inner);
        *saved = next_saved(saved.take(), id, now, command, worked);
        drop(saved);
        Ok(outcome)
    }

    fn minimize(window: &Element) -> Result<ActOutcome, PlatformError> {
        let asked = window.set_bool("AXMinimized", true);
        if settled(|| flag(window, "AXMinimized") == Some(true)) {
            return Ok(ActOutcome::Confirmed);
        }
        sent(asked)
    }

    /// Moves and resizes the window as far as its app allows. A window of fixed
    /// size is only moved, and one with a smallest size stays larger: both end as
    /// sent, and the log says which part was refused.
    fn place(window: &Element, wanted: Frame) -> Result<ActOutcome, PlatformError> {
        let placed = window.set_frame(wanted)?;
        if settled(|| frame_of(window).is_some_and(|now| near(now, wanted))) {
            return Ok(ActOutcome::Confirmed);
        }
        let refused = |part: Result<(), Undone>| part.is_err_and(|undone| !undone.may_have_run());
        let (move_refused, resize_refused) = (refused(placed.moved), refused(placed.resized));
        tracing::info!(move_refused, resize_refused, "window not placed exactly");
        let parts = [placed.resized_first, placed.moved, placed.resized];
        none_done(&parts, "the app does not let this window be moved")
            .map_or(Ok(ActOutcome::Sent), Err)
    }

    fn settled(check: impl Fn() -> bool) -> bool {
        let end = Instant::now() + SETTLE_TIME;
        loop {
            if check() {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn frame_of(window: &Element) -> Option<Frame> {
        let values = window.many(&["AXPosition", "AXSize"]).ok()?;
        let [position, size] = values.as_slice() else {
            return None;
        };
        frame(position.value(), size.value())
    }

    fn flag(window: &Element, name: &str) -> Option<bool> {
        window.many(&[name]).ok()?.first().and_then(Attribute::flag)
    }

    /// Every display, in points from the top left of the main one.
    fn screens() -> Result<Vec<Screen>, PlatformError> {
        main_thread::ask(CALL_TIME, read_screens)
            .ok_or_else(|| unavailable("the screens could not be read"))
    }

    fn read_screens(main: MainThreadMarker) -> Vec<Screen> {
        let points = |rect: NSRect| Frame {
            x: rect.origin.x,
            y: rect.origin.y,
            w: rect.size.width,
            h: rect.size.height,
        };
        let screens: Vec<_> = NSScreen::screens(main)
            .iter()
            .map(|screen| (points(screen.frame()), points(screen.visibleFrame())))
            .collect();
        // The first is the main display, where both ways of counting begin.
        let height = screens.first().map_or(0.0, |(full, _)| full.h);
        screens
            .into_iter()
            .map(|(full, visible)| Screen {
                full: flip(full, height),
                visible: flip(visible, height),
            })
            .collect()
    }
}

#[cfg(all(test, target_os = "macos"))]
mod live {
    use hamnava_platform::{ActOutcome, ControlSource, SettingsPage, SystemCommand, SystemControl};

    use super::{near, MacSystem};
    use crate::controls::MacControls;
    use crate::frame::Frame;
    use crate::live::{wait, Finder, Settings, TextEdit};
    use crate::volume;
    use crate::windows_list::on_screen;

    /// The window's frame once its app and the list of windows agree on it. A
    /// command is confirmed by what the app says, and the list may follow later.
    fn settled_frame(window: &TextEdit, what: &str) -> Frame {
        let started = std::time::Instant::now();
        // The list first: asking the app takes long enough to hide a delay.
        let (list, app) = (window.frame(), window.frame_in_app());
        println!("{what}: list {list:?}, app {app:?}");
        let frame = wait(|| {
            let (app, list) = (window.frame_in_app()?, window.frame()?);
            near(app, list).then_some(list)
        });
        println!("{what}: agreed after {} ms", started.elapsed().as_millis());
        frame.expect("the app and the list of windows do not agree")
    }

    #[tokio::test]
    #[ignore = "live: opens a TextEdit window of its own"]
    async fn live_ci_halves_and_restores_textedit() {
        let window = TextEdit::open();
        let id = window.id();
        settled_frame(&window, "before");
        let mut frames = Vec::new();
        for (command, what) in [
            (SystemCommand::LeftHalf, "left half"),
            (SystemCommand::RightHalf, "right half"),
            (SystemCommand::Restore, "restored"),
        ] {
            let outcome = MacSystem.run(command, Some(&id)).await.unwrap();
            assert_eq!(outcome, ActOutcome::Confirmed, "{what}");
            frames.push(settled_frame(&window, what));
        }
        let [left, right, restored] = frames.as_slice() else {
            unreachable!()
        };
        assert!(left.x < right.x);
        // Back to the frame before the last of them.
        assert!(near(*restored, *left));
        let other = MacSystem.run(SystemCommand::Restore, Some("1:1")).await;
        assert!(other.is_err(), "no window of that number");
        let minimized = MacSystem.run(SystemCommand::Minimize, Some(&id)).await;
        assert_eq!(minimized.unwrap(), ActOutcome::Confirmed);
        assert!(wait(|| window.frame().is_none().then_some(())).is_some());
    }

    #[tokio::test]
    #[ignore = "live: changes the volume for a moment and puts it back"]
    async fn live_sets_the_volume_and_puts_it_back() {
        let before = volume::now().expect("this sound output has no volume control");
        let asked = if before > 0.5 { 30 } else { 60 };
        let set = MacSystem.run(SystemCommand::SetVolume(asked), None).await;
        let back = volume::set(before, || true);
        assert_eq!(set.unwrap(), ActOutcome::Confirmed);
        assert!(back.unwrap(), "the volume was not put back");
    }

    #[tokio::test]
    #[ignore = "live: opens a page of System Settings"]
    async fn live_ci_reads_a_settings_page() {
        let _settings = Settings::allow();
        let open = SystemCommand::OpenSettings(SettingsPage::About);
        MacSystem.run(open, None).await.unwrap();
        let window = wait(|| {
            let windows = on_screen().ok()?;
            windows
                .into_iter()
                .find(|window| window.app == "System Settings")
        });
        let window = window.expect("System Settings did not open");
        let id = format!("{}:{}", window.pid, window.number);
        let controls = MacControls::new();
        let first = controls.read(&id).await.unwrap();
        let second = controls.read(&id).await.unwrap();
        println!(
            "{} controls in {} ms, then {} in {} ms",
            first.nodes.len(),
            first.read_ms,
            second.nodes.len(),
            second.read_ms
        );
        assert!(second.nodes.len() > 20 && !second.truncated);
    }

    #[tokio::test]
    #[ignore = "live: a person looks at each of the 15 pages, five seconds each"]
    async fn live_opens_each_settings_page() {
        let _opened = (Settings::allow(), Finder::allow());
        for (name, page) in SettingsPage::ALL {
            println!("{name}");
            let opened = MacSystem.run(SystemCommand::OpenSettings(page), None).await;
            assert_eq!(opened.unwrap(), ActOutcome::Sent, "{name}");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;

    const fn frame(x: f64, y: f64, w: f64, h: f64) -> Frame {
        Frame { x, y, w, h }
    }

    #[test]
    fn every_settings_page_but_apps_has_a_fixed_address() {
        let mut seen = std::collections::HashSet::new();
        for (name, page) in SettingsPage::ALL {
            let Some(address) = settings_url(page) else {
                assert_eq!(page, SettingsPage::Apps, "{name}");
                continue;
            };
            let pane = address.strip_prefix("x-apple.systempreferences:com.apple.");
            assert!(
                pane.is_some_and(|pane| {
                    !pane.is_empty()
                        && pane
                            .chars()
                            .all(|c| c.is_ascii_alphabetic() || ".-".contains(c))
                }),
                "{name}"
            );
            assert!(
                seen.insert(address),
                "{name} has the address of another page"
            );
        }
    }

    #[test]
    fn a_half_fills_the_visible_area_side() {
        let work = frame(-1921.0, 25.0, 1921.0, 1000.0);
        let (left, right) = (half(work, false), half(work, true));
        assert_eq!(left, frame(-1921.0, 25.0, 960.0, 1000.0));
        // No gap, and no overlap.
        assert_eq!(right, frame(-961.0, 25.0, 961.0, 1000.0));
    }

    #[test]
    fn the_visible_area_is_flipped_for_a_second_display() {
        // macOS counts up from the bottom of the main display, 900 points high.
        let main = frame(0.0, 70.0, 1440.0, 805.0);
        assert_eq!(flip(main, 900.0), frame(0.0, 25.0, 1440.0, 805.0));
        let above = frame(0.0, 900.0, 1920.0, 1055.0);
        assert_eq!(flip(above, 900.0), frame(0.0, -1055.0, 1920.0, 1055.0));
        assert_eq!(flip(flip(above, 900.0), 900.0), above);
    }

    #[test]
    fn a_window_belongs_to_the_screen_it_is_most_on() {
        let screen = |x, w| Screen {
            full: frame(x, 0.0, w, 900.0),
            visible: frame(x, 25.0, w, 800.0),
        };
        let screens = [screen(0.0, 1440.0), screen(1440.0, 1920.0)];
        let on = |x| visible_area(&screens, frame(x, 100.0, 400.0, 300.0)).map(|area| area.x);
        assert_eq!(on(10.0), Some(0.0));
        assert_eq!(on(1200.0), Some(0.0));
        assert_eq!(on(1300.0), Some(1440.0));
        assert_eq!(on(9000.0), None);
    }

    #[test]
    fn restore_without_a_saved_frame_is_unsupported() {
        assert_eq!(saved_for(&None, "7:1"), None);
    }

    #[test]
    fn restore_ignores_another_windows_frame() {
        let before = frame(1.0, 2.0, 3.0, 4.0);
        let saved = Some(("7:1".to_owned(), before));
        assert_eq!(saved_for(&saved, "7:1"), Some(before));
        assert_eq!(saved_for(&saved, "7:2"), None);
        assert_eq!(saved_for(&saved, "8:1"), None);
    }

    #[test]
    fn a_frame_is_kept_only_for_a_move_that_worked() {
        let (first, second) = (frame(1.0, 2.0, 3.0, 4.0), frame(5.0, 6.0, 7.0, 8.0));
        let saved = Some(("7:1".to_owned(), first));
        let after = |command, moved| next_saved(saved.clone(), "7:1", second, command, moved);
        let maximize = SystemCommand::Maximize;
        assert_eq!(after(maximize, false), saved);
        assert_eq!(after(maximize, true), Some(("7:1".to_owned(), second)));
        assert_eq!(after(SystemCommand::Restore, false), saved);
        assert_eq!(after(SystemCommand::Restore, true), None);
    }

    /// A program that runs for half a minute.
    fn slow() -> Command {
        if cfg!(windows) {
            let mut ping = Command::new("ping");
            ping.args(["-n", "30", "127.0.0.1"]);
            ping
        } else {
            let mut sleep = Command::new("sleep");
            sleep.arg("30");
            sleep
        }
    }

    #[test]
    fn a_program_that_does_not_end_is_stopped() {
        let started = Instant::now();
        let mut child = slow().stdout(Stdio::null()).spawn().unwrap();
        let ended = wait_for(&mut child, Duration::from_millis(100)).unwrap();
        assert!(ended.is_none());
        assert!(child.wait().is_ok() && started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_program_that_ends_in_time_says_how() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let ended = wait_for(&mut child, Duration::from_secs(20)).unwrap();
        assert!(ended.unwrap().success());
    }

    #[test]
    fn a_failed_sound_change_is_unknown_unless_it_is_not_offered() {
        for tag in [*b"who?", *b"unop"] {
            let error = sound_error(i32::from_be_bytes(tag));
            assert!(matches!(error, PlatformError::Unavailable(_)));
        }
        for status in [
            i32::from_be_bytes(*b"what"),
            i32::from_be_bytes(*b"stop"),
            -1,
        ] {
            let error = sound_error(status);
            assert!(matches!(error, PlatformError::ResultUnknown(_)));
        }
    }

    #[test]
    fn a_sound_change_without_an_answer_is_told_apart_from_none() {
        let sent = Some(ActOutcome::Sent);
        assert_eq!(sound_result(Ok(true)).ok(), Some(ActOutcome::Confirmed));
        assert_eq!(sound_result(Ok(false)).ok(), sent);
        assert_eq!(sound_result(Err(Failure::Unfinished)).ok(), sent);
        assert!(sound_result(Err(Failure::TimedOut)).is_err());
    }

    #[test]
    fn a_window_is_in_place_within_two_points() {
        let wanted = frame(0.0, 25.0, 800.0, 600.0);
        assert!(near(frame(2.0, 23.0, 800.0, 598.0), wanted));
        assert!(!near(frame(0.0, 25.0, 803.0, 600.0), wanted));
    }

    #[test]
    fn media_keys_pack_as_the_header_says() {
        assert_eq!(media_data(16, true), 0x0010_0A00);
        assert_eq!(media_data(16, false), 0x0010_0B00);
        assert_eq!(media_data(18, true), 0x0012_0A00);
    }

    #[test]
    fn only_a_volume_from_0_to_1_is_sent() {
        let is = |percent, wanted: f32| (level(percent) - wanted).abs() < 0.001;
        assert!(is(0, 0.0) && is(30, 0.3) && is(100, 1.0) && is(255, 1.0));
        assert!(is_level(0.5) && !is_level(f32::NAN) && !is_level(1.5) && !is_level(-0.1));
    }
}
