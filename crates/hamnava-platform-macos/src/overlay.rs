//! Window behaviour `tao` does not expose.
use objc2::runtime::NSObjectProtocol as _;
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSScreen, NSStatusWindowLevel, NSWindowCollectionBehavior, NSWindowLevel,
};

/// The level overlays sit at. macOS pushes a window below the menu bar unless
/// it is above the menu bar's level, and the notches hang from the screen edge.
///
/// shortcut: with a camera housing on any screen, overlays stay below the menu
/// bar on all of them, where the housing cannot hide them; decide per screen
/// once this can be tried on such a Mac.
fn overlay_level(main_thread: MainThreadMarker) -> Option<NSWindowLevel> {
    let housing = NSScreen::screens(main_thread).iter().any(|screen| {
        // `safeAreaInsets` is macOS 12 and later; the app runs on 11.
        screen.respondsToSelector(sel!(safeAreaInsets)) && screen.safeAreaInsets().top > 0.0
    });
    (!housing).then_some(NSStatusWindowLevel)
}

/// Keeps this app's floating windows on top: above the menu bar, over other
/// apps' fullscreen Spaces, and in place when the desktop is shown.
///
/// Applies to every window above the normal level, which here means the
/// overlays. Returns `false`, changing nothing, off the main thread.
///
/// # Examples
/// ```no_run
/// let applied = hamnava_platform_macos::overlay::keep_overlays_on_top();
/// # let _ = applied;
/// ```
#[must_use]
pub fn keep_overlays_on_top() -> bool {
    let Some(main_thread) = MainThreadMarker::new() else {
        return false;
    };
    let level = overlay_level(main_thread);
    for window in &NSApplication::sharedApplication(main_thread).windows() {
        if window.level() > 0 {
            window.setCollectionBehavior(
                window.collectionBehavior()
                    | NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    // Without it a click on the wallpaper sweeps the pet away.
                    | NSWindowCollectionBehavior::Stationary,
            );
            if let Some(level) = level.filter(|level| window.level() < *level) {
                window.setLevel(level);
            }
        }
    }
    true
}
