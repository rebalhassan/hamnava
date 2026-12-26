# ADR-0004: C5 synthetic input via RemoteDesktop portal

**Status:** Accepted (partial — pointer/click/ASCII-text confirmed, full
Unicode text entry still open)
**Date:** 2026-09-16
**Spike:** S4
**Code:** `tools/bench/src/bin/s4_remote_desktop_input.rs`

## Context

C5 (synthetic pointer/keyboard input) is the capability the entire agent
feature depends on (Risk R5, "High" likelihood on Sway per the spike doc).
The method: `ashpd::desktop::remote_desktop::RemoteDesktop`, paired with a
`ScreenCast` session per portal spec, testing absolute pointer motion,
clicks, and Unicode text entry (PRD AC-0.5 requires `Hello, wörld!`
byte-for-byte, not just ASCII).

## Method run

On Fedora KDE Plasma 6 (Wayland session):

1. Created a `RemoteDesktop` session paired with a `ScreenCast` session
   (`SourceType::Monitor`, `CursorMode::Hidden` — video content irrelevant,
   only needed `start()`'s returned stream id as the coordinate-space
   reference for pointer motion).
2. `notify_pointer_motion_absolute` to 4 known points, visually confirmed.
3. `notify_pointer_button` press+release for a left click.
4. Text entry, three attempts:
   a. `notify_keyboard_keysym` per character of `Hello, wörld!`.
   b. Same, with press/release delay increased 6x (30ms→200ms) to rule out
      a timing/race explanation.
   c. `notify_keyboard_keycode` with Shift driven explicitly by us
      (press `KEY_LEFTSHIFT`, press/release the character's keycode,
      release `KEY_LEFTSHIFT`), for `Hello, world!` (US QWERTY subset only
      — see Result).
5. `restore_token` persistence: not applicable, see Result.

## Result

- **Session setup:** `PersistMode::ExplicitlyRevoked` (the convention used
  successfully for `ScreenCast` in S1/S2) is **rejected** for
  `RemoteDesktop` on this portal backend:
  `Portal(InvalidArgument("Remote desktop sessions cannot persist"))`.
  `PersistMode::DoNot` is required instead — remote input access apparently
  isn't allowed to skip re-consent here, unlike screen capture.
- **Pointer motion (absolute):** works cleanly, cursor lands exactly where
  requested.
- **Click:** works cleanly.
- **Text entry via `notify_keyboard_keysym`:** **unreliable, confirmed not
  a timing issue.** `Hello, wörld!` came out `hEllo wrld!` at 30ms/30ms
  timing and `hEllo wrld1` at 200ms/150ms timing (no meaningful
  difference). Failure pattern:
  - Punctuation and non-ASCII (`,`, `ö`) dropped entirely.
  - `!` came out as `1` — the *unshifted* character on the same physical
    key. This is the key diagnostic: the portal is translating our keysym
    into (keycode, optional Shift) using the current layout rather than
    synthesizing the requested glyph directly, and that translation
    drops/misplaces Shift for at least some keysyms.
  - The first two letters' case scrambled (`Hello`→`hEllo`), consistent
    with a Shift modifier state bleeding into the wrong character.
- **Isolation test (`text-ascii`, `hello world test`, no Shift needed
  anywhere):** **passed perfectly.** Confirms the bug is specific to
  Shift-requiring/non-base-layout keysyms, not a general keyboard-injection
  failure.
- **Workaround (`text-keycode`, `notify_keyboard_keycode` + explicit Shift
  control, `Hello, world!`):** **passed perfectly.** Driving Shift
  ourselves instead of trusting the portal's keysym translation resolves
  the scrambling and dropped-punctuation issues entirely, for characters
  that exist on the physical (US QWERTY) layout.
- **Still unresolved: `ö`.** Keycode injection is fundamentally limited to
  physical keys on the active layout — there is no US QWERTY keycode for
  `ö`, shifted or not. This is a different problem from the Shift bug and
  wasn't fixed by the workaround; it wasn't expected to be. **PRD AC-0.5
  (`Hello, wörld!` byte-for-byte) is not yet demonstrated working end to
  end** — only the ASCII/Shift subset is confirmed reliable.

## Decision

- Use `PersistMode::DoNot` for all `RemoteDesktop::select_devices` calls —
  this backend does not support persisting remote-input consent.
- Pointer motion and clicks: use the portal APIs as documented, both
  confirmed working.
- Text entry: **do not use `notify_keyboard_keysym` directly** — its
  Shift-handling is unreliable on this backend. Use
  `notify_keyboard_keycode` with Shift state driven explicitly by the
  caller (`hamnava-platform-wayland`'s C5 implementation should own a
  layout-aware char→(keycode, modifiers) table, not delegate that
  translation to the portal).
- **True Unicode text entry (characters not on the active physical layout)
  remains an open problem.** Candidate approaches not yet tried, per the
  spike doc's own fallback plan: a paste-like insert (write to clipboard,
  synthesize a paste keystroke) or an IME/IBus-level commit-string path.
  Neither is scoped into Phase 1 planning until one is spiked and confirmed
  — AC-0.5 should not be marked satisfied based on this spike alone.

## Still open

- GNOME 48, Hyprland, Sway legs of the S4 matrix not run.
- The clipboard-paste or IBus alternative for non-layout Unicode characters
  needs its own spike pass before AC-0.5 can be signed off.
- `keycode_for()` in the spike binary only covers the US QWERTY characters
  actually exercised (`a`-`z`, `A`-`Z`, `,`, space, `!`) — a real
  implementation needs a complete layout-aware table, and needs to handle
  non-US layouts, which this spike did not attempt.
- `notify_touch_*` (touchscreen) methods exist on the same portal but were
  not exercised — out of scope, FR-set doesn't currently need touch input.

## Consequences

- No PRD §6.3 tier revision — C5 remains available on KDE, just with a
  narrower implementation than originally assumed (custom keycode-level
  text entry, not direct keysym passthrough).
- `hamnava-platform-wayland`'s C5 module should implement pointer/click
  directly against the portal, and text entry via the keycode+explicit-Shift
  pattern in `s4_remote_desktop_input.rs`'s `run_text_keycode` — with a
  documented limitation that non-layout Unicode characters don't work until
  the paste/IME fallback is spiked.
- Phase 1 scope note: AC-0.5 as written (byte-for-byte `Hello, wörld!`) is
  currently a gap, not a confirmed capability — flag this to whoever picks
  up C5 implementation so it isn't assumed solved by this spike.
