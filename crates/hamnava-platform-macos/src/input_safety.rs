//! Decides whether the focused field is safe to type into. Reads roles only,
//! never a field's contents, and never logs a title.
//!
//! `NonPassword` is the only answer that lets typing through, so everything
//! that fails, times out, or changes while being read is `Unknown`. A focused
//! container is `NoField`: it allows clicks, never keys.
use hamnava_platform::InputSensitivity;

const SECURE_FIELD: &str = "AXSecureTextField";

/// Roles that mean the app did not say what inside them has focus. Chromium
/// and Electron apps can do this until something turns their accessibility on.
const UNRESOLVED: [&str; 8] = [
    "",
    "AXApplication",
    "AXGroup",
    "AXScrollArea",
    "AXSheet",
    "AXUnknown",
    "AXWebArea",
    "AXWindow",
];

/// The sensitivity of a focused element with this role and subrole, while
/// macOS secure input (which password fields turn on) is on or off.
fn classify(role: Option<&str>, subrole: Option<&str>, secure_input: bool) -> InputSensitivity {
    if secure_input || role == Some(SECURE_FIELD) || subrole == Some(SECURE_FIELD) {
        return InputSensitivity::Password;
    }
    match role {
        Some(role) if !UNRESOLVED.contains(&role) => InputSensitivity::NonPassword,
        Some(_) => InputSensitivity::NoField,
        None => InputSensitivity::Unknown,
    }
}

#[cfg(target_os = "macos")]
pub use native::{secure_input_on, snapshot};

#[cfg(target_os = "macos")]
mod native {
    use std::time::{Duration, Instant};

    use accessibility_sys::{
        kAXFocusedUIElementAttribute, kAXFocusedWindowAttribute, kAXRoleAttribute,
        kAXSubroleAttribute, kAXTitleAttribute,
    };
    use hamnava_platform::{
        ForegroundWindowInfo, InputSafetySnapshot, InputSensitivity, PlatformError,
    };

    use super::classify;
    use crate::ax::{frontmost, is_own, require_permission, within, Element};
    use crate::windows_list::{listed, on_screen, Window};

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        /// Returns a Carbon `Boolean`: zero is false.
        fn IsSecureEventInputEnabled() -> u8;
    }

    /// Whether macOS secure input is on, as it is while a password is typed.
    pub fn secure_input_on() -> bool {
        // SAFETY: takes no arguments and only reads a system-wide flag.
        unsafe { IsSecureEventInputEnabled() != 0 }
    }

    // One inspection at a time: a hung app can't pile up blocked threads.
    static QUERY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

    /// The inspection's own limit. One call may overrun it by 250 ms.
    const BUDGET: Duration = Duration::from_millis(500);
    /// When to stop waiting for it; the caller gives up after a second.
    const GIVE_UP: Duration = Duration::from_millis(800);

    fn unknown() -> InputSafetySnapshot {
        InputSafetySnapshot {
            sensitivity: InputSensitivity::Unknown,
            ..InputSafetySnapshot::default()
        }
    }

    /// What has keyboard focus now, `Unknown` unless all of it was verified.
    pub async fn snapshot() -> Result<InputSafetySnapshot, PlatformError> {
        require_permission()?;
        let Ok(permit) = QUERY.try_acquire() else {
            return Ok(unknown());
        };
        let deadline = within(BUDGET);
        let task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut snapshot = unknown();
            if let Err(error) = inspect(&mut snapshot, deadline) {
                // Why input will be refused; the error never holds a title.
                tracing::info!(%error, "input safety: focused field unverified");
            }
            snapshot
        });
        match tokio::time::timeout(GIVE_UP, task).await {
            Ok(Ok(snapshot)) => Ok(snapshot),
            Ok(Err(_)) | Err(_) => Ok(unknown()),
        }
    }

    fn refuse(reason: &str) -> PlatformError {
        PlatformError::Unavailable(reason.into())
    }

    fn focused(owner: &Element) -> Result<Element, PlatformError> {
        owner
            .element(kAXFocusedUIElementAttribute)?
            .ok_or_else(|| refuse("the app reports no focused element"))
    }

    fn read(element: &Element) -> Result<InputSensitivity, PlatformError> {
        let role = element.text(kAXRoleAttribute)?;
        let subrole = element.text(kAXSubroleAttribute)?;
        Ok(classify(
            role.as_deref(),
            subrole.as_deref(),
            secure_input_on(),
        ))
    }

    /// Hash halves, bit for bit: the id is only ever compared.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn focus_id(pid: i32, element: &Element) -> Vec<i32> {
        let hash = element.hash() as u64;
        vec![pid, hash as i32, (hash >> 32) as i32]
    }

    /// Fills `snapshot`, setting its sensitivity only as the very last step, so
    /// an early return always leaves `Unknown`.
    fn inspect(snapshot: &mut InputSafetySnapshot, deadline: Instant) -> Result<(), PlatformError> {
        let Some((pid, app)) = frontmost(deadline)? else {
            snapshot.own_window_focused = true;
            return Ok(());
        };
        let system = Element::system_wide(deadline)?;
        let element = focused(&system)?;
        // One of our panels can take the keyboard without being the front app.
        if is_own(element.pid()?) {
            snapshot.own_window_focused = true;
            return Ok(());
        }
        let windows = on_screen()?;
        let window = app
            .element(kAXFocusedWindowAttribute)?
            .ok_or_else(|| refuse("the app reports no focused window"))?;
        snapshot.window_id = listed(&windows, pid, &window)?.map(Window::id);
        snapshot.foreground = Some(ForegroundWindowInfo {
            title: window.text(kAXTitleAttribute)?,
            app_id: windows
                .iter()
                .find(|window| window.pid == pid)
                .map(|window| window.app.clone()),
        });
        // A panel of another process (a system password prompt, say) can hold
        // the keyboard while the front app still names a field of its own.
        if focused(&app)? != element {
            return Err(refuse("the keyboard focus is outside the front app"));
        }
        let sensitivity = read(&element)?;

        let moved = || refuse("focus moved during inspection");
        if focused(&system)? != element || read(&element)? != sensitivity {
            return Err(moved());
        }
        let still_front = frontmost(deadline)?.is_some_and(|(now, _)| now == pid)
            && app.element(kAXFocusedWindowAttribute)?.as_ref() == Some(&window);
        if !still_front || element.expired() {
            return Err(moved());
        }
        snapshot.focus_id = focus_id(pid, &element);
        snapshot.sensitivity = sensitivity;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[tokio::test]
        #[ignore = "live: focus an empty password field in another app within 5 s; needs Accessibility"]
        async fn live_a_password_field_is_reported() {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let seen = snapshot().await.unwrap();
            assert_eq!(seen.sensitivity, InputSensitivity::Password);
        }

        #[tokio::test]
        #[ignore = "live: focus a plain text field in another app within 5 s; needs Accessibility"]
        async fn live_a_plain_field_is_safe_with_a_stable_identity() {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let first = snapshot().await.unwrap();
            assert_eq!(first.sensitivity, InputSensitivity::NonPassword);
            assert!(first.window_id.is_some());
            assert_eq!(first.focus_id.len(), 3);
            assert_eq!(snapshot().await.unwrap(), first);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InputSensitivity::{NoField, NonPassword, Password, Unknown};

    #[test]
    fn only_a_verified_plain_field_is_non_password() {
        assert_eq!(
            classify(Some("AXTextField"), Some("AXSecureTextField"), false),
            Password
        );
        assert_eq!(classify(Some("AXTextField"), None, true), Password); // system secure input is on
        assert_eq!(classify(Some("AXTextField"), None, false), NonPassword);
        assert_eq!(classify(Some("AXButton"), None, false), NonPassword);
        assert_eq!(classify(None, None, false), Unknown); // query failed or timed out
        assert_eq!(classify(None, Some("AXSecureTextField"), false), Password);
        assert_eq!(classify(Some("AXSecureTextField"), None, false), Password);
    }

    #[test]
    fn a_container_in_place_of_the_focused_field_is_no_field() {
        for role in UNRESOLVED {
            assert_eq!(classify(Some(role), None, false), NoField, "{role}");
            assert_eq!(classify(Some(role), None, true), Password, "{role}");
        }
    }
}
