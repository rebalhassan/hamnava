//! Spike S1: does `gtk-layer-shell` survive Tauri's GTK window creation
//! order, on Wayland, well enough to give C1 (screen overlay) a
//! transparent, click-through, always-above-fullscreen window?
//!
//! See `docs/adr/0001-c1-wayland-overlay.md` for the outcome. This is
//! throwaway spike code — not shipped, exempt from the workspace's
//! `.unwrap()`/`.expect()` ban (see `tools/bench/src/main.rs`).
//!
//! Run with `cargo run -p bench --bin s1_layer_shell`. Requires the system
//! `gtk-layer-shell` / `gtk3-layer-shell` development package to link
//! (e.g. `gtk-layer-shell-devel` on Fedora) and a Wayland compositor that
//! implements `zwlr_layer_shell_v1` (KDE/KWin, Sway, Hyprland — NOT GNOME).
//!
//! Set `S1_HIT_REGION=1` to run with a small clickable circle instead of
//! full click-through (see `build_input_region` below). This has to be
//! chosen at startup, not toggled at runtime: the window's
//! `KeyboardMode::None` means it never receives key events.

use gdk::cairo::{RectangleInt, Region};
use gtk::prelude::*;
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

pub fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "s1",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .transparent(true)
            .visible(false)
            .resizable(false)
            .build()?;

            // Reach into the raw GTK window Tauri created. This is the
            // ordering risk the spike exists to test: gtk-layer-shell
            // expects to attach its metadata to the GDK surface before
            // the window is realized/shown, and Tauri may already have
            // shown it by the time `setup` runs.
            let gtk_window = window.gtk_window()?;
            gtk_window.init_layer_shell();
            gtk_window.set_layer(Layer::Overlay);
            gtk_window.set_keyboard_mode(KeyboardMode::None);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                gtk_window.set_anchor(edge, true);
            }
            gtk_window.style_context().remove_class("csd");
            gtk_window.set_exclusive_zone(-1);
            window.show()?;
            let (width, height) = gtk_window.default_size();
            let region = build_input_region(width, height);
            if let Some(gdk_window) = gtk_window.window() {
                gdk_window.input_shape_combine_region(&region, 0, 0);
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error running s1_layer_shell spike");
}

// TODO(human): decide the click-through input region.
//
// `S1_HIT_REGION` unset (default): the pet should be fully click-through —
// every click passes to whatever is underneath.
// `S1_HIT_REGION=1`: the pet has a 32px-diameter circular hit region (per
// FR-11) around the center of the window that still receives clicks; the
// rest of the window stays click-through.
//
// `Region::create()` gives you a fully empty region (nothing captures
// clicks — full click-through). `Region::create_rectangle(&RectangleInt)`
// gives you a rectangle that *does* capture clicks. There's no built-in
// circle — a square approximation of the 32px hit area is fine for this
// spike (the real pixel-perfect circle test, if needed, is Phase 1 work).
fn build_input_region(width: i32, height: i32) -> Region {
    if std::env::var("S1_HIT_REGION").as_deref() == Ok("1") {
        Region::create_rectangle(&RectangleInt::new(width / 2 - 16, height / 2 - 16, 32, 32))
    } else {
        Region::create()
    }
}
