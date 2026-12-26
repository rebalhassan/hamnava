# Screen drawing verification

- Date: 2026-10-15
- Branch: `feat/screen-drawing`, including the final review fixes below
- Test runner: separate Pi process using `openai-codex/gpt-6-luna`.

## Status

**Implementation and automated checks pass. Windows release validation is NOT complete; this milestone is not cleared for merge/release.** The execution host is Linux (`7.2.10-200.fc44.x86_64`), without an interactive Windows desktop, WebView2, or the required monitor configurations. No Windows performance or input/capture measurements are claimed.

## Automated evidence

| Check | Result |
| --- | --- |
| `cargo test --workspace --all-features --no-fail-fast` | 855 passed, 0 failed, 22 ignored (including doctests) |
| `cargo test --workspace --no-default-features --no-fail-fast` | 840 passed, 0 failed, 21 ignored (including doctests) |
| `cargo check --all-targets` | Pass |
| `cargo clippy --all-targets --all-features -- -D warnings` | Pass; vendored bindgen emits existing dependency warnings |
| `cargo fmt --all -- --check` | Pass |
| `cargo check -p hamnava-platform-windows --all-targets --target x86_64-pc-windows-gnu` | Pass, including compilation of Windows-only monitor tests; not Windows execution |
| `cd apps/hamnava-desktop && npm test` | 241 passed in 29 files |
| `cd apps/hamnava-desktop && npm run build` | TypeScript and Vite pass |
| `cd apps/hamnava-desktop && npm run test:draw` | Real Chromium: 48 corner / 80-character / scale-factor cases, with and without reduced motion |

Coverage includes tool limits, all five shapes, empty clears, policy defaults, platform gating, integer coordinate conversion, nonblocking core event emission, stale generations, listener readiness, normalized SVG geometry, label escaping, DPI-dependent stroke width, replacement during fading, shortest-hold twelve-shape scenes, timer cleanup, and React StrictMode.

Source and Cargo artifacts are isolated from the starter-credits worktree. An earlier shared-target Clippy run encountered stale metadata from the other worktree; verification was rerun with this worktree's own target directory.

## Final source review

A fresh-context `gpt-6.1-sol` review identified two source defects, both reproduced before correction:

- Labels at valid monitor edges were clipped. Labels now measure native SVG glyph bounds once before paint, clamp their placement, and shrink only when larger than the monitor. Component/unit regressions and a real Chromium test cover every corner, 80-character ASCII/CJK labels, scale factors 1 and 2, and reduced motion. No per-frame measurement or React updates were added.
- Non-label shapes accepted unused text longer than the schema's 80-character maximum. Every shape now enforces the same character bound, including multibyte text, with unit and property-based regression tests.

Both regressions were observed RED then GREEN by the `gpt-6-luna` runner. The remaining Important finding is the missing Windows evidence below, not a source defect proven to occur at runtime. No Minor findings were deferred.

## Required Windows evidence — pending

Windows build: **not measured**. GPU: **not measured**. Monitor models, sizes, refresh rates, physical bounds and scale factors: **not measured**.

1. Build, install and launch a release app on Windows:
   `cd apps/hamnava-desktop && npm run tauri -- build`.
2. On both **1080p / 100%** and **4K / 150–200%**, ask:
   “Observe the screen, then draw an arrow to the Start button, circle the clock, and label it 'time'.”
   Record the draw window in WebView2 Performance tools.

| Criterion | Required result | Status / measurement |
| --- | --- | --- |
| Draw-in and fade smoothness | Display refresh rate, no dropped frames, no main-thread task >16 ms during animation | NOT RUN; frame time unavailable |
| First visible stroke | ≤50 ms after the draw event | NOT RUN; latency unavailable |
| Five consecutive drawings | No accumulating DOM nodes or JS heap after fades | NOT RUN; node/heap counts unavailable |
| Focus with subsequent typing | Draw around Notepad, then type hello; text lands in Notepad and its title bar stays active | NOT RUN |
| Click-through | Manual clicks and scrolling reach the app underneath | NOT RUN |
| Capture exclusion | Observe after drawing does not capture the overlay | NOT RUN |
| Mixed DPI | Correct monitor/position and consistent CSS-pixel stroke width on 125% laptop + 100% external | NOT RUN |

If draw-in drops frames, remove the halo and remeasure. If latency exceeds 50 ms, check startup creation and monitor-query timings. If capture exclusion fails on the Windows build, implement and verify hiding around observe before release. **No measured fallback has been applied.**

## Deliberate safety adjustments

- Show/hide operations and generation checks run on the same UI-thread queue, closing a check-then-hide race.
- A guarded startup `draw_ready` handshake retains only the latest scene until the listener is installed. Each delivered drawing still sends one scene event; animation sends no per-frame IPC.
- Empty clears and native delivery failures hide immediately.
- Short holds compress stagger delays so every shape finishes drawing before fading. A new generation remounts its SVG rather than inheriting a previous fade.
- Reduced-motion users get immediate shapes without draw-in or stagger; listener/timer cleanup also handles StrictMode and late subscription resolution.
