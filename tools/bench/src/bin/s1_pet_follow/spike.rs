//! Spike S1b: pivot of S1 — instead of a full-screen click-through overlay
//! fighting WebKitGTK for ownership of pointer input (see
//! `s1_layer_shell.rs` and `docs/adr/0001-c1-wayland-overlay.md`),
//! keep the layer-shell window small (just the pet's sprite) and move it to
//! track the OS cursor. No part of the screen the user isn't looking at is
//! ever covered, so there's nothing that needs click-through.
//!
//! Background: github.com/tauri-apps/tauri/issues/13070 confirms Tauri will
//! not implement pixel-transparency-based click-through on Linux, because
//! WebKitGTK's WebView needs to own pointer input over its own surface to
//! dispatch DOM events. The accepted workaround there is either
//! `set_ignore_cursor_events` toggling driven by a hit test, or (this
//! spike's approach) never covering more of the screen than the visible
//! content in the first place.
//!
//! Run with `cargo run -p bench --bin s1_pet_follow`. Same system
//! requirements as `s1_layer_shell` (gtk-layer-shell + a wlroots/KDE
//! compositor), plus read access to a `/dev/input/eventN` mouse device —
//! add yourself to the `input` group (`sudo usermod -aG input $USER`, then
//! re-login) or run with `sudo` for this spike.
//!
//! Caveat under test: Wayland deliberately does not expose global cursor
//! position to a surface the pointer isn't currently over, so "which way is
//! the cursor" can't come from GTK/GDK events once this window stops being
//! under the pointer. This spike reads raw evdev relative-motion events
//! instead (bypassing the compositor's per-surface restriction) and
//! integrates them into an absolute position — that's a real dependency
//! this spike is meant to surface, not hide.

use std::sync::mpsc;
use std::time::Duration;

use evdev::{EventType, RelativeAxisType};
use gtk::glib;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

const WINDOW_SIZE: i32 = 64;

pub fn main() {
    let (tx, rx) = mpsc::channel::<(i32, i32)>();
    std::thread::spawn(move || track_cursor(&tx));

    tauri::Builder::default()
        .setup(move |app| {
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "s1b",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .transparent(true)
            .resizable(false)
            .visible(false)
            .inner_size(f64::from(WINDOW_SIZE), f64::from(WINDOW_SIZE))
            .build()?;

            let gtk_window = window.gtk_window()?;
            gtk_window.init_layer_shell();
            gtk_window.set_layer(Layer::Overlay);
            gtk_window.set_keyboard_mode(KeyboardMode::None);
            // Anchor top-left only: margins from these two edges become our
            // absolute (x, y), unlike S1's all-edges/exclusive_zone(-1)
            // approach which forced full-screen coverage.
            gtk_window.set_anchor(Edge::Top, true);
            gtk_window.set_anchor(Edge::Left, true);
            gtk_window.set_exclusive_zone(0);
            window.show()?;

            // GTK is single-threaded; the evdev reader thread can't touch
            // `gtk_window` directly, so it posts positions over `rx` and we
            // drain them on the GTK main loop's own timer instead.
            glib::timeout_add_local(Duration::from_millis(8), move || {
                if let Some((x, y)) = rx.try_iter().last() {
                    gtk_window.set_layer_shell_margin(Edge::Left, x);
                    gtk_window.set_layer_shell_margin(Edge::Top, y);
                }
                glib::ControlFlow::Continue
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error running s1_pet_follow spike");
}

/// Reads relative mouse motion from the first evdev device exposing
/// `REL_X`/`REL_Y`, integrates it into an absolute position, and sends
/// updates over `tx` until the channel's receiver is dropped.
///
/// # Panics
/// Panics if no readable relative-motion input device is found — acceptable
/// for throwaway spike code; see the module docs for the permission this
/// needs (`/dev/input/eventN` read access).
fn track_cursor(tx: &mpsc::Sender<(i32, i32)>) {
    let mut device = evdev::enumerate()
        .map(|(_, device)| device)
        .find(|device| {
            device.supported_events().contains(EventType::RELATIVE)
                && device
                    .supported_relative_axes()
                    .is_some_and(|axes| axes.contains(RelativeAxisType::REL_X))
        })
        .expect(
            "no relative-motion input device found; check /dev/input permissions \
             (add yourself to the `input` group or run with sudo)",
        );

    // Starting guess; there's no cheap way to ask Wayland for the real
    // cursor position from here, so we track *relative* motion from this
    // point on rather than the true absolute position. Good enough to prove
    // out follow-the-cursor tracking; a real implementation would want to
    // seed this from the layer surface's first pointer-enter event instead.
    let (mut x, mut y) = (960_i32, 540_i32);

    loop {
        let Ok(events) = device.fetch_events() else {
            return;
        };
        for event in events {
            if event.event_type() != EventType::RELATIVE {
                continue;
            }
            match RelativeAxisType(event.code()) {
                RelativeAxisType::REL_X => x += event.value(),
                RelativeAxisType::REL_Y => y += event.value(),
                _ => {}
            }
        }
        if tx.send((x.max(0), y.max(0))).is_err() {
            return;
        }
    }
}
