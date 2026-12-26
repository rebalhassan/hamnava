# Hamnava on Fedora GNOME (Wayland)

GNOME's compositor (Mutter) gives apps no global cursor, no window list and no
way to place or raise their own windows, and it has no `wlr-layer-shell`.
Hamnava ships a small GNOME Shell extension
(`crates/hamnava-platform-wayland/gnome-extension/`, UUID
`hamnava@com.rebal.hamnava`) that exposes exactly those over D-Bus
(`com.rebal.hamnava.Shell`). It only moves, raises or hides windows owned by
the calling process, and never reads window contents.

## Install

```bash
cd apps/hamnava-desktop && npm ci && npm run tauri -- build --bundles rpm
sudo dnf install ../../target/release/bundle/rpm/hamnava-*.rpm
```

1. Launch Hamnava from Activities. On first run it writes the extension to
   `~/.local/share/gnome-shell/extensions/hamnava@com.rebal.hamnava/`, runs
   `gnome-extensions enable`, and writes a hidden
   `~/.local/share/applications/com.rebal.hamnava.desktop` (the portal app id).
2. **Log out and back in.** GNOME loads new extensions only at login.
3. Check: `gnome-extensions info hamnava@com.rebal.hamnava` shows
   `Enabled: Yes`, `State: ACTIVE`.

Until step 2, Hamnava behaves as it did before (no cursor follow, no window
list, pet not kept on top), and the startup capability report says
"log out and back in to finish installing GNOME integration".

## Quick D-Bus check

```bash
gdbus call --session -d com.rebal.hamnava.Shell -o /com/rebal/hamnava/Shell \
  -m com.rebal.hamnava.Shell.GetPointer
```

## QA checklist (workstation)

Run with the extension active. Record pass/fail and notes next to each item.

| # | Check | Expected | Result |
|---|---|---|---|
| 1 | Startup log `platform capability report` | Overlay, pointer, hotkey, capture, input, launch all `Available` | |
| 2 | Pet idle, move the mouse | Pet trails the cursor, stays above a maximised Firefox | |
| 3 | Quick side-to-side wiggle; double-click | Wiggle detaches; double-click re-attaches | |
| 4 | Drag the pet and drop it | Moves smoothly, stays where dropped | |
| 5 | Snip | Covers the whole monitor, on top | |
| 6 | Ask the agent to point at something | Draw overlay lines up with the target, clicks pass through | |
| 7 | "what's on my screen?" | The pet is absent from the captured image and reappears within a second | |
| 8 | Agent: "switch to Files" | Nautilus gets focus | |
| 9 | Move the mouse while the agent drives | The run pauses | |
| 10 | Global hotkey, from the app menu launch and from `npm run tauri -- dev` | Opens the chat bar | |
| 11 | Two agent runs in one app session | One RemoteDesktop consent dialog, not two | |
| 12 | Restart Hamnava, run the agent | Consent is asked again | |
| 13 | 125% fractional scaling: repeat 2 and 6 | Pet tracks the real cursor; overlay still lines up | |
| 14 | `gnome-extensions disable hamnava@com.rebal.hamnava` mid-run | No crash; agent run pauses; no log storm | |

If an overlay stays below the top bar (item 5 or 6), note it: the fix is to
make that window fullscreen instead of placed.

## Known limits

- **Primary monitor only.** Pointer samples off the primary monitor report
  monitor `1`, which makes the agent pause safely; overlays always use the
  primary monitor (`shortcut:` comments in `shell.rs` and `lib.rs`).
- **No accessibility (AT-SPI) yet.** `click_on` by control name and
  password-field detection fall back to vision, unlike Windows (UIA).
- Hamnava's windows blink out for each screenshot (hidden ~50 ms plus the
  frame time). Windows excludes them from captures without hiding them.
- The extension declares GNOME Shell 50 and 51. After a GNOME upgrade it stops
  loading until `shell-version` in `metadata.json` is bumped and tested.
- Any unsandboxed app in your session can read the pointer and window list
  through the extension, as on X11. Flatpak apps cannot reach it.
