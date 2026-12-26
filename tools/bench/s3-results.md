# S3 results — C3 global hotkey

Full writeup: `docs/adr/0003-c3-hotkey-strategy.md`.
Binary: `tools/bench/src/bin/s3_global_hotkey.rs`.

```
cargo run --bin s3_global_hotkey portal
cargo run --bin s3_global_hotkey socket-listen      # fallback: terminal 1
cargo run --bin s3_global_hotkey trigger press      # fallback: terminal 2
```

| Compositor | Portal available | Press/release fidelity | Measured latency | Notes |
|---|---|---|---|---|
| KDE Plasma 6 (Wayland) | Yes | **Pass** — distinct `Activated`/`Deactivated` for one hold, hold duration matched actual hold (~2s) | not measured | |
| Hyprland | Not run | — | — | |
| GNOME 48 | Not run | — | — | unverified per spike doc — recent portal support |
| Sway / river | N/A (no portal) | socket fallback confirmed mechanically (multiple client connections received correctly) | n/a | `bindsym` compositor-config integration not yet run end-to-end |

**Verdict:** KDE confirmed working, no surprises. Socket fallback mechanics
work; the real Sway/river validation (actual `bindsym` recipe wired into a
running compositor) is still open.
