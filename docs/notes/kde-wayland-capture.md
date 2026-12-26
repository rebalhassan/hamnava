# Testing capture and snip on KDE Wayland

## Prerequisites

Run Hamnava inside the VM's KDE Plasma Wayland desktop session, not over SSH.
`echo "$XDG_SESSION_TYPE"` should print `wayland`.

Install the normal Tauri Linux build dependencies plus PipeWire development
headers, pkg-config and libclang (the Rust PipeWire bindings use bindgen).

Examples for the additional build dependencies:

```bash
# Debian / Ubuntu
sudo apt install libpipewire-0.3-dev libspa-0.2-dev libclang-dev pkg-config

# Fedora
sudo dnf install pipewire-devel clang-devel pkgconf-pkg-config
```

The VM also needs PipeWire, a working session manager (usually WirePlumber),
`xdg-desktop-portal`, and `xdg-desktop-portal-kde`. These normally come with
Plasma. Restart the desktop session after installing the portal backend.

## Try the app

```bash
cd apps/hamnava-desktop
npm run tauri -- dev
```

1. Click the scissors button in the chat panel.
2. In KDE's screen-sharing dialog, choose **one screen** and allow sharing.
3. Hamnava freezes that screen into its existing fullscreen snip overlay.
4. Drag a rectangle. Check the thumbnail, then ask a question about it.
5. Repeat; Hamnava keeps the portal's restore token in memory for subsequent
   snips. KDE can still require confirmation according to its permission policy.
6. Press Escape in the snip overlay to cancel. Cancel KDE's sharing dialog too;
   it should report a capture error without opening an overlay.
7. Click scissors repeatedly while the sharing dialog is open; only one capture
   attempt should run. Try again after cancellation.

Screenshots are CPU-mapped RGBA data in memory, never temporary screenshot files.
The PipeWire stream is released and the portal session closed after one frame.
Screen selection has a 120-second timeout; frame acquisition has a ten-second
limit. The existing crop/discard path zeroizes its held frame.

KDE selects the source monitor, not Hamnava's pointer position. The overlay
still uses the existing fullscreen window placement, so for the first VM test
use a single monitor. Multi-monitor placement and per-window exclusion are not
implemented for Wayland. The capture may include Hamnava itself. X11 capture
remains unimplemented. Synchronous capability probing remains conservative;
actual availability is determined when the portal is called.

## Live backend test

Run explicitly from a terminal in the VM desktop session (opens portal consent):

```bash
cargo test -p hamnava-platform-wayland captures_real_frame -- --ignored --nocapture
```

The test captures twice using one restore-token state and checks frame dimensions
and packed RGBA length. It does not test overlay placement or GPU/VM rendering;
use the app checklist above for those. Ordinary tests do not open consent dialogs.

If capture fails, check `systemctl --user status pipewire wireplumber
xdg-desktop-portal xdg-desktop-portal-kde` and the user journal. Service names can
vary by distribution. A stopped stream or unsupported/unmapped buffer returns
an error rather than hanging. A screen-sharing picker is expected: Wayland does
not permit silent global screenshots.
