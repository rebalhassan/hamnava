//! Uses one control directly, without mouse or keyboard.
use hamnava_platform::{ActOutcome, ControlNode, ControlTarget, ControlVerb, PlatformError};

use super::roles::is_system_prompt;
use super::walk::Place;
use crate::undone::Undone;

fn unavailable(reason: impl Into<String>) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

pub(super) fn unknown() -> PlatformError {
    unavailable("the app did not answer; the result is unknown")
}

/// Why no control of this process may be used or read. Another process than the
/// window's is no reason: a helper can draw a panel for the app. `names` are all
/// that the process goes by.
pub(super) fn refusal<'name>(
    own: bool,
    names: impl IntoIterator<Item = &'name str>,
) -> Option<&'static str> {
    if own {
        Some("Hamnava does not use its own controls")
    } else if names.into_iter().any(is_system_prompt) {
        Some("Hamnava does not use system prompts")
    } else {
        None
    }
}

/// What the one call that changes something came to. Whatever it is, there is no
/// second call: a control that did not answer may have done it.
fn sent(result: Result<(), Undone>) -> Result<ActOutcome, PlatformError> {
    match result {
        Ok(()) => Ok(ActOutcome::Sent),
        Err(undone) if undone.may_have_run() => Ok(ActOutcome::Sent),
        Err(undone) if undone.is_unsupported() => Ok(ActOutcome::Unsupported),
        Err(Undone::NeverSent) => Err(unavailable(
            "the app did not answer in time; nothing was done",
        )),
        Err(Undone::Answered(code)) => Err(unavailable(format!(
            "the app reported an error ({code}); look at the window before trying again"
        ))),
    }
}

/// Whether this is still the control that was meant, and can take `verb`.
/// False means that it has no such action.
fn check(
    node: &ControlNode,
    target: &ControlTarget,
    verb: ControlVerb,
) -> Result<bool, PlatformError> {
    if node.role != target.role || node.name != target.name {
        return Err(unavailable("that control is now a different one"));
    }
    if !node.enabled {
        return Err(unavailable("that control is disabled"));
    }
    if verb == ControlVerb::Fill && node.password {
        return Err(unavailable("that may be a password field"));
    }
    Ok(node.verbs.contains(&verb))
}

/// Whether a text has to be typed, because the page would not notice a value that
/// is set. Chromium tells its pages; other browsers may not.
fn has_to_be_typed(place: &Place, verb: ControlVerb, chromium: impl FnOnce() -> bool) -> bool {
    verb == ControlVerb::Fill && matches!(place, Place::Tree { web: true, .. }) && !chromium()
}

fn same_text(one: &str, other: &str) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    plain(one) == plain(other)
}

/// What a control offers for opening and closing it.
struct Ways {
    /// Whether `AXExpanded` can be set.
    expanded: bool,
    /// Whether `AXDisclosing` can be set.
    disclosing: bool,
    actions: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Set(&'static str, bool),
    Do(&'static str),
}

/// The one step that opens or closes a control, if it has any.
fn step(ways: &Ways, open: bool, now: Option<bool>) -> Option<Step> {
    let has = |action: &str| ways.actions.iter().any(|name| name == action);
    if ways.expanded {
        return Some(Step::Set("AXExpanded", open));
    }
    if ways.disclosing {
        return Some(Step::Set("AXDisclosing", open));
    }
    let actions: &[&'static str] = if open {
        &["AXPress", "AXShowMenu"]
    } else if now == Some(true) {
        &["AXCancel", "AXPress"]
    } else {
        // A press would open it if it is closed.
        &["AXCancel"]
    };
    actions
        .iter()
        .find(|action| has(action))
        .map(|action| Step::Do(action))
}

#[cfg(target_os = "macos")]
pub(super) use native::act;

#[cfg(target_os = "macos")]
mod native {
    use std::time::Duration;

    use accessibility_sys::kAXPressAction;
    use hamnava_platform::worker::Caller;
    use hamnava_platform::{ActOutcome, ControlNode, ControlTarget, ControlVerb, PlatformError};

    use super::super::read::{check_process, look, open_window, runs_chromium, Session};
    use super::super::walk::{describe, Place};
    use super::{check, has_to_be_typed, same_text, sent, step, unavailable, Step, Ways};
    use crate::ax::{require_permission, within, Element, MESSAGING_TIMEOUT};
    use crate::undone::Undone;

    /// The longest all checks before the action may take.
    const CHECK_TIME: Duration = Duration::from_secs(1);
    /// How long the action itself may wait for the app.
    const ACTION_TIME: Duration = Duration::from_secs(1);
    /// Web pages change a moment after the call returns, so look a few times.
    const LOOKS: u32 = 6;
    const BETWEEN_LOOKS: Duration = Duration::from_millis(50);
    const LOOK_TIME: Duration = Duration::from_millis(700);

    /// A control that passed every check, ready for one action.
    struct Ready<'job> {
        element: Element,
        place: Place,
        /// As it was just before the action.
        before: ControlNode,
        raw_role: String,
        caller: &'job Caller,
    }

    pub(in super::super) fn act(
        session: &Session,
        target: &ControlTarget,
        verb: ControlVerb,
        text: Option<&str>,
        caller: &Caller,
    ) -> Result<ActOutcome, PlatformError> {
        require_permission()?;
        open_window(&target.window_id)?;
        let (element, place) =
            session.control(&target.window_id, &target.key, within(CHECK_TIME))?;
        let pid = element.pid()?;
        check_process(pid)?;
        let seen = describe(&element, &place, &look()?)
            .ok_or_else(|| unavailable("that control is gone"))?;
        if !check(&seen.node, target, verb)? || has_to_be_typed(&place, verb, || runs_chromium(pid))
        {
            return Ok(ActOutcome::Unsupported);
        }
        let ready = Ready {
            element,
            place,
            before: seen.node,
            raw_role: seen.raw_role,
            caller,
        };
        match verb {
            ControlVerb::Press => ready.once(|element| element.perform(kAXPressAction)),
            ControlVerb::Fill => {
                let text = text.ok_or_else(|| unavailable("no text to fill"))?;
                ready.fill(text)
            }
            ControlVerb::Toggle => ready.toggle(),
            ControlVerb::Select => ready.select(),
            ControlVerb::Expand => ready.open(true),
            ControlVerb::Collapse => ready.open(false),
            ControlVerb::Focus => {
                let outcome = ready.once(|element| element.set_bool("AXFocused", true))?;
                Ok(ready.confirm(outcome, |now| now.focused))
            }
        }
    }

    impl Ready<'_> {
        /// Makes the one call that changes something, unless the caller has left.
        fn once(
            &self,
            call: impl FnOnce(&Element) -> Result<(), Undone>,
        ) -> Result<ActOutcome, PlatformError> {
            let element = self.element.until(within(ACTION_TIME), ACTION_TIME)?;
            if !self.caller.begin_action() {
                return Err(unavailable("nobody waits any more; nothing was done"));
            }
            sent(call(&element))
        }

        /// Looks until `done`; what cannot be read back was only sent.
        fn confirm(&self, outcome: ActOutcome, done: impl Fn(&ControlNode) -> bool) -> ActOutcome {
            if outcome != ActOutcome::Sent {
                return outcome;
            }
            let Ok(element) = self.element.until(within(LOOK_TIME), MESSAGING_TIMEOUT) else {
                return outcome;
            };
            for look_number in 0..LOOKS {
                if look_number > 0 {
                    std::thread::sleep(BETWEEN_LOOKS);
                }
                let now = look()
                    .ok()
                    .and_then(|look| describe(&element, &self.place, &look));
                match now {
                    Some(now) if done(&now.node) => return ActOutcome::Confirmed,
                    Some(_) => {}
                    None => break,
                }
            }
            outcome
        }

        fn fill(&self, text: &str) -> Result<ActOutcome, PlatformError> {
            if !self.element.settable("AXValue")? {
                return Ok(ActOutcome::Unsupported);
            }
            let outcome = self.once(|element| element.set_text("AXValue", text))?;
            Ok(self.confirm(outcome, |now| {
                same_text(now.value.as_deref().unwrap_or_default(), text)
            }))
        }

        fn toggle(&self) -> Result<ActOutcome, PlatformError> {
            let outcome = self.once(|element| element.perform(kAXPressAction))?;
            Ok(self.confirm(outcome, |now| {
                now.checked.is_some() && now.checked != self.before.checked
            }))
        }

        fn select(&self) -> Result<ActOutcome, PlatformError> {
            let outcome = if self.raw_role == "AXRow" {
                if !self.element.settable("AXSelected")? {
                    return Ok(ActOutcome::Unsupported);
                }
                self.once(|element| element.set_bool("AXSelected", true))?
            } else {
                self.once(|element| element.perform(kAXPressAction))?
            };
            Ok(self.confirm(outcome, |now| now.checked == Some(true)))
        }

        fn open(&self, open: bool) -> Result<ActOutcome, PlatformError> {
            if self.before.expanded == Some(open) {
                return Ok(ActOutcome::Confirmed);
            }
            let ways = Ways {
                expanded: self.element.settable("AXExpanded")?,
                disclosing: self.element.settable("AXDisclosing")?,
                actions: self.element.actions()?,
            };
            let Some(step) = step(&ways, open, self.before.expanded) else {
                return Ok(ActOutcome::Unsupported);
            };
            let outcome = self.once(|element| match step {
                Step::Set(name, on) => element.set_bool(name, on),
                Step::Do(action) => element.perform(action),
            })?;
            Ok(self.confirm(outcome, |now| now.expanded == Some(open)))
        }
    }
}

#[cfg(test)]
mod tests {
    use hamnava_platform::{ControlKey, ControlOrigin, ControlRole};

    use super::*;
    use crate::undone::{
        ACTION_UNSUPPORTED, ATTRIBUTE_UNSUPPORTED, CANNOT_COMPLETE, INVALID_ELEMENT,
    };

    fn node(role: ControlRole, name: &str, verbs: Vec<ControlVerb>) -> ControlNode {
        ControlNode {
            key: ControlKey(vec![7, 5, 0, 0]),
            parent: None,
            role,
            name: name.into(),
            value: None,
            automation_id: String::new(),
            bounds: crate::controls::bounds(&[], None),
            enabled: true,
            focused: false,
            password: false,
            checked: None,
            expanded: None,
            verbs,
            origin: ControlOrigin::Tree,
        }
    }

    fn target(role: ControlRole, name: &str) -> ControlTarget {
        ControlTarget {
            window_id: "7:1".into(),
            key: ControlKey(vec![7, 5, 0, 0]),
            role,
            name: name.into(),
        }
    }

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
    fn other_errors_stay_errors() {
        // -25200 is the general failure that macOS gives back itself.
        for code in [-25200, -25201, -25211, 1] {
            assert!(sent(Err(Undone::Answered(code))).is_err(), "{code}");
        }
    }

    #[test]
    fn what_was_never_sent_says_so() {
        let text = |undone| sent(Err(undone)).unwrap_err().to_string();
        assert!(text(Undone::NeverSent).contains("nothing was done"));
        assert!(!text(Undone::Answered(-25200)).contains("nothing was done"));
    }

    #[test]
    fn line_endings_do_not_break_confirmation() {
        assert!(same_text("a\r\nb\rc", "a\nb\nc"));
        assert!(!same_text("a\nb", "a b"));
    }

    #[test]
    fn a_reused_row_with_another_name_is_refused() {
        let select = ControlVerb::Select;
        let row = node(ControlRole::ListItem, "Notes", vec![select]);
        let meant = |name| check(&row, &target(ControlRole::ListItem, name), select);
        assert!(meant("Notes").unwrap());
        assert!(meant("Invoices").is_err());
        assert!(check(&row, &target(ControlRole::Button, "Notes"), select).is_err());
    }

    #[test]
    fn a_disabled_control_and_a_password_are_refused() {
        let fill = vec![ControlVerb::Fill, ControlVerb::Focus];
        let mut field = node(ControlRole::Edit, "Code", fill);
        let meant = target(ControlRole::Edit, "Code");
        assert!(check(&field, &meant, ControlVerb::Fill).unwrap());
        assert!(!check(&field, &meant, ControlVerb::Press).unwrap());
        field.password = true;
        assert!(check(&field, &meant, ControlVerb::Fill).is_err());
        assert!(check(&field, &meant, ControlVerb::Focus).unwrap());
        field.enabled = false;
        assert!(check(&field, &meant, ControlVerb::Focus).is_err());
    }

    #[test]
    fn a_web_field_outside_chromium_is_typed_into() {
        let place = |web| Place::Tree { parent: None, web };
        let fill = ControlVerb::Fill;
        assert!(has_to_be_typed(&place(true), fill, || false));
        assert!(!has_to_be_typed(&place(true), fill, || true));
        assert!(!has_to_be_typed(&place(false), fill, || false));
        assert!(!has_to_be_typed(&place(true), ControlVerb::Press, || false));
    }

    #[test]
    fn a_panel_control_of_another_process_is_allowed() {
        // A helper of macOS can draw a Save panel.
        assert_eq!(refusal(false, ["openAndSavePanelService"]), None);
        assert!(refusal(true, ["hamnava"]).is_some());
        assert!(refusal(false, ["SecurityAgent"]).is_some());
    }

    #[test]
    fn a_system_prompt_is_known_by_any_of_its_names() {
        // The path of the program can be hidden; its window still has a name.
        assert!(refusal(false, ["", "SecurityAgent"]).is_some());
        assert!(refusal(false, ["loginwindow", "Login"]).is_some());
        assert_eq!(refusal(false, ["TextEdit", "TextEdit"]), None);
        assert!(refusal(true, []).is_some());
    }

    #[test]
    fn opening_uses_the_first_way_the_control_has() {
        let can = |expanded, disclosing, actions: &[&str]| Ways {
            expanded,
            disclosing,
            actions: actions.iter().map(|name| (*name).to_owned()).collect(),
        };
        let set = |name, on| Some(Step::Set(name, on));
        let all = can(true, true, &["AXPress"]);
        assert_eq!(step(&all, true, Some(false)), set("AXExpanded", true));
        assert_eq!(step(&all, false, Some(true)), set("AXExpanded", false));
        let row = can(false, true, &[]);
        assert_eq!(step(&row, true, None), set("AXDisclosing", true));
        let press = Some(Step::Do("AXPress"));
        let triangle = can(false, false, &["AXPress"]);
        assert_eq!(step(&triangle, true, Some(false)), press);
        assert_eq!(step(&triangle, false, Some(true)), press);
        // A press changes over, so it must be known to be open.
        assert_eq!(step(&triangle, false, None), None);
        let list = can(false, false, &["AXShowMenu"]);
        assert_eq!(step(&list, true, None), Some(Step::Do("AXShowMenu")));
        let menu = can(false, false, &["AXCancel", "AXPress"]);
        assert_eq!(step(&menu, false, Some(true)), Some(Step::Do("AXCancel")));
        assert_eq!(step(&can(false, false, &[]), true, None), None);
    }
}
