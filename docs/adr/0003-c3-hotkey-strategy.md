# ADR-0003: C3 global hotkey strategy

**Status:** Accepted
**Date:** 2026-09-16
**Spike:** S3
**Code:** `tools/bench/src/bin/s3_global_hotkey.rs`

## Context

C3 (push-to-talk hotkey, FR-20) needs distinguishable press and release
events, not a single "activated" toggle. The `GlobalShortcuts` portal was
designed around discrete activation, not press/release pairs, so whether it
actually emits both `Activated` and `Deactivated` needed direct
verification per compositor, with a Unix-socket fallback
(`hamnava trigger`) planned for compositors with no portal implementation
(Sway, river).

## Method run

On Fedora KDE Plasma 6 (Wayland session):

1. Bound a shortcut (`ptt`, preferred trigger `CTRL+space`) via
   `ashpd::desktop::global_shortcuts::GlobalShortcuts::bind_shortcuts`.
2. Listened on both `receive_activated()` and `receive_deactivated()`
   streams concurrently (`tokio::select!`), holding Ctrl+Space for ~2s then
   releasing.
3. Separately validated the socket fallback: `socket-listen` binds
   `$XDG_RUNTIME_DIR/hamnava.sock`; `trigger press` connects and sends a
   command. Ran two independent `trigger press` client invocations against
   one long-running listener.

## Result

- **KDE Plasma 6:** **works cleanly.** `Activated` and `Deactivated` both
  fired as distinct events for the same `shortcut_id`, with a measured
  hold duration matching the actual ~2s hold — not a single toggle, not two
  `Activated` events. This matches PRD §6.2's existing expectation for KDE,
  now confirmed rather than assumed.
- **Socket fallback:** confirmed functionally correct on this machine — the
  listener accepted multiple independent client connections in sequence,
  each delivering its command (`"press"`) with a receipt timestamp. This
  validates the socket mechanics (bind, accept loop, one-shot client) but
  **not** the actual Sway/river compositor-keybind integration end to end —
  no `bindsym` recipe was run against a real Sway/river session this round,
  since this machine runs KDE.

## Decision

- Use the `GlobalShortcuts` portal as the primary C3 path on KDE Plasma 6 —
  confirmed working, no fallback needed there.
- Keep the Unix-socket fallback (`hamnava trigger` CLI + long-running
  listener at `$XDG_RUNTIME_DIR/hamnava.sock`) as the documented Sway/river
  path, per the spike doc's original plan — the socket mechanics are now
  verified, but the compositor-side `bindsym` wiring still needs a real
  run on Sway or river before Phase 1 onboarding copy can be written with
  confidence.

## Still open

- Hyprland and GNOME 48 legs of the S3 matrix not run — GNOME 48's
  `GlobalShortcuts` support is recent enough (per the spike doc) that it
  still needs direct verification, not assumption.
- Sway/river: the socket fallback's *mechanics* are confirmed, but the
  actual `bindsym`/compositor-config recipe (per spike doc step 4) has not
  been run on a real Sway or river session. Needs a follow-up pass before
  Phase 1 onboarding documents the manual keybind setup step.
- Latency (hotkey-press-to-signal-received, NFR-05 target ≤100ms for the
  portal leg) was not measured — the spike confirmed press/release
  fidelity, not timing, this round.

## Consequences

- No PRD §6.3 tier revision needed — this is a confirming result, not a
  regression, and matches the existing table's assumption for KDE.
- Phase 1 can implement C3 on KDE via the `GlobalShortcuts` portal directly
  using the pattern in `s3_global_hotkey.rs`.
- The Sway/river socket fallback path is scaffolded and mechanically
  proven, but its onboarding documentation (the `bindsym` snippet users
  need to paste into their compositor config) should not be finalized until
  it's been run end-to-end on a real Sway or river session.
