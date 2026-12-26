# ADR-0005: C4 screen capture frame grab, no disk writes

**Status:** Accepted
**Date:** 2026-09-17
**Spike:** S5
**Code:** `tools/bench/src/bin/s5_screencast_capture.rs`

## Context

C4 (screen frame capture for the Talk flow) has two independent risks per
the spike doc: (1) portal round-trip latency might be too slow for
"capture at hotkey press," and (2) capture libraries/portal backends
historically shell out to helpers or write intermediate/cache files — PRD
SEC-14 and AC-0.6/AC-3.3 require this be provably zero, not just asserted.

## Method run

On Fedora KDE Plasma 6 (Wayland session):

1. `ScreenCast` session (`CursorMode::Hidden` — cursor irrelevant here),
   bounded single-shot capture: connect to PipeWire, grab exactly one
   buffer, call `mainloop.quit()` from inside the `process` callback, and
   return — unlike S2's forever-running stream.
2. Parsed the negotiated `SPA_PARAM_Format` pod (`PodDeserializer` +
   `FormatProperties::VideoSize`) to confirm actual frame dimensions
   alongside the raw byte count.
3. `cycles 20` mode: 20 full capture cycles in one process, reusing the
   `restore_token` from cycle 1 for cycles 2–20 — directly testing whether
   negotiation caching avoids repeated consent prompts (method step 1).
4. `strace -f -e trace=open,openat,creat,unlink -o /tmp/s5-strace.log
   ./target/debug/s5_screencast_capture cycles 20`, then grepped the log
   for any path under `/tmp`, `.cache/`, or `XDG_CACHE` (AC-0.6's bar,
   verbatim).

## Result

- **Capture latency (PipeWire connect → first frame), 20 cycles:
  p50=125ms, p95=200ms.** Comfortably fast for "capture at hotkey press" —
  no session-negotiation-at-startup mitigation needed based on this number.
- **Cold-start wall latency (portal negotiation + consent dialog + human
  click-through, cycle 1 only): 2.91s.** Not part of the steady-state
  budget — this is a one-time cost paid once per app install/first-grant,
  not per capture.
- **`restore_token` persistence: confirmed working.** Cycles 2–20 never
  show the cycle-1 gap again — wall time drops to 263ms–841ms with no
  dialog wait, confirming in-process token reuse skips re-consent exactly
  as the method intended.
- **Frame data: consistent every cycle.** `1280×800` pixels, `4,096,000`
  bytes (`1280 × 800 × 4` — 4 bytes/pixel, consistent with a raw
  RGBA/BGRx-family format) on all 20 cycles, no variance.
- **strace verification (AC-0.6): passed, zero unexpected file opens.**
  Grepping the strace log for `/tmp/`, `.cache/`, or `XDG_CACHE` across all
  20 cycles returned nothing — no temp files, no cache writes, from either
  the `ashpd` portal calls or the PipeWire capture path.

## Decision

- No mitigation needed for capture latency — negotiate the `ScreenCast`
  session at first hotkey press (not at app startup) is fine; p95=200ms is
  well inside NFR-07/08 budgets with room to spare.
- `hamnava-platform-wayland`'s C4 implementation should follow this
  spike's pattern: bounded single-shot `process` callback that calls
  `mainloop.quit()` once a frame is captured, not a persistent stream — no
  reason to hold PipeWire resources open between captures.
- Reuse `restore_token` across the app's lifetime (persisted, not just
  in-process) so only the very first capture after install/grant pays the
  consent-dialog cost.
- AC-0.6 is satisfied for the KDE/portal path as tested — no known
  temp-file risk to escalate to the threat model from this spike.

## Still open

- Hyprland, GNOME 48, Sway legs of the S5 matrix not run.
- X11 `xcap`/XShm comparison (spike doc step 6, informing which backend
  `hamnava-platform-x11` defaults to) not run — no X11 environment
  available this round.
- Frame data was validated by byte count and negotiated dimensions
  matching exactly, not by visual inspection of decoded pixels — full
  RGBA byte-order correctness (vs. e.g. BGRx) wasn't verified, since it
  wasn't needed to answer this spike's two actual questions (latency,
  file writes).

## Consequences

- No PRD §6.3 tier revision — C4 confirmed available and fast on KDE, no
  surprises.
- Phase 1 can implement C4 directly against the pattern in
  `s5_screencast_capture.rs`: single-shot capture, `restore_token` reuse,
  no temp files.
- The pixel-format byte-order question (RGBA vs BGRx vs other) is a
  follow-up for whoever implements C4 for real — check
  `SPA_FORMAT_VIDEO_format`'s negotiated value (not just size) before
  assuming byte order.
