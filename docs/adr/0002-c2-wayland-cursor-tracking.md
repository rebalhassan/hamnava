# ADR-0002: C2 global pointer position on Wayland

**Status:** Accepted (negative result on KDE, Hyprland fast path unaffected)
**Date:** 2026-09-16
**Spike:** S2
**Code:** `tools/bench/src/bin/s2_cursor_portal.rs`

## Context

C2 (global pointer position tracking) is a Tier 1 capability per PRD §6.3.
The spike's method: `ashpd`'s `ScreenCast` portal with `cursor_mode =
Metadata`, reading cursor position from `SPA_META_Cursor` attached to
PipeWire stream buffers, compared against a Hyprland IPC fast path
(`hyprctl -j cursorpos`).

## Method run

Manual test on Fedora KDE Plasma 6 (Wayland session), against the S2 spike
binary:

1. Created a `ScreenCast` portal session, `select_sources` with
   `CursorMode::Metadata`, `PersistMode::ExplicitlyRevoked`.
2. Confirmed via `Screencast::available_cursor_modes()` that the portal
   advertises `Hidden | Embedded | Metadata` — Metadata mode is listed as
   supported before any session-specific negotiation happens.
3. Connected to the portal-provided PipeWire remote (`OpenPipeWireRemote`),
   built a stream requesting `SPA_META_Cursor` (with headroom past the bare
   header for a possible trailing cursor bitmap) and `SPA_META_Header`
   alongside a raw video format offer.
4. Registered `state_changed` and `param_changed` listeners to observe
   negotiation directly rather than infer it from silence.
5. Ran the stream and inspected every buffer's `SPA_META_Cursor` presence
   via `pipewire::buffer::Buffer::find_meta::<MetaCursor>()`.

## Result

- **Portal-level advertisement:** confirmed — `available_cursor_modes()`
  returns `Metadata` as supported.
- **Stream negotiation:** clean — `state_changed` shows
  `Unconnected -> Connecting -> Paused -> Streaming` with no errors, and
  buffers flow continuously once streaming.
- **`param_changed` events observed:** ids `2` (`Props`), `4` (`Format`,
  confirmed via `ParamType::Format.as_raw()`), `15`, `17`, `20` — **id `6`
  (`Meta`, confirmed via `ParamType::Meta.as_raw()`) never appears once**
  across the negotiation.
- **Cursor metadata on buffers:** **absent on every buffer**, confirmed
  across multiple runs — `find_meta::<MetaCursor>()` returns `None` every
  time, independent of the meta-size headroom requested.

## Root cause

KWin's `ScreenCast` portal backend (`xdg-desktop-portal-kde` +
`kwin_wayland`, this Plasma 6 install) advertises `CursorMode::Metadata` as
an available capability at the portal/D-Bus level, but the actual PipeWire
stream it produces never proposes a `SPA_PARAM_Meta` object for `Cursor`
during parameter negotiation — confirmed directly via `param_changed`
event ids, not inferred from the absence of data on buffers. This is a gap
between what the portal *advertises* and what the compositor's screencast
implementation *delivers*, not a client-side request error: negotiation
completes cleanly, the video stream works, and the meta request itself
matches the pattern real PipeWire clients use (headroom for a trailing
bitmap included, ruled out as the cause since KWin never engages with the
Meta param type at all).

## Decision

- Treat C2 via `ScreenCast` portal `cursor_mode=Metadata` as **unavailable
  on KDE Plasma 6 Wayland** (this version), independent of the client
  implementation — it is a compositor-side gap.
- **Hyprland's `hyprctl -j cursorpos` fast path is unaffected** by this
  finding — it doesn't depend on the portal/PipeWire metadata path at all,
  and remains the primary (only tested) C2 path there.
- GNOME and Sway/river were not tested this round; no assumption is made
  either way.
- Per PRD §6.3's own tier definition (`Tier 3: C1 unavailable AND C2
  unavailable`), and combined with ADR-0001's finding that C1 click-through
  is unavailable on all Linux Wayland compositors: **KDE Plasma 6 Wayland
  now qualifies for Tier 3 (Minimal)**, not Tier 2 as ADR-0001 alone implied.
  See PRD §6.3 revision below.
- **Product impact is limited in practice.** ADR-0001 already scoped Linux
  down to a fixed, corner-anchored transcript panel with no
  cursor-following pet and no pointer-anchored annotation — the features
  C2 would have fed on Linux. This finding mainly affects tier
  classification accuracy and any future "where is X, relative to the
  cursor" agent capability, not the currently-planned Phase 1 UX.

## Still open

- GNOME 48 and Sway/river legs of the S2 matrix not run.
- Whether this is a known, tracked upstream limitation in this KDE Plasma
  version (worth a search against KDE/KWin bug trackers) or something that
  varies by point release was not investigated — out of scope for a
  go/no-go spike.
- Embedded cursor mode (`CursorMode::Embedded`, baking the cursor into
  video pixels) was not tried as an alternative — it would require
  frame-level image analysis to recover position, a materially heavier
  approach not currently justified given the limited product impact noted
  above.

## Consequences

- PRD §6.3 tier table: KDE Plasma 6 Wayland moves from Tier 2 (per
  ADR-0001) to **Tier 3 (Minimal)** — both C1 and C2 are unavailable there.
  Hyprland stays Tier 2 (C1 unavailable, C2 available via its IPC fast
  path). GNOME/Sway/river tier status for C2 remains as previously
  documented, unverified by this spike.
- `hamnava-platform-wayland` should gate the `ScreenCast` metadata path
  behind a compositor capability check rather than trusting
  `available_cursor_modes()` alone — that call is not sufficient evidence
  that cursor tracking will actually work, as demonstrated here.
- Hyprland's `hyprctl -j cursorpos` IPC path should be implemented as the
  compositor-specific fast path regardless of portal metadata outcomes
  elsewhere, since it's architecturally independent of this failure mode.
