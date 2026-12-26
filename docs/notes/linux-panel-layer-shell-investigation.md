# Linux panel layer-shell investigation

**Status:** Investigation in progress
**Date:** 2026-09-27

## Finding

The KDE Plasma Wayland VM can display the known-good
`tools/bench/src/bin/s1_transcript_overlay.rs` spike, but Hamnava's `panel`
window is not visible. This proves that the VM, Tauri, WebKitGTK, and
`gtk-layer-shell` are not fundamentally unable to display a corner panel.
The problem is therefore in Hamnava's panel configuration or application
content, not simply in the presence of Wayland or the EGL warnings.

The Hamnava startup trace reaches all of these milestones:

- WebView window build succeeds.
- `gtk_layer_shell::is_supported()` returns `true`.
- Layer-shell configuration completes.
- `window.show()` returns successfully.
- The panel page reports `PageLoadEvent::Finished`.

The VM also reports Mesa `EGL`/`DRI2` warnings. `LIBGL_ALWAYS_SOFTWARE=1`
removes those warnings, but the panel still does not appear. Likewise,
`WEBKIT_DISABLE_DMABUF_RENDERER=1` and
`WEBKIT_DISABLE_COMPOSITING_MODE=1` do not make the panel visible. EGL is
therefore a separate rendering-health issue, but not the complete explanation.

## Reference comparison

The working transcript spike uses:

- `.transparent(true)`
- `.resizable(false)`
- `Layer::Overlay`
- `KeyboardMode::None`
- bottom/right anchors with a 24 px margin
- `set_exclusive_zone(0)`
- no `always_on_top`, `skip_taskbar`, or explicit decoration setting

Hamnava's panel currently uses:

- no explicit `.transparent(true)`
- no explicit `.resizable(false)`
- `Layer::Top`
- `KeyboardMode::OnDemand`
- bottom/right anchors with a 16 px margin
- no explicit `set_exclusive_zone(0)`
- `.decorations(false)`
- `.always_on_top(true)`
- `.skip_taskbar(true)`

The ADR also records that GTK client-side decoration (`csd`) produced an
invisible border in the original overlay spike and that removing the `csd`
style class was required for that test. This makes decoration and native
surface configuration a meaningful suspect.

## Relevant decisions and constraints

ADR-0001 establishes that the S1 transcript spike is the Linux reference for
fixed corner presentation. It does **not** establish that every production
panel configuration is equivalent to that spike. It also establishes a
separate limitation: WebKitGTK does not reliably honor an outer GTK input
shape for click-through behavior. That limitation concerns pointer input, not
whether a normal panel surface can be displayed.

The current production code is in
`apps/hamnava-desktop/src-tauri/src/windows/panel.rs`.

## Next isolation steps

1. Make a minimal diagnostic variant of Hamnava's panel match the transcript
   spike's native settings exactly, changing one configuration difference at a
   time.
2. First test `Layer::Overlay`, `KeyboardMode::None`, explicit transparency,
   `resizable(false)`, and `set_exclusive_zone(0)`.
3. Temporarily remove `always_on_top`, `skip_taskbar`, and
   `decorations(false)` from the layer-shell path.
4. Log native GTK state after `show()`: realized state, visibility, allocated
   size, and the underlying GDK display backend. Also log Tauri visibility,
   size, and position.
5. If a spike-matched panel appears, restore Hamnava-specific behavior one
   property at a time to identify the incompatibility.
6. If it remains invisible, verify the React route independently; a finished
   page load does not prove that React rendered the `panel` label branch.

A native Windows test may validate the general React/Tauri UI, but it will not
resolve this Linux GTK/WebKitGTK/Wayland issue because Windows uses a different
windowing and WebView stack.
