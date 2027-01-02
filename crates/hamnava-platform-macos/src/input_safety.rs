//! Decides whether the focused field is safe to type into. Reads roles only,
//! never a field's contents, and never logs a title.
//!
//! `NonPassword` is the only answer that lets typing through, so everything
//! that fails, times out, or changes while being read is `Unknown`. A focused
//! container is `NoField`: it allows clicks, never keys.
use hamnava_platform::{ForegroundWindowInfo, InputSafetySnapshot, InputSensitivity};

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

/// The window in front.
#[derive(Debug, Clone)]
struct Front {
    window_id: Option<String>,
    info: ForegroundWindowInfo,
}

/// What has the keyboard.
#[derive(Debug, Clone)]
enum Keyboard {
    /// Something of Hamnava itself.
    Own,
    Field {
        focus_id: Vec<i32>,
        sensitivity: InputSensitivity,
    },
}

/// Puts together what was found out. The window in front is told even when no field
/// could be verified: an app can report no focused element, as browsers do until
/// something reads their controls, and it is in front all the same. Nothing can be
/// typed or clicked then, as the field is not `NonPassword` or `NoField`.
fn snapshot_of(
    front: Option<Front>,
    keyboard: Option<Keyboard>,
    secure_input: bool,
) -> InputSafetySnapshot {
    let unknown = InputSafetySnapshot {
        sensitivity: InputSensitivity::Unknown,
        ..InputSafetySnapshot::default()
    };
    if matches!(keyboard, Some(Keyboard::Own)) {
        return InputSafetySnapshot {
            own_window_focused: true,
            ..unknown
        };
    }
    let Some(front) = front else {
        return unknown;
    };
    let (focus_id, sensitivity) = match keyboard {
        Some(Keyboard::Field {
            focus_id,
            sensitivity,
        }) => (focus_id, sensitivity),
        // A password is being typed somewhere, maybe in a prompt over this window.
        _ if secure_input => (Vec::new(), InputSensitivity::Password),
        _ => (Vec::new(), InputSensitivity::Unknown),
    };
    InputSafetySnapshot {
        window_id: front.window_id,
        foreground: Some(front.info),
        focus_id,
        sensitivity,
        ..unknown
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

    use super::{classify, snapshot_of, Front, Keyboard};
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
        snapshot_of(None, None, false)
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
            inspect(deadline).unwrap_or_else(|error| {
                unverified(&error);
                unknown()
            })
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

    /// Notes why input will be refused; the error never holds a title.
    fn unverified(error: &PlatformError) {
        tracing::info!(%error, "input safety: focused field unverified");
    }

    fn inspect(deadline: Instant) -> Result<InputSafetySnapshot, PlatformError> {
        let Some((pid, app)) = frontmost(deadline)? else {
            return Ok(snapshot_of(None, Some(Keyboard::Own), false));
        };
        // The window first: many apps report no focused element.
        let found = front(pid, &app);
        let window = found.as_ref().ok().map(|(window, _)| window);
        let keyboard = keyboard(pid, &app, window, deadline);
        let secure_input = secure_input_on();
        Ok(snapshot_of(
            found
                .map_err(|error| unverified(&error))
                .ok()
                .map(|(_, front)| front),
            keyboard.map_err(|error| unverified(&error)).ok(),
            secure_input,
        ))
    }

    /// The window that the app in front works on.
    fn front(pid: i32, app: &Element) -> Result<(Element, Front), PlatformError> {
        let window = app
            .element(kAXFocusedWindowAttribute)?
            .ok_or_else(|| refuse("the app reports no focused window"))?;
        let windows = on_screen()?;
        let front = Front {
            window_id: listed(&windows, pid, &window)?.map(Window::id),
            info: ForegroundWindowInfo {
                title: window.text(kAXTitleAttribute)?,
                app_id: windows
                    .iter()
                    .find(|window| window.pid == pid)
                    .map(|window| window.app.clone()),
            },
        };
        Ok((window, front))
    }

    /// What has the keyboard, once it is sure that `window` of this app is still in
    /// front and that the focus stayed where it was.
    fn keyboard(
        pid: i32,
        app: &Element,
        window: Option<&Element>,
        deadline: Instant,
    ) -> Result<Keyboard, PlatformError> {
        let system = Element::system_wide(deadline)?;
        let element = focused(&system)?;
        // One of our panels can take the keyboard without being the front app.
        if is_own(element.pid()?) {
            return Ok(Keyboard::Own);
        }
        let window = window.ok_or_else(|| refuse("the window in front is not known"))?;
        // A panel of another process (a system password prompt, say) can hold
        // the keyboard while the front app still names a field of its own.
        if focused(app)? != element {
            return Err(refuse("the keyboard focus is outside the front app"));
        }
        let sensitivity = read(&element)?;

        let moved = || refuse("focus moved during inspection");
        if focused(&system)? != element || read(&element)? != sensitivity {
            return Err(moved());
        }
        let still_front = frontmost(deadline)?.is_some_and(|(now, _)| now == pid)
            && app.element(kAXFocusedWindowAttribute)?.as_ref() == Some(window);
        if !still_front || element.expired() {
            return Err(moved());
        }
        Ok(Keyboard::Field {
            focus_id: focus_id(pid, &element),
            sensitivity,
        })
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

    fn front() -> Front {
        Front {
            window_id: Some("7:1".into()),
            info: ForegroundWindowInfo {
                title: Some("title".into()),
                app_id: Some("App".into()),
            },
        }
    }

    #[test]
    fn a_window_without_a_focused_element_is_still_in_front() {
        let seen = snapshot_of(Some(front()), None, false);
        assert_eq!(seen.window_id.as_deref(), Some("7:1"));
        let app = seen.foreground.and_then(|front| front.app_id);
        assert_eq!(app.as_deref(), Some("App"));
        // Which keeps typing and clicks refused.
        assert_eq!(seen.sensitivity, Unknown);
        assert!(seen.focus_id.is_empty() && !seen.own_window_focused);
    }

    #[test]
    fn a_password_typed_somewhere_counts_without_a_focused_element() {
        let seen = snapshot_of(Some(front()), None, true);
        assert_eq!(seen.sensitivity, Password);
        assert_eq!(seen.focus_id.len(), 0);
    }

    #[test]
    fn a_verified_field_is_told_with_its_window() {
        let field = Keyboard::Field {
            focus_id: vec![7, 1, 2],
            sensitivity: NonPassword,
        };
        let seen = snapshot_of(Some(front()), Some(field.clone()), false);
        assert_eq!((seen.sensitivity, seen.focus_id.len()), (NonPassword, 3));
        assert!(seen.window_id.is_some());
        // Never without its window.
        let alone = snapshot_of(None, Some(field), false);
        assert_eq!((alone.sensitivity, alone.focus_id.len()), (Unknown, 0));
    }

    #[test]
    fn hamnava_with_the_keyboard_hides_the_window_below() {
        for below in [None, Some(front())] {
            let seen = snapshot_of(below, Some(Keyboard::Own), true);
            assert!(seen.own_window_focused);
            assert!(seen.window_id.is_none() && seen.foreground.is_none());
            assert_eq!(seen.sensitivity, Unknown);
        }
    }

    #[test]
    fn a_container_in_place_of_the_focused_field_is_no_field() {
        for role in UNRESOLVED {
            assert_eq!(classify(Some(role), None, false), NoField, "{role}");
            assert_eq!(classify(Some(role), None, true), Password, "{role}");
        }
    }
}
