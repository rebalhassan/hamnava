# S2 results — C2 global pointer position on Wayland

Full writeup: `docs/adr/0002-c2-wayland-cursor-tracking.md`.
Binary: `tools/bench/src/bin/s2_cursor_portal.rs`.

Run on a machine with `pipewire-devel` (or distro equivalent) installed:

```
cargo run --bin s2_cursor_portal portal
cargo run --bin s2_cursor_portal hyprland   # Hyprland only
```

| Compositor | Path | Result | restore_token skips consent? |
|---|---|---|---|
| KDE Plasma 6 (Wayland) | portal metadata | **Fails — confirmed.** `available_cursor_modes()` advertises `Metadata`, negotiation reaches `Streaming` cleanly, but `param_changed` never emits id `6` (`ParamType::Meta`) — KWin never proposes a Meta param for Cursor. `find_meta::<MetaCursor>()` is `None` on every buffer. | Confirmed — second run with the printed `restore_token` skipped the consent dialog. |
| Hyprland | portal metadata | Not run — Hyprland's screencast portal backend wasn't tested this round. | — |
| Hyprland | `hyprctl -j cursorpos` | Not run. | n/a |
| GNOME | portal metadata | Not run. | — |
| Sway | portal metadata | Not run. | — |

**NFR-04 target:** ≤50ms follow latency on the metadata path — not
measurable on KDE since no cursor data ever arrives; latency/CPU numbers
are moot until a working compositor is found to test against.

**Verdict:** KDE Plasma 6 Wayland cannot deliver C2 via `ScreenCast`
portal metadata — a compositor-side gap, not a client bug (see ADR-0002
for how this was confirmed via `param_changed` event ids rather than
inferred from silence). Hyprland's IPC fast path is architecturally
independent of this failure and remains untested but not implicated.
GNOME/Sway legs left open for a future pass, low priority given C2's
limited product impact on the already-scoped-down Linux minimal UX
(ADR-0001).
