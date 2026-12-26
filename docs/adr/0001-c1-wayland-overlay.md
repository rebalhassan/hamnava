# ADR-0001: C1 always-on-top/transparent/click-through overlay on Wayland

**Status:** Accepted (negative result, with a working fallback direction)
**Date:** 2026-09-13
**Spike:** S1
**Code:** `tools/bench/src/bin/s1_layer_shell.rs`, `s1_pet_follow.rs`,
`s1_transcript_overlay.rs` (three pivots, in that order, all on this branch)

## Context

C1 (transparent, always-above-fullscreen, click-through overlay window) is a
Tier 1 capability per PRD §6.3. The spike's original method: `gtk-layer-shell`
for always-on-top/transparency via `zwlr_layer_shell_v1`, plus
`gdk_window.input_shape_combine_region` with a zero-area region for
click-through, with a small non-empty region carved out for the pet's 32px
hit circle (FR-11).

## Method run

Manual test on Fedora KDE Plasma 6 (Wayland session), against a minimal
Tauri v2 app (`s1_layer_shell.rs`):

1. Created an undecorated transparent window.
2. In the `setup` hook, pulled the `gtk::ApplicationWindow` via
   `WebviewWindow::gtk_window()`, called `gtk_layer_shell::init_for_window`,
   `set_layer(Layer::Overlay)`, `set_keyboard_mode(KeyboardMode::None)`,
   anchored all four edges, `set_exclusive_zone(-1)`.
3. Worked through two rounds of GTK CSD (client-side decoration) interference
   before reaching a clean transparent surface — GTK was giving the window an
   invisible border tied to its decoration/CSD state; fixed by forcibly
   removing the `csd` style class (see `gtk_window.style_context().remove_class("csd")`
   in `s1_layer_shell.rs`).
4. Applied `input_shape_combine_region` with an empty region to the GDK
   surface to attempt full click-through.

## Result

- **(a) Transparency:** confirmed working, after resolving the CSD
  invisible-border issue.
- **(b) Always-above-fullscreen stacking:** confirmed working via layer-shell
  `Layer::Overlay`.
- **(c) Click-through:** **failed, and confirmed as a known upstream issue.**
  Clicks do not pass through to windows underneath — the WebKitGTK web view
  inside the window re-asserts input ownership over its own content
  regardless of the outer GDK surface's input shape. This matches a known,
  already-filed bug: **`tauri-apps/tauri#13070`**.
- **(d) Hit-region-only click:** not reached — moot until (c) is resolved.

## Root cause

WebKitGTK owns its own internal pointer dispatch to serve hover states,
`onclick`, form controls, etc. `input_shape_combine_region` operates on the
outer GTK window's input region at the X11/Wayland-surface level — an API
that predates embedded-webview compositing. WebKitGTK's internal dispatch
does not respect (or is not scoped by) that outer shape, so the web view
keeps claiming pointer events for its entire rendered area no matter what
shape is applied above it. `tauri-apps/tauri#13070` documents this as a
known Tauri/WebKitGTK-on-Wayland limitation, not a KDE-specific quirk or a
mistake in our spike code.

## Pivots tried after the click-through failure

1. **`s1_pet_follow.rs` — cursor-chasing pet via evdev.** Since the pet
   always tracks the cursor anyway, this sidesteps click-through entirely by
   keeping the layer-shell window small and repositioning it to the cursor
   instead of covering the screen (using `evdev` to read raw pointer
   movement). **Abandoned:** `/dev/input` access requires either running as
   root or the user manually granting `input` group membership / udev rules
   — not a viable default-install UX, and C2 (S2 spike, portal-based cursor
   tracking) is the intended non-evdev path anyway.
2. **`s1_transcript_overlay.rs` — fixed corner-anchored transcript panel
   (current direction).** The actual product need on Linux isn't a
   screen-drawing pet, it's showing AI response text somewhere visible. A
   panel anchored to a fixed screen corner needs none of the pet-follow
   evdev/permissions problem or the full-screen click-through problem — it
   reuses only the anchor + stacking behavior `s1_layer_shell.rs` already
   proved works, anchored to two edges (`Bottom`, `Right`) with a static
   margin instead of covering all four. **This works** and is the basis for
   the Linux minimal-tier UX decision below.

## Decision

C1 full click-through is **not achievable** via `gtk-layer-shell` +
`input_shape_combine_region` on a WebKitGTK-backed Tauri window on Wayland —
confirmed against a filed upstream issue (`tauri-apps/tauri#13070`), so this
is not compositor-specific and not expected to differ on Hyprland/Sway
(matrix rows for those left open in `tools/bench/s1-results.md`, but low
priority given the root cause is in WebKitGTK, not the compositor).

- Treat C1 click-through as **unavailable on all Linux Wayland
  compositors**. Transparency and always-on-top stacking remain available
  and are used by the fallback direction.
- Linux does not target feature parity with macOS/Windows for C1-dependent
  interaction. Per the product decision: Linux gets a **fixed,
  corner-anchored transcript panel** (`s1_transcript_overlay.rs`'s approach)
  showing the AI response as readable text, with control driven through that
  panel rather than pointer-anchored screen annotation. No screen-drawing
  agent, no cursor-following pet, no click-through-dependent UI on Linux.
  Full overlay interaction (C1-dependent drawing, pointer-anchored
  annotation, cursor-following pet) stays macOS/Windows-only in the tiered
  roadmap.

## Still open

- Hyprland and Sway legs of the S1 click-through matrix were not run.
  Low-priority to chase given the confirmed WebKitGTK-level root cause, but
  worth a quick confirm-or-deny pass since `s1_transcript_overlay.rs`'s
  anchor+stacking behavior should be spot-checked on both before Phase 1.
- Whether a non-WebKitGTK render path (compositing web content into a
  texture, presenting via a plain GTK/Wayland surface with true input
  shaping) could recover click-through is a candidate for a future spike if
  Linux parity is ever revisited — not scoped now given the "minimal Linux,
  no parity" product decision above.

## Consequences

- PRD §6.3 tier table revised: Linux Wayland (KDE/Hyprland/Sway) moves out
  of Tier 1 for C1-dependent features specifically; C2 (cursor tracking, S2
  spike) and other capabilities are independent and unaffected.
- Phase 1 scope for Linux: transcript-panel-driven interaction only
  (`s1_transcript_overlay.rs` is the reference implementation), no
  screen-drawing agent, no pointer-anchored annotation bubble, no
  cursor-following pet.
- `hamnava-platform-wayland` should implement the transcript-overlay
  layer-shell pattern (fixed-edge anchor, static margin) as the shipped
  Linux presentation, not the full-screen click-through path.
