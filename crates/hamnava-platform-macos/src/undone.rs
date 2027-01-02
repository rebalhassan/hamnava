//! What an accessibility error code says about a change that was asked for.
//! Pure, so that the rule against a second press is tested everywhere.

use hamnava_platform::{ActOutcome, PlatformError};

use crate::permissions::{denied, Permission};

/// `kAXErrorAPIDisabled`: the Accessibility permission is missing.
pub const API_DISABLED: i32 = -25211;
/// `kAXErrorInvalidUIElement`.
pub const INVALID_ELEMENT: i32 = -25202;
/// `kAXErrorCannotComplete`.
pub const CANNOT_COMPLETE: i32 = -25204;
/// `kAXErrorAttributeUnsupported`.
pub const ATTRIBUTE_UNSUPPORTED: i32 = -25205;
/// `kAXErrorActionUnsupported`.
pub const ACTION_UNSUPPORTED: i32 = -25206;

/// Why a change or an action was not reported as done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undone {
    /// The time was up before the call began, so nothing was sent.
    NeverSent,
    /// It was sent, and macOS answered with this code. With some codes the app
    /// did it all the same, so the caller has to look before it tries again.
    Answered(i32),
}

impl Undone {
    /// Whether the app may have done it all the same.
    ///
    /// A press that opens an alert gives `kAXErrorCannotComplete` at the end of
    /// every time limit, with the alert there each time (question 7 of
    /// `docs/notes/mac-live-checks.md`). An element that was good a moment ago and
    /// is now invalid went away with its window, as after a press on Close.
    pub const fn may_have_run(self) -> bool {
        matches!(self, Self::Answered(CANNOT_COMPLETE | INVALID_ELEMENT))
    }

    /// Whether the control has no such action or attribute: nothing happened, and
    /// another way may work.
    pub const fn is_unsupported(self) -> bool {
        matches!(
            self,
            Self::Answered(ACTION_UNSUPPORTED | ATTRIBUTE_UNSUPPORTED)
        )
    }
}

pub const NO_ANSWER: &str = "the app did not answer";

/// An action may have been done. Every such case goes through here.
pub fn unknown(why: &str) -> PlatformError {
    PlatformError::ResultUnknown(format!("{why}; the result is unknown"))
}

/// What the one call that changes something came to. Whatever it is, there is no
/// second call: a control that did not answer may have done it.
pub fn sent(result: Result<(), Undone>) -> Result<ActOutcome, PlatformError> {
    match result {
        Ok(()) => Ok(ActOutcome::Sent),
        Err(undone) if undone.may_have_run() => Ok(ActOutcome::Sent),
        Err(undone) if undone.is_unsupported() => Ok(ActOutcome::Unsupported),
        Err(Undone::NeverSent) => Err(PlatformError::Unavailable(
            "the app did not answer in time; nothing was done".into(),
        )),
        Err(Undone::Answered(API_DISABLED)) => Err(denied(Permission::Accessibility)),
        Err(Undone::Answered(code)) => Err(unknown(&format!("the app reported an error ({code})"))),
    }
}

/// Why nothing of a change in several parts was done, or `None` when the app may
/// have done one. `refusal` is for an app that does not offer the change.
pub fn none_done(parts: &[Result<(), Undone>], refusal: &str) -> Option<PlatformError> {
    let mut why = PlatformError::Unavailable(refusal.into());
    for part in parts {
        match sent(*part) {
            Ok(ActOutcome::Unsupported) | Err(PlatformError::Unavailable(_)) => {}
            Ok(_) => return None,
            // The worst answer counts: one part may have been done.
            Err(error @ PlatformError::ResultUnknown(_)) => why = error,
            Err(error) if matches!(why, PlatformError::Unavailable(_)) => why = error,
            Err(_) => {}
        }
    }
    Some(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_without_an_answer_is_sent() {
        let late = sent(Err(Undone::Answered(CANNOT_COMPLETE)));
        assert_eq!(late.unwrap(), ActOutcome::Sent);
        assert_eq!(sent(Ok(())).unwrap(), ActOutcome::Sent);
    }

    #[test]
    fn a_press_that_closes_its_window_is_sent() {
        let gone = sent(Err(Undone::Answered(INVALID_ELEMENT)));
        assert_eq!(gone.unwrap(), ActOutcome::Sent);
    }

    #[test]
    fn a_control_without_the_action_is_unsupported() {
        for code in [ACTION_UNSUPPORTED, ATTRIBUTE_UNSUPPORTED] {
            let outcome = sent(Err(Undone::Answered(code)));
            assert_eq!(outcome.unwrap(), ActOutcome::Unsupported);
        }
    }

    #[test]
    fn another_error_leaves_the_result_unknown() {
        // -25200 is the general failure that macOS gives back itself.
        for code in [-25200, -25201, 1] {
            let error = sent(Err(Undone::Answered(code))).unwrap_err();
            assert!(matches!(error, PlatformError::ResultUnknown(_)), "{code}");
        }
    }

    #[test]
    fn without_the_permission_nothing_was_done() {
        let error = sent(Err(Undone::Answered(API_DISABLED))).unwrap_err();
        assert!(matches!(error, PlatformError::PermissionDenied(_)));
    }

    #[test]
    fn a_change_in_parts_is_refused_only_when_no_part_may_be_done() {
        let none = |codes: &[i32]| {
            let parts: Vec<_> = codes
                .iter()
                .map(|code| match code {
                    0 => Ok(()),
                    1 => Err(Undone::NeverSent),
                    code => Err(Undone::Answered(*code)),
                })
                .collect();
            none_done(&parts, "no")
        };
        for done in [0, CANNOT_COMPLETE, INVALID_ELEMENT] {
            assert!(none(&[done, ATTRIBUTE_UNSUPPORTED, -25200]).is_none());
            assert!(none(&[-25200, 1, done]).is_none());
        }
        for refused in [
            [1, 1],
            [1, ATTRIBUTE_UNSUPPORTED],
            [ATTRIBUTE_UNSUPPORTED; 2],
        ] {
            let error = none(&refused);
            assert!(matches!(error, Some(PlatformError::Unavailable(_))));
        }
        for open in [[-25200, 1], [API_DISABLED, -25200], [-25200, API_DISABLED]] {
            let error = none(&open);
            assert!(matches!(error, Some(PlatformError::ResultUnknown(_))));
        }
        let denied = none(&[API_DISABLED, ATTRIBUTE_UNSUPPORTED]);
        assert!(matches!(denied, Some(PlatformError::PermissionDenied(_))));
    }

    #[test]
    fn what_was_never_sent_says_so() {
        let text = |undone| sent(Err(undone)).unwrap_err().to_string();
        assert!(text(Undone::NeverSent).contains("nothing was done"));
        assert!(!text(Undone::Answered(-25200)).contains("nothing was done"));
    }
}
