//! S4 spike: can `org.freedesktop.portal.RemoteDesktop` drive absolute
//! pointer motion, clicks, and Unicode text entry (not just ASCII)? See
//! `docs/adr/0004-c5-input-injection.md` for the
//! outcome and `tools/bench/s4-results.md` for where to record numbers.
//!
//! RemoteDesktop sessions in most portal implementations must be paired
//! with a ScreenCast session — even though we never touch PipeWire here,
//! we still need `start()`'s returned stream id as the coordinate-space
//! reference for `notify_pointer_motion_absolute`.
//!
//! Run modes (click into a text field first for any "text*" mode):
//!   s4_remote_desktop_input motion        # cursor jumps to 4 known points
//!   s4_remote_desktop_input click         # single left click at (400, 400)
//!   s4_remote_desktop_input text          # types "Hello, w\u{f6}rld!" via
//!                                         # notify_keyboard_keysym
//!   s4_remote_desktop_input text-ascii    # types "hello world test" — no
//!                                         # Shift/punctuation/non-ASCII,
//!                                         # isolates the "text" mode bug
//!   s4_remote_desktop_input text-keycode  # types "Hello, world!" via
//!                                         # notify_keyboard_keycode with
//!                                         # Shift driven explicitly by us
//!   s4_remote_desktop_input all           # motion + click + text (default)

use std::env;
use std::time::Duration;

use ashpd::desktop::remote_desktop::{DeviceType, KeyState, RemoteDesktop};
use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::PersistMode;

// Linux input-event-codes.h button codes (standard evdev, not portal-specific).
const BTN_LEFT: i32 = 0x110;

// Linux input-event-codes.h keycodes, US QWERTY. notify_keyboard_keycode
// takes evdev keycodes directly (same numbering as libinput/Wayland), not
// X11 keycodes (which are evdev + 8) — ashpd's own doc example ("13 for
// Enter key code") doesn't match evdev's KEY_ENTER=28, so it's not trusted
// here; these values are standard, stable kernel ABI.
const KEY_LEFTSHIFT: i32 = 42;

/// (keycode, needs_shift) for a character, US QWERTY only. Returns None for
/// anything not on this layout — e.g. 'ö' has no physical key at all here,
/// shifted or not, so keycode injection can't produce it regardless of the
/// Shift-handling workaround this function exists to test.
fn keycode_for(c: char) -> Option<(i32, bool)> {
    Some(match c {
        'a'..='z' => (key_row(c), false),
        'A'..='Z' => (key_row(c), true),
        ',' => (51, false),
        ' ' => (57, false),
        '!' => (2, true), // shift+1
        _ => return None,
    })
}

/// Evdev keycodes for a-z aren't a clean linear run (QWERTY row layout, not
/// alphabetical), so map letters individually rather than via arithmetic.
fn key_row(c: char) -> i32 {
    match c.to_ascii_lowercase() {
        'q' => 16,
        'w' => 17,
        'e' => 18,
        'r' => 19,
        't' => 20,
        'y' => 21,
        'u' => 22,
        'i' => 23,
        'o' => 24,
        'p' => 25,
        'a' => 30,
        's' => 31,
        'd' => 32,
        'f' => 33,
        'g' => 34,
        'h' => 35,
        'j' => 36,
        'k' => 37,
        'l' => 38,
        'z' => 44,
        'x' => 45,
        'c' => 46,
        'v' => 47,
        'b' => 48,
        'n' => 49,
        'm' => 50,
        other => unreachable!("key_row called with non-letter {other:?}"),
    }
}

/// X11 keysym for a Unicode codepoint. Latin-1 codepoints (<= 0xFF) map
/// directly to their keysym value (historical ISO8859-1 compatibility);
/// everything else is `0x01000000 + codepoint` per the XKB Unicode keysym
/// convention documented in X11's keysymdef.h.
fn keysym_for(c: char) -> i32 {
    let cp = c as u32;
    if cp <= 0xFF {
        cp as i32
    } else {
        (0x0100_0000 + cp) as i32
    }
}

async fn setup() -> Result<
    (
        RemoteDesktop<'static>,
        ashpd::desktop::Session<'static, RemoteDesktop<'static>>,
        u32,
    ),
    Box<dyn std::error::Error + Send + Sync>,
> {
    let remote_desktop = RemoteDesktop::new().await?;
    let screencast = Screencast::new().await?;
    let session = remote_desktop.create_session().await?;

    // PersistMode::DoNot: this portal backend rejects anything else for
    // RemoteDesktop with InvalidArgument("Remote desktop sessions cannot
    // persist") — confirmed on KDE. Unlike ScreenCast, remote input access
    // apparently isn't allowed to skip re-consent, at least here.
    remote_desktop
        .select_devices(
            &session,
            DeviceType::Keyboard | DeviceType::Pointer,
            None,
            PersistMode::DoNot,
        )
        .await?;
    // Paired ScreenCast selection, required by most portal backends before
    // RemoteDesktop::start will succeed. CursorMode doesn't matter here —
    // we never touch the PipeWire stream, only need its node id below.
    screencast
        .select_sources(
            &session,
            CursorMode::Hidden,
            SourceType::Monitor.into(),
            false,
            None,
            PersistMode::DoNot,
        )
        .await?;

    let response = remote_desktop.start(&session, None).await?.response()?;
    println!("devices granted: {:?}", response.devices());
    println!("restore_token: {:?}", response.restore_token());
    let stream_id = response
        .streams()
        .and_then(|streams| streams.first())
        .map(|s| s.pipe_wire_node_id())
        .expect("no screencast stream returned alongside remote desktop session");
    println!("stream_id (coordinate-space reference): {stream_id}");

    Ok((remote_desktop, session, stream_id))
}

async fn run_motion(
    rd: &RemoteDesktop<'_>,
    session: &ashpd::desktop::Session<'_, RemoteDesktop<'_>>,
    stream_id: u32,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    println!("moving pointer through 4 points — watch the cursor");
    for (x, y) in [
        (100.0, 100.0),
        (800.0, 100.0),
        (800.0, 600.0),
        (100.0, 600.0),
    ] {
        println!("  -> ({x}, {y})");
        rd.notify_pointer_motion_absolute(session, stream_id, x, y)
            .await?;
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    Ok(())
}

async fn run_click(
    rd: &RemoteDesktop<'_>,
    session: &ashpd::desktop::Session<'_, RemoteDesktop<'_>>,
    stream_id: u32,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    println!("clicking at (400, 400)");
    rd.notify_pointer_motion_absolute(session, stream_id, 400.0, 400.0)
        .await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    rd.notify_pointer_button(session, BTN_LEFT, KeyState::Pressed)
        .await?;
    tokio::time::sleep(Duration::from_millis(80)).await;
    rd.notify_pointer_button(session, BTN_LEFT, KeyState::Released)
        .await?;
    Ok(())
}

async fn run_text(
    rd: &RemoteDesktop<'_>,
    session: &ashpd::desktop::Session<'_, RemoteDesktop<'_>>,
    text: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    println!("typing {text:?} in 3s — click into a text field now");
    tokio::time::sleep(Duration::from_secs(3)).await;
    // First attempt (30ms/30ms) dropped/corrupted punctuation and 'ö', and
    // scrambled the first two letters' case ("Hello" -> "hEllo"). Slowing
    // to 200ms/150ms changed nothing (same corruption, '!' came out as '1'
    // — the *unshifted* value of the same physical key) — ruling out
    // timing/race as the cause. '!' -> '1' points at a modifier-state bug:
    // notify_keyboard_keysym seems to translate our keysym into a physical
    // key + optional Shift using the current layout, and that translation
    // drops/misplaces Shift for at least some keysyms, rather than directly
    // synthesizing the requested glyph.
    for c in text.chars() {
        let keysym = keysym_for(c);
        println!("  {c:?} (keysym 0x{keysym:x})");
        rd.notify_keyboard_keysym(session, keysym, KeyState::Pressed)
            .await?;
        tokio::time::sleep(Duration::from_millis(200)).await;
        rd.notify_keyboard_keysym(session, keysym, KeyState::Released)
            .await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    println!("done — diff the field contents against {text:?} (AC-0.5)");
    Ok(())
}

/// Same idea as `run_text`, but drives Shift ourselves via
/// `notify_keyboard_keycode` instead of trusting the portal's internal
/// keysym-to-(keycode, shift) translation — that translation is exactly
/// what's dropping/misplacing Shift in `run_text`. Can't produce 'ö': no
/// physical key for it on this (US QWERTY) layout, shifted or not.
async fn run_text_keycode(
    rd: &RemoteDesktop<'_>,
    session: &ashpd::desktop::Session<'_, RemoteDesktop<'_>>,
    text: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    println!("typing {text:?} via explicit keycode+Shift in 3s — click into a text field now");
    tokio::time::sleep(Duration::from_secs(3)).await;
    for c in text.chars() {
        let Some((keycode, needs_shift)) = keycode_for(c) else {
            println!("  {c:?}: no US-QWERTY keycode, skipping");
            continue;
        };
        println!("  {c:?} (keycode {keycode}, shift={needs_shift})");
        if needs_shift {
            rd.notify_keyboard_keycode(session, KEY_LEFTSHIFT, KeyState::Pressed)
                .await?;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        rd.notify_keyboard_keycode(session, keycode, KeyState::Pressed)
            .await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
        rd.notify_keyboard_keycode(session, keycode, KeyState::Released)
            .await?;
        if needs_shift {
            tokio::time::sleep(Duration::from_millis(50)).await;
            rd.notify_keyboard_keycode(session, KEY_LEFTSHIFT, KeyState::Released)
                .await?;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    println!("done — diff the field contents against {text:?}");
    Ok(())
}

async fn run() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mode = env::args().nth(1).unwrap_or_else(|| "all".to_string());
    let (rd, session, stream_id) = setup().await?;

    const TEXT: &str = "Hello, w\u{f6}rld!";
    // No Shift needed for any of these, no punctuation, no non-ASCII —
    // isolates whether the corruption is specific to Shift-requiring /
    // non-base-layout keysyms, or something broader.
    const TEXT_ASCII_LOWER: &str = "hello world test";
    // Same as TEXT but without 'ö' — keycode injection can't produce it
    // regardless (no physical key for it), tested separately from the
    // Shift-handling workaround this mode exists to check.
    const TEXT_KEYCODE: &str = "Hello, world!";

    match mode.as_str() {
        "motion" => run_motion(&rd, &session, stream_id).await?,
        "click" => run_click(&rd, &session, stream_id).await?,
        "text" => run_text(&rd, &session, TEXT).await?,
        "text-ascii" => run_text(&rd, &session, TEXT_ASCII_LOWER).await?,
        "text-keycode" => run_text_keycode(&rd, &session, TEXT_KEYCODE).await?,
        "all" => {
            run_motion(&rd, &session, stream_id).await?;
            run_click(&rd, &session, stream_id).await?;
            run_text(&rd, &session, TEXT).await?;
        }
        other => eprintln!(
            "unknown mode {other:?}, expected motion/click/text/text-ascii/text-keycode/all"
        ),
    }
    Ok(())
}

#[tokio::main]
pub async fn main() {
    tracing_subscriber::fmt::init();
    run().await.expect("S4 spike failed");
}
