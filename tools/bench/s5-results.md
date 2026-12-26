# S5 results — C4 screen capture frame grab, no disk writes

Full writeup: `docs/adr/0005-c4-screen-capture.md`.
Binary: `tools/bench/src/bin/s5_screencast_capture.rs`.

```
cargo run --bin s5_screencast_capture single
cargo run --bin s5_screencast_capture cycles 20

# strace verification (AC-0.6): zero unexpected file opens is the bar.
strace -f -e trace=open,openat,creat,unlink \
  -o /tmp/s5-strace.log \
  ./target/debug/s5_screencast_capture cycles 20
grep -E '/tmp/|XDG_CACHE|\.cache/' /tmp/s5-strace.log   # expect: only the strace log itself
```

## 20-cycle run, KDE Plasma 6 (Wayland), 2026-09-17

| Cycle | Capture latency (PipeWire connect → first frame) | Wall latency (portal negotiation → first frame) | Frame bytes | Video size |
|---|---|---|---|---|
| 1 (cold, consent dialog) | 87.5ms | 2.91s | 4,096,000 | 1280×800 |
| 2 | 81.9ms | 374.9ms | 4,096,000 | 1280×800 |
| 3 | 103.0ms | 507.8ms | 4,096,000 | 1280×800 |
| 4 | 200.2ms | 475.9ms | 4,096,000 | 1280×800 |
| 5–20 | 75–174ms | 263–841ms | 4,096,000 (all) | 1280×800 (all) |

**Capture latency (our code only) across all 20 cycles: p50=125ms,
p95=200ms.** Frame size is constant (`1280×800×4` bytes — 4 bytes/pixel,
consistent with a raw RGBA/BGRx format) and consistent across every cycle.

**restore_token persistence: confirmed working.** Cycle 1's wall time
(2.91s) reflects the consent dialog + human interaction; cycles 2–20 never
show that gap again (263ms–841ms wall time throughout, no dialog wait) —
the in-process `restore_token` reuse from cycle 1 onward skips re-consent
exactly as the spike doc's method step 1 wanted.

## strace file-write verification (AC-0.6)

**Passed.** `strace -f -e trace=open,openat,creat,unlink` wrapping a full
20-cycle run, grepped for `/tmp/`, `.cache/`, `XDG_CACHE`: **zero matches.**
No temp files, no cache writes, across either the `ashpd` portal D-Bus
calls or the PipeWire capture path, over all 20 cycles.

## Still open

- Hyprland, GNOME 48, Sway legs of the S5 matrix not run.
- X11 `xcap`/XShm comparison (spike doc step 6) not run — no X11 test
  environment available this round.
