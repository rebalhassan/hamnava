//! What an accessibility error code says about a change that was asked for.
//! Pure, so that the rule against a second press is tested everywhere.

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
