//! Whether the user can see what Hamnava would read or do: not on a locked
//! screen, and not while another user's session is in front.

const LOCKED: &str = "the screen is locked";
const NOT_IN_FRONT: &str = "another user is using this Mac now";
const NO_SESSION: &str = "macOS does not say who is using the screen now";

/// What macOS says about the session of this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Session {
    /// Whether it has the screen and the keyboard.
    on_console: Option<bool>,
    locked: Option<bool>,
}

/// Why nothing may be read or done now. What macOS does not say counts as no,
/// except for the lock: see [`LOCK_KEY`].
const fn refusal(session: Option<Session>) -> Option<&'static str> {
    match session {
        None
        | Some(Session {
            on_console: None, ..
        }) => Some(NO_SESSION),
        Some(Session {
            on_console: Some(false),
            ..
        }) => Some(NOT_IN_FRONT),
        Some(Session {
            locked: Some(true), ..
        }) => Some(LOCKED),
        Some(_) => None,
    }
}

/// Assumption, to be checked on a Mac: this entry is there and true while the
/// screen is locked, and missing otherwise. Apple does not document it, though
/// the function that returns it is public. Should it ever be missing on a
/// locked screen, the login window is still in front of every app then, and that
/// is on the list of system prompts.
#[cfg(target_os = "macos")]
const LOCK_KEY: &str = "CGSSessionScreenIsLocked";

#[cfg(target_os = "macos")]
pub use native::require_session;

#[cfg(target_os = "macos")]
mod native {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use hamnava_platform::PlatformError;
    use objc2_core_graphics::CGSessionCopyCurrentDictionary;

    use super::{refusal, Session, LOCK_KEY};

    /// `kCGSessionOnConsoleKey` as its header defines it.
    const CONSOLE_KEY: &str = "kCGSSessionOnConsoleKey";

    /// Refuses while the user cannot see the screen of this session.
    pub fn require_session() -> Result<(), PlatformError> {
        refusal(current()).map_or(Ok(()), |why| Err(PlatformError::Unavailable(why.into())))
    }

    fn current() -> Option<Session> {
        let session = CGSessionCopyCurrentDictionary()?;
        // SAFETY: `session` is a live dictionary for the whole call, and the
        // wrapper keeps a reference of its own. Its keys are strings, and its
        // values are only used through checked casts.
        let entries = unsafe {
            CFDictionary::<CFString, CFType>::wrap_under_get_rule(
                std::ptr::from_ref(&*session).cast(),
            )
        };
        let flag = |key: &str| {
            let value = entries.find(CFString::new(key))?;
            value.downcast::<CFBoolean>().map_or_else(
                || Some(value.downcast::<CFNumber>()?.to_i64()? != 0),
                |on| Some(on.into()),
            )
        };
        Some(Session {
            on_console: flag(CONSOLE_KEY),
            locked: flag(LOCK_KEY),
        })
    }

    #[cfg(test)]
    mod tests {
        use std::time::{Duration, Instant};

        #[test]
        #[ignore = "live: lock the screen within 10 s, wait 10 s, unlock it"]
        fn live_a_locked_screen_is_refused() {
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                if let Err(error) = super::require_session() {
                    assert!(error.to_string().contains(super::super::LOCKED));
                    return;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            panic!("macOS did not say that the screen is locked");
        }

        #[test]
        #[ignore = "live: needs a session with a screen that is not locked"]
        fn live_ci_this_session_is_in_front() {
            assert!(super::require_session().is_ok(), "the session was refused");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn session(on_console: Option<bool>, locked: Option<bool>) -> Session {
        Session { on_console, locked }
    }

    #[test]
    fn only_an_unlocked_session_in_front_is_used() {
        for locked in [None, Some(false)] {
            assert_eq!(refusal(Some(session(Some(true), locked))), None);
        }
        assert_eq!(refusal(Some(session(Some(true), Some(true)))), Some(LOCKED));
    }

    #[test]
    fn another_user_in_front_is_told_apart_from_a_lock() {
        for locked in [None, Some(false), Some(true)] {
            let front = refusal(Some(session(Some(false), locked)));
            assert_eq!(front, Some(NOT_IN_FRONT));
        }
    }

    #[test]
    fn a_session_that_macos_does_not_describe_is_refused() {
        assert_eq!(refusal(None), Some(NO_SESSION));
        for locked in [None, Some(false), Some(true)] {
            assert_eq!(refusal(Some(session(None, locked))), Some(NO_SESSION));
        }
    }
}
