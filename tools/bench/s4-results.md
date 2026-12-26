# S4 results — C5 synthetic input via RemoteDesktop portal

Full writeup: `docs/adr/0004-c5-input-injection.md`.
Binary: `tools/bench/src/bin/s4_remote_desktop_input.rs`.

```
cargo run --bin s4_remote_desktop_input motion
cargo run --bin s4_remote_desktop_input click
cargo run --bin s4_remote_desktop_input text           # keysym, broken
cargo run --bin s4_remote_desktop_input text-ascii      # keysym, ASCII-only isolation
cargo run --bin s4_remote_desktop_input text-keycode    # keycode workaround, fixed (minus 'ö')
cargo run --bin s4_remote_desktop_input all
```

| Compositor | Pointer motion | Click | Text (keysym) | Text (keycode+explicit Shift) | `ö` / non-layout Unicode |
|---|---|---|---|---|---|
| KDE Plasma 6 (Wayland) | ✓ pass | ✓ pass | ✗ **fail** — Shift dropped/misplaced, confirmed not a timing issue (see ADR-0004) | ✓ pass (ASCII/Shift subset) | ✗ **not resolved** — no physical keycode exists regardless of approach |
| Hyprland | Not run | | | | |
| GNOME 48 | Not run | | | | |
| Sway (xdg-desktop-portal-wlr) | Not run | | | | |

**`PersistMode` note:** `RemoteDesktop::select_devices` rejects
`ExplicitlyRevoked`/`Persistent` on this backend
(`InvalidArgument("Remote desktop sessions cannot persist")`) — must use
`PersistMode::DoNot`. This differs from `ScreenCast`, which does support
persistence.

**AC-0.5 status:** not yet satisfied. `Hello, world!` (ASCII subset) types
correctly via the keycode workaround; `Hello, wörld!` (the actual
acceptance string, includes `ö`) does not — needs a clipboard-paste or
IME-level path, not yet spiked.
