//! Panel window: the pet — a small, always-visible, draggable sprite.
//! On Linux Wayland compositors implementing `wlr-layer-shell` it uses
//! gtk-layer-shell with the `Layer::Overlay`/`KeyboardMode::None`
//! configuration proven visible by `tools/bench/src/bin/s1_pet_follow.rs`
//! (see `docs/notes/linux-panel-layer-shell-investigation.md`); everywhere
//! else it falls back to an ordinary always-on-top undecorated window.
use super::pet_geometry::{place_window, sprite_from_window, to_logical_i32, PetLayout};
use hamnava_core::Config;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

/// Stand-in monitor bound when no monitor can be found.
pub const UNBOUNDED_SCREEN: u32 = 2_000_000_000;

/// Displayed sprite position `(x, y)` in logical pixels. Truth on both paths;
/// refreshed from the OS only by `save_pet_position` (native-drag platforms).
pub struct PetPosition(pub std::sync::Mutex<(i32, i32)>);

/// Whether the panel window is running on gtk-layer-shell. Set once at
/// startup; read by `bridge::commands::pet_uses_layer_shell` so the
/// frontend can choose its drag strategy.
pub struct LayerShellActive(pub bool);

/// Snapshot taken when a gtk-layer-shell drag begins.
///
/// The frontend sends pointer offsets measured from the drag's fixed
/// grab point, not frame-to-frame deltas: GTK's viewport-relative
/// pointer coordinates shift as the window itself moves in response to
/// earlier deltas in the same drag, so naive per-frame diffing
/// (`movementX`) fights itself and produces lag or jitter. Measuring
/// every event against one fixed origin avoids that feedback loop. The
/// session also caches the monitor size so per-event handling does no
/// monitor queries.
#[derive(Debug, Clone, Copy)]
pub struct DragSession {
    /// Displayed sprite position when the drag began.
    pub origin: (i32, i32),
    /// Logical size of the monitor the pet is on.
    pub screen: (u32, u32),
}

/// The active drag's [`DragSession`], `None` when no drag is in progress.
pub struct DragOrigin(pub std::sync::Mutex<Option<DragSession>>);

/// Whether the chat bar was open at the last `pet_layout` report; used to
/// grab keyboard focus only on the closed→open transition.
pub struct TypingState(pub std::sync::atomic::AtomicBool);

/// Current content layout of the pet window; see [`PetLayout`].
pub struct PetLayoutState(pub std::sync::Mutex<PetLayout>);

/// Hides the pet window from every screen capture, unless shown on purpose (Windows only).
#[cfg(target_os = "windows")]
fn exclude_from_capture(window: &tauri::WebviewWindow) {
    if !super::capture_protected() {
        tracing::info!("the pet is visible to screen capture");
        return;
    }
    match window.hwnd() {
        Ok(hwnd) => {
            if let Err(err) = hamnava_platform_windows::exclude_from_capture(hwnd.0 as isize) {
                tracing::warn!(%err, "could not hide the pet from screen capture");
            } else {
                tracing::info!("pet window excluded from screen capture");
            }
        }
        Err(err) => tracing::warn!(%err, "pet window has no HWND"),
    }
}

/// Creates the panel (pet) window, placed per `config.panel`.
///
/// # Errors
///
/// Returns a `tauri::Error` if window creation fails.
pub fn create_panel_window(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    let config_path = hamnava_core::config_path();
    let config = match hamnava_core::load_config(&config_path) {
        Ok(config) => config,
        Err(err) => {
            tracing::warn!(
                path = %config_path.display(),
                %err,
                "failed to load panel configuration; using defaults"
            );
            Config::default()
        }
    };
    tracing::info!(
        anchor = %config.panel.anchor,
        width = config.panel.width,
        height = config.panel.height,
        "building pet WebView window"
    );

    // The first overlay: the ones built after it read this too.
    super::show_in_captures(app, config.panel.show_in_captures);

    let sprite = config.panel.sprite();
    app.manage(TypingState(std::sync::atomic::AtomicBool::new(false)));
    let layout = PetLayout::idle(sprite);
    app.manage(PetLayoutState(std::sync::Mutex::new(layout)));

    let builder = WebviewWindowBuilder::new(app, "panel", WebviewUrl::App("index.html".into()))
        .additional_browser_args(super::BROWSER_ARGS)
        .title("Hamnava Pet")
        .inner_size(
            f64::from(layout.window_width()),
            f64::from(layout.window_height()),
        )
        .transparent(true)
        .shadow(false) // else Windows outlines the transparent window
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .on_navigation(navigation_allowed)
        .skip_taskbar(true)
        .visible(false)
        .on_page_load(|window, payload| {
            tracing::info!(
                window = %window.label(),
                event = ?payload.event(),
                url = %payload.url(),
                "panel page-load event"
            );
        });

    tracing::info!("calling Tauri WebView builder for pet window");
    let window = builder.build().map_err(|err| {
        tracing::error!(%err, "pet WebView window build failed");
        err
    })?;
    tracing::info!("pet WebView window built; configuring placement");
    #[cfg(target_os = "macos")]
    super::macos::configure_overlay(&window);

    // Diagnostic: the pet window can't easily take focus for F12, so
    // `HAMNAVA_DEVTOOLS=1` opens its inspector at startup (debug builds).
    #[cfg(debug_assertions)]
    if std::env::var_os("HAMNAVA_DEVTOOLS").is_some() {
        window.open_devtools();
    }

    // The pet must never appear in its own screenshots.
    #[cfg(target_os = "windows")]
    exclude_from_capture(&window);

    // Start sprite-sized. Frontend layout reports grow the window around
    // this sprite position as controls and replies become visible.
    let sprite_pos = resolve_initial_position(&window, &config);
    let (screen_width, screen_height) =
        screen_size(&window).unwrap_or((UNBOUNDED_SCREEN, UNBOUNDED_SCREEN));
    let (initial_x, initial_y) = place_window(layout, sprite_pos, screen_width, screen_height);
    app.manage(PetPosition(std::sync::Mutex::new(sprite_from_window(
        layout,
        (initial_x, initial_y),
    ))));
    app.manage(DragOrigin(std::sync::Mutex::new(None)));

    #[cfg(target_os = "linux")]
    {
        let wayland_display = std::env::var_os("WAYLAND_DISPLAY");
        let layer_shell_supported = wayland_display.is_some() && gtk_layer_shell::is_supported();
        tracing::info!(
            wayland_display = ?wayland_display,
            layer_shell_supported,
            "selected pet placement backend"
        );
        // The GNOME extension places the pet like layer-shell does: the app
        // tracks the position, because Wayland never reports it back.
        app.manage(LayerShellActive(
            layer_shell_supported || super::gnome_shell(),
        ));
        if layer_shell_supported {
            apply_layer_shell(&window, initial_x, initial_y);
        } else {
            position_fallback(&window, initial_x, initial_y);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        app.manage(LayerShellActive(false));
        position_fallback(&window, initial_x, initial_y);
    }

    tracing::info!("showing pet window");
    window.show().map_err(|err| {
        tracing::error!(%err, "pet window show failed");
        err
    })?;
    tracing::info!("pet window show completed");
    Ok(window)
}

/// Finds a monitor to place the pet against.
///
/// `primary_monitor()` returns `None` on every GDK Wayland session —
/// GDK's Wayland backend has no concept of a primary monitor, on KDE as
/// much as GNOME — so it can't be the only source here. Falls back to
/// the monitor currently under the window, then to the first available
/// monitor.
pub fn resolve_monitor(window: &tauri::WebviewWindow) -> Option<tauri::Monitor> {
    window
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| window.current_monitor().ok().flatten())
        .or_else(|| {
            window
                .available_monitors()
                .ok()
                .and_then(|monitors| monitors.into_iter().next())
        })
}

/// Converts a physical pixel length to logical pixels at `scale`.
/// Monitor dimensions are always small (well under `u32::MAX`) and
/// non-negative, so the truncating/sign-losing cast is safe here.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn to_logical(physical: u32, scale: f64) -> u32 {
    (f64::from(physical) / scale).round() as u32
}

/// Logical size of the monitor the pet is on, if one can be found.
pub fn screen_size(window: &tauri::WebviewWindow) -> Option<(u32, u32)> {
    let monitor = resolve_monitor(window)?;
    let scale = monitor.scale_factor();
    let physical = monitor.size();
    Some((
        to_logical(physical.width, scale),
        to_logical(physical.height, scale),
    ))
}

/// Pure core of [`position_known`].
pub const fn position_known_for(layer_shell: bool, wayland_session: bool) -> bool {
    layer_shell || !wayland_session
}

/// Whether the pet's on-screen position is knowable: always for
/// layer-shell (tracked in `PetPosition`) and for X11/Windows/macOS
/// windows (read from the OS); never for a plain Wayland window, whose
/// compositor doesn't expose it — reading it there yields garbage.
pub fn position_known(layer_shell: bool) -> bool {
    let wayland = cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some();
    position_known_for(layer_shell, wayland)
}

/// Reads the displayed sprite position back from the OS (native-drag
/// platforms), falling back to `tracked` when the OS can't report it.
pub fn sprite_position_from_os(
    window: &tauri::WebviewWindow,
    layout: PetLayout,
    tracked: (i32, i32),
    layer_shell: bool,
) -> (i32, i32) {
    if layer_shell || !position_known(false) {
        return tracked;
    }
    match (window.outer_position(), window.scale_factor()) {
        (Ok(pos), Ok(scale)) => sprite_from_window(
            layout,
            (to_logical_i32(pos.x, scale), to_logical_i32(pos.y, scale)),
        ),
        _ => tracked,
    }
}

/// Resizes the pet window to `layout` and moves it to `window_pos`
/// (logical pixels). On Linux the size goes through GTK's size request
/// because tao's `resize` is ignored for non-resizable GTK windows; on
/// layer-shell the position is the anchor margin.
pub fn apply_placement(window: &tauri::WebviewWindow, layout: PetLayout, window_pos: (i32, i32)) {
    let (width, height) = (layout.window_width(), layout.window_height());
    #[cfg(target_os = "linux")]
    {
        if let Ok(gtk_window) = window.gtk_window() {
            use gtk::prelude::WidgetExt;
            gtk_window.set_size_request(
                i32::try_from(width).unwrap_or(i32::MAX),
                i32::try_from(height).unwrap_or(i32::MAX),
            );
        }
    }
    let size = tauri::LogicalSize::new(f64::from(width), f64::from(height));
    if let Err(err) = window.set_size(size) {
        tracing::warn!(%err, "pet resize failed");
    }
    move_pet(window, window_pos);
}

/// Moves the pet window's top-left to logical `window_pos`: anchor margins on
/// layer-shell, otherwise an ordinary (GNOME-extension-aware) move.
pub fn move_pet(window: &tauri::WebviewWindow, window_pos: (i32, i32)) {
    #[cfg(target_os = "linux")]
    if let Ok(gtk_window) = window.gtk_window() {
        use gtk_layer_shell::{Edge, LayerShell};
        if gtk_window.is_layer_window() {
            gtk_window.set_layer_shell_margin(Edge::Left, window_pos.0);
            gtk_window.set_layer_shell_margin(Edge::Top, window_pos.1);
            return;
        }
    }
    let position = tauri::LogicalPosition::new(f64::from(window_pos.0), f64::from(window_pos.1));
    if let Err(err) = super::place(window, position) {
        tracing::warn!(%err, "pet reposition failed");
    }
}

/// Whether a `pet_layout` report starts typing (bar just opened), as
/// opposed to repeating it — only the former may take keyboard focus, or
/// every streamed reply chunk would steal focus back from other apps.
pub const fn typing_started(was_typing: bool, typing: bool) -> bool {
    typing && !was_typing
}

/// Whether the pet webview may navigate to `url`: only the bundled app and
/// the local dev server. Anything else (e.g. a link in a model reply) would
/// replace the pet with a remote page.
pub fn navigation_allowed(url: &tauri::Url) -> bool {
    matches!(
        (url.scheme(), url.host_str()),
        ("tauri" | "asset", _)
            | (
                "http" | "https",
                Some("tauri.localhost" | "localhost" | "127.0.0.1")
            )
    )
}

/// Lets the pet window take keystrokes while the chat bar is open: on
/// layer-shell, switches keyboard mode between `OnDemand` and `None`;
/// elsewhere, focuses the window when `focus` is set (see
/// [`typing_started`]).
pub fn set_typing(window: &tauri::WebviewWindow, layer_shell: bool, typing: bool, focus: bool) {
    #[cfg(target_os = "linux")]
    {
        // GNOME's extension path also counts as `layer_shell`, but its window is not a layer surface.
        let gtk_window = window.gtk_window().ok().filter(|gtk_window| {
            layer_shell && gtk_layer_shell::LayerShell::is_layer_window(gtk_window)
        });
        if let Some(gtk_window) = gtk_window {
            use gtk_layer_shell::{KeyboardMode, LayerShell};
            gtk_window.set_keyboard_mode(if typing {
                KeyboardMode::OnDemand
            } else {
                KeyboardMode::None
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = layer_shell;
    let _ = window.set_focusable(typing);
    if typing && focus {
        let _ = window.set_focus();
    }
}

/// Resolves where the pet should start: the saved `(x, y)` if the user
/// has dragged it before, otherwise the corner default for
/// `config.panel.anchor` — either way, clamped to the resolved monitor
/// so a stale saved position (from a since-changed display setup) can't
/// place the pet off-screen. `config.panel.x/y`/`width`/`height` are
/// logical pixels, so the monitor's physical size is converted before
/// use.
fn resolve_initial_position(window: &tauri::WebviewWindow, config: &Config) -> (i32, i32) {
    let Some(monitor) = resolve_monitor(window) else {
        tracing::warn!("pet window could not find any monitor; defaulting to (0, 0)");
        return (0, 0);
    };
    let scale = monitor.scale_factor();
    let physical = monitor.size();
    let screen_width = to_logical(physical.width, scale);
    let screen_height = to_logical(physical.height, scale);
    let size = config.panel.sprite();
    let (x, y) = match (config.panel.x, config.panel.y) {
        (Some(x), Some(y)) => (x, y),
        _ => default_corner_position(&config.panel.anchor, size, screen_width, screen_height, 16),
    };
    clamp_to_monitor(x, y, size, screen_width, screen_height)
}

#[cfg(target_os = "linux")]
fn apply_layer_shell(window: &tauri::WebviewWindow, x: i32, y: i32) {
    use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

    tracing::info!("configuring pet window with gtk-layer-shell");
    let Ok(gtk_window) = window.gtk_window() else {
        tracing::warn!("could not obtain gtk window handle, falling back to plain window");
        position_fallback(window, x, y);
        return;
    };

    // `init_layer_shell` must run before the window is realized (i.e.
    // before `create_panel_window`'s deferred `show()` call); this
    // function only runs from that call site, ahead of `show()`.
    gtk_window.init_layer_shell();
    gtk_window.set_layer(Layer::Overlay);
    gtk_window.set_keyboard_mode(KeyboardMode::None);
    gtk_window.set_anchor(Edge::Top, true);
    gtk_window.set_anchor(Edge::Left, true);
    gtk_window.set_exclusive_zone(0);
    gtk_window.set_layer_shell_margin(Edge::Left, x);
    gtk_window.set_layer_shell_margin(Edge::Top, y);
    tracing::info!(x, y, "gtk-layer-shell pet window configured");
}

fn position_fallback(window: &tauri::WebviewWindow, x: i32, y: i32) {
    // Non-Wayland (X11), or a Wayland compositor without wlr-layer-shell
    // support (e.g. GNOME/Mutter): a plain always-on-top window,
    // positioned absolutely. `x`/`y` are logical pixels.
    let position = tauri::LogicalPosition::new(f64::from(x), f64::from(y));
    tracing::info!(x, y, "positioning pet window with non-layer-shell fallback");
    if let Err(err) = super::place(window, position) {
        tracing::warn!(%err, "pet fallback position failed");
    }
}

/// Clamps a candidate top-left `(x, y)` so a `size`×`size` window stays
/// fully within a `monitor_width`×`monitor_height` screen. Saturates
/// rather than panicking when the monitor is smaller than the window
/// (per CLAUDE.md's untrusted-arithmetic rule) — the window may still
/// exceed the monitor in that case, but the call never panics and never
/// returns a negative offset.
pub fn clamp_to_monitor(
    x: i32,
    y: i32,
    size: u32,
    monitor_width: u32,
    monitor_height: u32,
) -> (i32, i32) {
    super::pet_geometry::clamp_rect(x, y, size, size, monitor_width, monitor_height)
}

/// Computes the first-launch `(x, y)` for `anchor` against a
/// `monitor_width`×`monitor_height` screen, `margin` px from the
/// relevant edge(s). An unrecognized anchor falls back to
/// `bottom-right`, matching the documented default (§5.5).
pub fn default_corner_position(
    anchor: &str,
    size: u32,
    monitor_width: u32,
    monitor_height: u32,
    margin: u32,
) -> (i32, i32) {
    let (x, y) = match anchor {
        "top-left" => (margin, margin),
        "top-right" => (
            monitor_width.saturating_sub(size.saturating_add(margin)),
            margin,
        ),
        "bottom-left" => (
            margin,
            monitor_height.saturating_sub(size.saturating_add(margin)),
        ),
        _ => (
            monitor_width.saturating_sub(size.saturating_add(margin)),
            monitor_height.saturating_sub(size.saturating_add(margin)),
        ),
    };
    (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::{
        clamp_to_monitor, default_corner_position, navigation_allowed, position_known_for,
        typing_started,
    };

    #[test]
    fn clamp_pulls_a_negative_position_back_on_screen() {
        assert_eq!(clamp_to_monitor(-50, -50, 96, 1920, 1080), (0, 0));
    }

    #[test]
    fn clamp_pulls_an_overflowing_position_back_on_screen() {
        assert_eq!(clamp_to_monitor(2000, 2000, 96, 1920, 1080), (1824, 984));
    }

    #[test]
    fn clamp_leaves_an_in_bounds_position_untouched() {
        assert_eq!(clamp_to_monitor(100, 100, 96, 1920, 1080), (100, 100));
    }

    #[test]
    fn clamp_never_panics_on_a_monitor_smaller_than_the_window() {
        assert_eq!(clamp_to_monitor(10, 10, 200, 100, 100), (0, 0));
    }

    #[test]
    fn default_corner_position_covers_all_four_corners() {
        assert_eq!(
            default_corner_position("top-left", 96, 1920, 1080, 16),
            (16, 16)
        );
        assert_eq!(
            default_corner_position("top-right", 96, 1920, 1080, 16),
            (1808, 16)
        );
        assert_eq!(
            default_corner_position("bottom-left", 96, 1920, 1080, 16),
            (16, 968)
        );
        assert_eq!(
            default_corner_position("bottom-right", 96, 1920, 1080, 16),
            (1808, 968)
        );
    }

    #[test]
    fn default_corner_position_falls_back_to_bottom_right_for_unknown_anchor() {
        assert_eq!(
            default_corner_position("center", 96, 1920, 1080, 16),
            default_corner_position("bottom-right", 96, 1920, 1080, 16)
        );
    }

    #[test]
    fn layer_shell_position_is_always_known() {
        assert!(position_known_for(true, true));
        assert!(position_known_for(true, false));
    }

    #[test]
    fn plain_wayland_window_position_is_unknown() {
        assert!(!position_known_for(false, true));
    }

    #[test]
    fn x11_windows_and_macos_positions_are_known() {
        assert!(position_known_for(false, false));
    }

    #[test]
    fn focus_is_requested_only_when_typing_starts() {
        assert!(typing_started(false, true));
        assert!(!typing_started(true, true));
        assert!(!typing_started(true, false));
        assert!(!typing_started(false, false));
    }

    #[test]
    fn app_and_dev_server_urls_may_load_in_the_pet() {
        for url in [
            "tauri://localhost/index.html",
            "http://tauri.localhost/",
            "http://localhost:1420/",
            "http://127.0.0.1:1420/",
        ] {
            let parsed: tauri::Url = url.parse().expect("valid url");
            assert!(navigation_allowed(&parsed), "{url}");
        }
    }

    #[test]
    fn remote_urls_may_not_replace_the_pet() {
        for url in [
            "https://example.com/",
            "http://evil.test/",
            "https://localhost.evil.test/",
        ] {
            let parsed: tauri::Url = url.parse().expect("valid url");
            assert!(!navigation_allowed(&parsed), "{url}");
        }
    }
}
