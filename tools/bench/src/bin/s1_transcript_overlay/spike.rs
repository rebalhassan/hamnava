//! Spike S1c: fixed-position transcript overlay — second pivot of S1.
//!
//! `s1_pet_follow.rs` chased the cursor via evdev because a *pet* has to
//! move. A transcript panel doesn't: it can sit anchored to a screen corner
//! the whole time. That drops the entire evdev/permissions/relative-position
//! problem — this spike only needs the layer-shell anchor+stacking behaviour
//! that `s1_layer_shell.rs` already proved works (see its module docs), now
//! anchored to two edges with a fixed margin instead of all four.
//!
//! Run with `cargo run -p bench --bin s1_transcript_overlay`. Same system
//! requirements as `s1_layer_shell` (gtk-layer-shell + a compositor
//! implementing `zwlr_layer_shell_v1`); no `/dev/input` access needed.

use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

const PANEL_WIDTH: i32 = 360;
const PANEL_HEIGHT: i32 = 160;
const MARGIN: i32 = 24;

pub fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "s1c",
                tauri::WebviewUrl::App("transcript.html".into()),
            )
            .transparent(true)
            .resizable(false)
            .visible(false)
            .inner_size(f64::from(PANEL_WIDTH), f64::from(PANEL_HEIGHT))
            .build()?;

            let gtk_window = window.gtk_window()?;
            gtk_window.init_layer_shell();
            gtk_window.set_layer(Layer::Overlay);
            gtk_window.set_keyboard_mode(KeyboardMode::None);
            // Anchor bottom-right only: the panel stays pinned to that
            // corner regardless of screen size, no repositioning logic
            // needed at all.
            gtk_window.set_anchor(Edge::Bottom, true);
            gtk_window.set_anchor(Edge::Right, true);
            gtk_window.set_layer_shell_margin(Edge::Bottom, MARGIN);
            gtk_window.set_layer_shell_margin(Edge::Right, MARGIN);
            gtk_window.set_exclusive_zone(0);
            window.show()?;

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error running s1_transcript_overlay spike");
}
