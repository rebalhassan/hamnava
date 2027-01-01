//! Uses one control directly, without mouse or keyboard.
use hamnava_platform::worker::Failure;
use hamnava_platform::{ActOutcome, ControlNode, ControlTarget, ControlVerb, PlatformError};

use super::roles::is_system_prompt;
use super::walk::{Place, Value};
use crate::undone::Undone;

fn unavailable(reason: impl Into<String>) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

/// An action may have been done. Every such case goes through here.
fn unknown(why: &str) -> PlatformError {
    unavailable(format!("{why}; the result is unknown"))
}

const NO_ANSWER: &str = "the app did not answer";

fn left() -> PlatformError {
    unavailable("nobody waits any more; nothing was done")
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
    } else {
        let mut names = names
            .into_iter()
            .filter(|name| !name.trim().is_empty())
            .peekable();
        if names.peek().is_none() {
            Some("macOS does not say which program that is")
        } else if names.any(is_system_prompt) {
            Some("Hamnava does not use system prompts")
        } else {
            None
        }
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
        Err(Undone::Answered(code)) => Err(unknown(&format!("the app reported an error ({code})"))),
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

/// Whether a text has to be typed, because the page may not notice a value that is
/// set: an editable part of a page takes it without any input event, and it even
/// reads back right.
///
/// No attribute in Chromium's source was found to tell such a part from a plain
/// field for sure (`ax_platform_node_cocoa.mm`), so this holds for every field in
/// a page.
fn has_to_be_typed(place: &Place, verb: ControlVerb) -> bool {
    verb == ControlVerb::Fill && matches!(place, Place::Tree { web: true, .. })
}

/// Whether the action may be done here, or else is left to mouse and keyboard.
/// They would hit the wrong item as well, so `same_row` is asked before either.
fn allowed(
    node: &ControlNode,
    target: &ControlTarget,
    verb: ControlVerb,
    place: &Place,
    same_row: impl FnOnce() -> Result<(), PlatformError>,
) -> Result<bool, PlatformError> {
    let offered = check(node, target, verb)?;
    same_row()?;
    Ok(offered && !has_to_be_typed(place, verb))
}

/// Whether apps notice a text that is put over the selected one.
///
/// OPEN QUESTION, measured by `live_ci_an_app_notices_a_fill`. Until that test has
/// passed on a Mac, every field is left to real typing. A value that is set instead
/// is not noticed: a text field on GitHub's Mac showed the new text, and its own
/// handler was not called.
pub(super) const APPS_NOTICE: bool = false;

/// What filling needs of a text field. Apps do not notice a new value, so its text
/// is replaced as by typing.
trait Typed {
    fn focus(&self) -> Result<(), Undone>;
    /// The length of its text. `None` when text cannot be put in this way.
    fn length(&self) -> Result<Option<usize>, PlatformError>;
    fn select(&self, length: usize) -> Result<(), Undone>;
    /// Start and length of what is selected.
    fn selected(&self) -> Option<[usize; 2]>;
    /// Puts the new text over the selected one.
    fn replace(&self) -> Result<(), Undone>;
}

/// Replaces the whole text. The focus is the first step that changes something, so
/// a step without an answer after it leaves the result open. `Unsupported` is only
/// given while the text is still the old one.
fn type_over(field: &impl Typed) -> Result<ActOutcome, PlatformError> {
    match field.focus() {
        Ok(()) => {}
        Err(undone) if undone.may_have_run() => return Err(unknown(NO_ANSWER)),
        Err(undone) => return sent(Err(undone)),
    }
    let Some(length) = field.length()? else {
        return Ok(ActOutcome::Unsupported);
    };
    match field.select(length) {
        Ok(()) => {}
        Err(undone) if undone.is_unsupported() => return Ok(ActOutcome::Unsupported),
        Err(_) => return Err(unknown(NO_ANSWER)),
    }
    // Otherwise the new text would end up in the middle of the old one.
    if field.selected() != Some([0, length]) {
        return Ok(ActOutcome::Unsupported);
    }
    match field.replace() {
        Err(Undone::NeverSent) => Err(unknown(NO_ANSWER)),
        result => sent(result),
    }
}

fn same_text(one: &str, other: &str) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    plain(one) == plain(other)
}

/// Whether the value read back proves that `text` was filled in.
fn filled(text: &str, now: Option<&Value>, password: bool) -> bool {
    match now {
        Some(Value::Text(now)) => !password && same_text(now, text),
        // An empty field may have no value at all.
        Some(Value::Absent) => !password && text.is_empty(),
        Some(Value::Number(_) | Value::Failed) | None => false,
    }
}

/// Whether two states that were both read show a change. On, off and partly on
/// are 1, 0 and 2.
fn toggled(before: Option<&Value>, now: Option<&Value>) -> bool {
    match (before, now) {
        (Some(Value::Number(before)), Some(Value::Number(now))) => {
            (before - now).abs() > f64::EPSILON
        }
        _ => false,
    }
}

/// Makes the one call that changes something, unless the caller has left.
fn once(
    begin: impl FnOnce() -> bool,
    call: impl FnOnce() -> Result<(), Undone>,
) -> Result<ActOutcome, PlatformError> {
    if begin() {
        sent(call())
    } else {
        Err(left())
    }
}

/// Web pages change a moment after the call returns, so look a few times.
const LOOKS: u32 = 6;

/// Looks until the result is proved. What cannot be read back was only sent:
/// `proved` gives `None` when the control does not answer any more.
fn confirm(
    outcome: ActOutcome,
    mut proved: impl FnMut() -> Option<bool>,
    pause: impl Fn(),
) -> ActOutcome {
    if outcome != ActOutcome::Sent {
        return outcome;
    }
    for look_number in 0..LOOKS {
        if look_number > 0 {
            pause();
        }
        match proved() {
            Some(true) => return ActOutcome::Confirmed,
            Some(false) => {}
            None => break,
        }
    }
    outcome
}

/// A wait that ends before the action prevents it. One that ends during it
/// leaves the result open, and a press then counts as sent, so that nobody
/// presses again.
pub(super) fn act_result(
    verb: ControlVerb,
    result: Result<ActOutcome, Failure>,
) -> Result<ActOutcome, PlatformError> {
    match result {
        Ok(outcome) => Ok(outcome),
        Err(Failure::Refused(error)) => Err(error),
        Err(Failure::TimedOut) => Err(unavailable(
            "the app did not answer in time; nothing was done",
        )),
        Err(Failure::Unfinished) if verb == ControlVerb::Press => Ok(ActOutcome::Sent),
        Err(Failure::Unfinished) => Err(unknown(NO_ANSWER)),
    }
}

/// Whether the one way to open this is a press that closes it when it is open,
/// and it could not say which it is.
fn unsure(raw_role: &str, now: Option<bool>) -> bool {
    raw_role == "AXDisclosureTriangle" && now.is_none()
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
#[cfg(all(test, target_os = "macos"))]
pub(super) use native::measure_fill;

#[cfg(target_os = "macos")]
mod native {
    use std::time::Duration;

    use accessibility_sys::kAXPressAction;
    use hamnava_platform::worker::Caller;
    use hamnava_platform::{ActOutcome, ControlTarget, ControlVerb, PlatformError};

    use super::super::read::{check_process, look, open_window, Session};
    use super::super::walk::{describe, Described, Place, Value};
    use super::{
        allowed, confirm, filled, left, once, step, toggled, type_over, unavailable, unknown,
        unsure, Step, Typed, Ways, APPS_NOTICE, NO_ANSWER,
    };
    use crate::ax::{require_permission, within, Element, MESSAGING_TIMEOUT};
    use crate::undone::Undone;
    use crate::windows_list::{focused_id, Window};

    /// The longest all checks before the action may take.
    const CHECK_TIME: Duration = Duration::from_secs(1);
    /// How long the action itself may wait for the app.
    const ACTION_TIME: Duration = Duration::from_secs(1);
    const BETWEEN_LOOKS: Duration = Duration::from_millis(50);
    const LOOK_TIME: Duration = Duration::from_millis(700);

    /// A control that passed every check, ready for one action.
    struct Ready<'job> {
        element: Element,
        place: Place,
        /// As it was just before the action.
        before: Described<Element>,
        caller: &'job Caller,
    }

    pub(in super::super) fn act(
        session: &mut Session,
        target: &ControlTarget,
        verb: ControlVerb,
        text: Option<&str>,
        caller: &Caller,
    ) -> Result<ActOutcome, PlatformError> {
        require_permission()?;
        let window = open_window(&target.window_id)?;
        let (element, place) =
            session.control(&target.window_id, &target.key, within(CHECK_TIME))?;
        let pid = element.pid()?;
        check_process(pid)?;
        let look = look()?;
        let seen =
            describe(&element, &place, &look).ok_or_else(|| unavailable("that control is gone"))?;
        let same_row = || session.check_row(&window, &element, &place, seen.frame, &look);
        if !allowed(&seen.node, target, verb, &place, same_row)? {
            return Ok(ActOutcome::Unsupported);
        }
        if !matches!(place, Place::Tree { .. }) {
            check_focused(&window)?;
        }
        let ready = Ready {
            element,
            place,
            before: seen,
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
                Ok(ready.confirm(outcome, |now| now.node.focused))
            }
        }
    }

    /// Refuses a menu entry unless the window is the one it would work on: menus
    /// belong to the whole app and act on its focused window.
    fn check_focused(window: &Window) -> Result<(), PlatformError> {
        let app = Element::application(window.pid, within(CHECK_TIME))?;
        if focused_id(window.pid, &app)? == Some(window.id()) {
            Ok(())
        } else {
            Err(unavailable(
                "the app's menus now work on another window; bring this one to the front first",
            ))
        }
    }

    /// A field that is being filled. All steps share the time of one action.
    struct Filling<'fill> {
        place: &'fill Place,
        element: Element,
        text: &'fill str,
    }

    impl Typed for Filling<'_> {
        fn focus(&self) -> Result<(), Undone> {
            self.element.set_bool("AXFocused", true)
        }

        fn length(&self) -> Result<Option<usize>, PlatformError> {
            let open = |_| unknown(NO_ANSWER);
            let look = look().map_err(open)?;
            let now =
                describe(&self.element, self.place, &look).ok_or_else(|| unknown(NO_ANSWER))?;
            // macOS can only tell now that it has the keyboard.
            if now.node.password {
                return Err(unavailable("that may be a password field"));
            }
            for name in ["AXSelectedTextRange", "AXSelectedText"] {
                if !self.element.settable(name).map_err(open)? {
                    return Ok(None);
                }
            }
            Ok(match now.value {
                Some(Value::Text(text)) => Some(text.encode_utf16().count()),
                Some(Value::Absent) => Some(0),
                _ => None,
            })
        }

        fn select(&self, length: usize) -> Result<(), Undone> {
            self.element.select(0, length)
        }

        fn selected(&self) -> Option<[usize; 2]> {
            self.element.selected()
        }

        fn replace(&self) -> Result<(), Undone> {
            self.element.set_text("AXSelectedText", self.text)
        }
    }

    /// Fills a field of a test's own window, by typing over its text or else by
    /// setting its value, to see what the app notices.
    #[cfg(test)]
    pub(in super::super) fn measure_fill(
        session: &Session,
        target: &ControlTarget,
        text: &str,
        typed: bool,
    ) -> Result<ActOutcome, PlatformError> {
        let (element, place) =
            session.control(&target.window_id, &target.key, within(ACTION_TIME))?;
        if typed {
            let place = &place;
            type_over(&Filling {
                place,
                element,
                text,
            })
        } else {
            super::sent(element.set_text("AXValue", text))
        }
    }

    impl Ready<'_> {
        fn once(
            &self,
            call: impl FnOnce(&Element) -> Result<(), Undone>,
        ) -> Result<ActOutcome, PlatformError> {
            let element = self.element.until(within(ACTION_TIME), ACTION_TIME)?;
            once(|| self.caller.begin_action(), || call(&element))
        }

        fn confirm(
            &self,
            outcome: ActOutcome,
            done: impl Fn(&Described<Element>) -> bool,
        ) -> ActOutcome {
            let Ok(element) = self.element.until(within(LOOK_TIME), MESSAGING_TIMEOUT) else {
                return outcome;
            };
            let proved = || {
                let now = describe(&element, &self.place, &look().ok()?)?;
                Some(done(&now))
            };
            confirm(outcome, proved, || std::thread::sleep(BETWEEN_LOOKS))
        }

        fn fill(&self, text: &str) -> Result<ActOutcome, PlatformError> {
            if !APPS_NOTICE || !self.element.settable("AXValue")? {
                return Ok(ActOutcome::Unsupported);
            }
            let filling = Filling {
                place: &self.place,
                element: self.element.until(within(ACTION_TIME), ACTION_TIME)?,
                text,
            };
            if !self.caller.begin_action() {
                return Err(left());
            }
            let outcome = type_over(&filling)?;
            Ok(self.confirm(outcome, |now| {
                filled(text, now.value.as_ref(), now.node.password)
            }))
        }

        fn toggle(&self) -> Result<ActOutcome, PlatformError> {
            let outcome = self.once(|element| element.perform(kAXPressAction))?;
            Ok(self.confirm(outcome, |now| {
                toggled(self.before.value.as_ref(), now.value.as_ref())
            }))
        }

        fn select(&self) -> Result<ActOutcome, PlatformError> {
            let outcome = if self.before.raw_role == "AXRow" {
                if !self.element.settable("AXSelected")? {
                    return Ok(ActOutcome::Unsupported);
                }
                self.once(|element| element.set_bool("AXSelected", true))?
            } else {
                self.once(|element| element.perform(kAXPressAction))?
            };
            Ok(self.confirm(outcome, |now| now.node.checked == Some(true)))
        }

        fn open(&self, open: bool) -> Result<ActOutcome, PlatformError> {
            if self.before.node.expanded == Some(open) {
                return Ok(ActOutcome::Confirmed);
            }
            if unsure(&self.before.raw_role, self.before.node.expanded) {
                return Err(unavailable("that control does not say if it is open"));
            }
            let ways = Ways {
                expanded: self.element.settable("AXExpanded")?,
                disclosing: self.element.settable("AXDisclosing")?,
                actions: self.element.actions()?,
            };
            let Some(step) = step(&ways, open, self.before.node.expanded) else {
                return Ok(ActOutcome::Unsupported);
            };
            let outcome = self.once(|element| match step {
                Step::Set(name, on) => element.set_bool(name, on),
                Step::Do(action) => element.perform(action),
            })?;
            Ok(self.confirm(outcome, |now| now.node.expanded == Some(open)))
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
    fn only_a_value_that_was_read_proves_a_fill() {
        let text = |text: &str| Some(Value::Text(text.into()));
        assert!(filled("a\nb", text("a\r\nb").as_ref(), false));
        assert!(!filled("a", text("b").as_ref(), false));
        assert!(filled("", text("").as_ref(), false));
        assert!(filled("", Some(&Value::Absent), false));
        assert!(!filled("a", Some(&Value::Absent), false));
        // No answer, not asked, or a field that may hide what is in it.
        assert!(!filled("", Some(&Value::Failed), false));
        assert!(!filled("", None, false));
        assert!(!filled("", Some(&Value::Absent), true));
    }

    #[test]
    fn a_toggle_is_proved_by_two_states_that_were_read() {
        let (off, on, mixed) = (Value::Number(0.0), Value::Number(1.0), Value::Number(2.0));
        assert!(toggled(Some(&off), Some(&on)));
        assert!(toggled(Some(&mixed), Some(&on)));
        assert!(!toggled(Some(&on), Some(&on)));
        for unread in [None, Some(&Value::Failed), Some(&Value::Absent)] {
            assert!(!toggled(unread, Some(&on)));
            assert!(!toggled(Some(&off), unread));
        }
    }

    #[test]
    fn nothing_is_called_once_the_caller_has_left() {
        let calls = std::cell::Cell::new(0);
        let call = || {
            calls.set(calls.get() + 1);
            Err(Undone::Answered(CANNOT_COMPLETE))
        };
        let left = once(|| false, call).unwrap_err();
        assert!(left.to_string().contains("nothing was done") && calls.get() == 0);
        assert_eq!(once(|| true, call).unwrap(), ActOutcome::Sent);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn looking_ends_with_proof_or_after_some_looks() {
        let looked = |outcome, answers: &dyn Fn(u32) -> Option<bool>| {
            let (mut looks, pauses) = (0, std::cell::Cell::new(0));
            let end = confirm(
                outcome,
                || {
                    looks += 1;
                    answers(looks)
                },
                || pauses.set(pauses.get() + 1),
            );
            (end, looks, pauses.get())
        };
        let (sent, confirmed) = (ActOutcome::Sent, ActOutcome::Confirmed);
        assert_eq!(looked(sent, &|_| Some(true)), (confirmed, 1, 0));
        assert_eq!(looked(sent, &|look| Some(look == 3)), (confirmed, 3, 2));
        assert_eq!(looked(sent, &|_| Some(false)), (sent, LOOKS, LOOKS - 1));
        assert_eq!(looked(sent, &|_| None), (sent, 1, 0), "it is gone");
        let none = ActOutcome::Unsupported;
        assert_eq!(looked(none, &|_| Some(true)), (none, 0, 0));
    }

    #[test]
    fn a_wait_that_ended_during_a_press_counts_as_sent() {
        let after = |verb, failure| act_result(verb, Err(failure));
        let press = after(ControlVerb::Press, Failure::Unfinished);
        assert_eq!(press.unwrap(), ActOutcome::Sent);
        let fill = after(ControlVerb::Fill, Failure::Unfinished).unwrap_err();
        assert!(fill.to_string().contains("unknown"));
        let none = after(ControlVerb::Press, Failure::TimedOut).unwrap_err();
        assert!(none.to_string().contains("nothing was done"));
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
    fn a_changed_row_is_refused_before_anything_is_left_to_typing() {
        let fill = ControlVerb::Fill;
        let field = node(ControlRole::Edit, "Note", vec![fill]);
        let meant = target(ControlRole::Edit, "Note");
        let in_page = Place::Tree {
            parent: None,
            web: true,
            row: None,
        };
        let allowed =
            |verb, row: Result<(), PlatformError>| allowed(&field, &meant, verb, &in_page, || row);
        let changed = || Err(unavailable("the list has changed"));
        assert!(!allowed(fill, Ok(())).unwrap(), "typed");
        assert!(!allowed(ControlVerb::Press, Ok(())).unwrap(), "clicked");
        assert!(allowed(fill, changed()).is_err());
        assert!(allowed(ControlVerb::Press, changed()).is_err());
    }

    /// A field that answers as told, and notes what was asked of it.
    struct Fake {
        focus: Result<(), Undone>,
        length: Option<usize>,
        select: Result<(), Undone>,
        selected: Option<[usize; 2]>,
        replace: Result<(), Undone>,
        asked: std::cell::RefCell<Vec<&'static str>>,
    }

    impl Typed for Fake {
        fn focus(&self) -> Result<(), Undone> {
            self.asked.borrow_mut().push("focus");
            self.focus
        }
        fn length(&self) -> Result<Option<usize>, PlatformError> {
            Ok(self.length)
        }
        fn select(&self, length: usize) -> Result<(), Undone> {
            assert_eq!(Some(length), self.length);
            self.asked.borrow_mut().push("select");
            self.select
        }
        fn selected(&self) -> Option<[usize; 2]> {
            self.selected
        }
        fn replace(&self) -> Result<(), Undone> {
            self.asked.borrow_mut().push("replace");
            self.replace
        }
    }

    fn fake() -> Fake {
        Fake {
            focus: Ok(()),
            length: Some(3),
            select: Ok(()),
            selected: Some([0, 3]),
            replace: Ok(()),
            asked: std::cell::RefCell::default(),
        }
    }

    #[test]
    fn a_text_is_replaced_only_when_all_of_it_is_selected() {
        let field = fake();
        assert_eq!(type_over(&field).unwrap(), ActOutcome::Sent);
        assert_eq!(*field.asked.borrow(), ["focus", "select", "replace"]);
        for selected in [None, Some([0, 2]), Some([1, 3])] {
            let field = Fake { selected, ..fake() };
            assert_eq!(type_over(&field).unwrap(), ActOutcome::Unsupported);
            assert!(!field.asked.borrow().contains(&"replace"));
        }
        let field = Fake {
            length: None,
            ..fake()
        };
        assert_eq!(type_over(&field).unwrap(), ActOutcome::Unsupported);
        assert_eq!(*field.asked.borrow(), ["focus"]);
    }

    #[test]
    fn a_failure_after_the_first_step_leaves_the_result_open() {
        let error = |field: Fake| type_over(&field).unwrap_err().to_string();
        for undone in [Undone::NeverSent, Undone::Answered(CANNOT_COMPLETE)] {
            let select = error(Fake {
                select: Err(undone),
                ..fake()
            });
            assert!(select.contains("unknown"), "{select}");
        }
        let late = error(Fake {
            replace: Err(Undone::NeverSent),
            ..fake()
        });
        assert!(late.contains("unknown"), "{late}");
        let first = error(Fake {
            focus: Err(Undone::NeverSent),
            ..fake()
        });
        assert!(first.contains("nothing was done"), "{first}");
        let silent = error(Fake {
            focus: Err(Undone::Answered(CANNOT_COMPLETE)),
            ..fake()
        });
        assert!(silent.contains("unknown"), "{silent}");
        let sent = Fake {
            replace: Err(Undone::Answered(CANNOT_COMPLETE)),
            ..fake()
        };
        assert_eq!(type_over(&sent).unwrap(), ActOutcome::Sent);
    }

    #[test]
    fn a_field_in_a_page_is_always_typed_into() {
        let place = |web| Place::Tree {
            parent: None,
            web,
            row: None,
        };
        assert!(has_to_be_typed(&place(true), ControlVerb::Fill));
        assert!(!has_to_be_typed(&place(false), ControlVerb::Fill));
        assert!(!has_to_be_typed(&place(true), ControlVerb::Press));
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
    fn a_process_without_any_name_is_refused() {
        assert!(refusal(false, []).is_some());
        assert!(refusal(false, ["", " "]).is_some());
        assert_eq!(refusal(false, ["", "TextEdit"]), None);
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
        // A triangle changes over in both ways.
        assert!(unsure("AXDisclosureTriangle", None));
        assert!(!unsure("AXDisclosureTriangle", Some(false)));
        assert!(!unsure("AXPopUpButton", None));
    }
}
