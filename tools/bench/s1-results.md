# S1 results — C1 layer-shell overlay

Full writeup: `docs/adr/0001-c1-wayland-overlay.md`.

## Click-through matrix (`s1_layer_shell.rs`)

| Compositor | (a) Transparency | (b) Above-fullscreen stacking | (c) Click-through | (d) 32px hit region |
|---|---|---|---|---|
| KDE Plasma 6 (Wayland) | ✓ pass (after fixing GTK CSD invisible-border issue) | ✓ pass | ✗ **fail** — WebKitGTK re-asserts input ownership regardless of `input_shape_combine_region`; matches `tauri-apps/tauri#13070` | not reached (blocked by c) |
| Hyprland | not run | not run | not run | not run |
| Sway | not run | not run | not run | not run |

**Verdict:** click-through unavailable, confirmed against a known upstream
issue rather than a KDE-specific quirk. Hyprland/Sway rows left open but low
priority — root cause is in WebKitGTK's own pointer dispatch, not compositor
behavior.

## Pivots after the click-through failure

| Binary | Approach | Outcome |
|---|---|---|
| `s1_pet_follow.rs` | Cursor-chasing pet window via `evdev` raw pointer reads, sidestepping click-through by never covering more than the pet itself | Abandoned — `/dev/input` access needs root or manual `input` group/udev setup, not viable default UX. C2 (S2 spike) is the intended non-evdev cursor-tracking path. |
| `s1_transcript_overlay.rs` | Fixed corner-anchored transcript panel, layer-shell anchored to `Bottom`+`Right` with a static margin, reusing `s1_layer_shell.rs`'s proven anchor/stacking behavior | **Works.** This is the reference implementation for the Linux minimal-tier UX (ADR-0001). |
