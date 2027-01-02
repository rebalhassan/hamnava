//! Uses one control directly, without the mouse or the keyboard.
use std::time::Duration;

use hamnava_platform::worker::Caller;
use hamnava_platform::{ActOutcome, ControlTarget, ControlVerb, PlatformError};
use windows::{
    core::{Interface, BSTR, HRESULT},
    Win32::{
        Foundation::{BOOL, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_TIMEOUT, WIN32_ERROR},
        UI::Accessibility::{
            ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, IUIAutomationElement,
            IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
            IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern,
            IUIAutomationValuePattern, UIA_ExpandCollapsePatternId, UIA_InvokePatternId,
            UIA_SelectionItemPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
            UIA_E_ELEMENTNOTAVAILABLE, UIA_E_TIMEOUT, UIA_PATTERN_ID,
        },
    },
};

use windows_sys::Win32::{
    Foundation::HWND as RawWindow,
    UI::WindowsAndMessaging::{GetWindowLongW, RealGetWindowClassW, ES_MULTILINE, GWL_STYLE},
};

use super::read::{corner_of, describe, failed, fits, unavailable, Client, Seen, Session};

/// `UIA_E_TIMEOUT` as the signed code that errors carry.
const NO_ANSWER: HRESULT = HRESULT(i32::from_ne_bytes(UIA_E_TIMEOUT.to_ne_bytes()));

/// `UIA_E_ELEMENTNOTAVAILABLE`, in the same way.
const GONE: HRESULT = HRESULT(i32::from_ne_bytes(UIA_E_ELEMENTNOTAVAILABLE.to_ne_bytes()));

/// The app ended during the call, as when a press closes it.
const CALL_CUT_OFF: HRESULT = WIN32_ERROR(1726).to_hresult();

/// The most levels looked at above a control.
const MAX_LEVELS: usize = 64;

/// Web pages change a moment after the call returns, so look a few times.
const LOOKS: u32 = 6;
const BETWEEN_LOOKS: Duration = Duration::from_millis(50);

pub(super) fn act(
    session: &Session,
    target: &ControlTarget,
    verb: ControlVerb,
    text: Option<&str>,
    caller: &Caller,
) -> Result<ActOutcome, PlatformError> {
    let (client, control) = session.control(&target.window_id, &target.key)?;
    // SAFETY: live interfaces; the result is the same control with fresh properties.
    let (element, process) = unsafe {
        control
            .element
            .BuildUpdatedCache(&client.single)
            .and_then(|fresh| fresh.CachedProcessId().map(|process| (fresh, process)))
    }
    .map_err(|error| failed("that control is gone", &error))?;
    if u32::try_from(process).map_or(true, |process| process == std::process::id()) {
        return Err(unavailable("Hamnava does not use its own controls"));
    }
    let seen = describe(&element).map_err(|error| failed("that control is gone", &error))?;
    let same_row = || match &control.row {
        Some(row) => client.same_row(&element, &target.key, row, corner(&target.window_id)?),
        None => Ok(()),
    };
    if !check(&seen, target, verb, same_row)? {
        return Ok(ActOutcome::Unsupported);
    }
    if is_silent(client, &element, verb)
        || (verb == ControlVerb::Fill && client.must_be_typed(&element))
    {
        return Ok(ActOutcome::Unsupported);
    }
    let gate = Gate {
        caller,
        same_row: &same_row,
    };
    match verb {
        ControlVerb::Press => press(&element, &gate),
        ControlVerb::Fill => fill(
            &element,
            text.ok_or_else(|| unavailable("no text to fill"))?,
            &gate,
        ),
        ControlVerb::Toggle => toggle(&element, &gate),
        ControlVerb::Select => select(&element, &gate),
        ControlVerb::Expand => open(&element, true, &gate),
        ControlVerb::Collapse => open(&element, false, &gate),
        ControlVerb::Focus => {
            // SAFETY: live element; no pointers.
            sent(once(&gate, || unsafe { element.SetFocus() })?)?;
            Ok(confirm(|| {
                // SAFETY: read-only property of the same live element.
                unsafe { element.CurrentHasKeyboardFocus() }.map(BOOL::as_bool)
            }))
        }
    }
}

/// Whether this is still the control that was meant, and can take `verb`.
/// False means that it has no such action. Then it is used by mouse and keyboard
/// instead, so the row is looked at before that is said too.
fn check(
    seen: &Seen,
    target: &ControlTarget,
    verb: ControlVerb,
    same_row: impl FnOnce() -> Result<(), PlatformError>,
) -> Result<bool, PlatformError> {
    let node = &seen.node;
    // An empty key is one the system gives no identity.
    let moved = if node.key.0.is_empty() {
        !fits(&target.key, node)
    } else {
        node.key != target.key
    };
    if moved || node.role != target.role || node.name != target.name {
        return Err(unavailable("that control is now a different one"));
    }
    if !node.enabled {
        return Err(unavailable("that control is disabled"));
    }
    if verb == ControlVerb::Fill && !seen.no_password {
        return Err(unavailable("that may be a password field"));
    }
    same_row()?;
    Ok(node.verbs.contains(&verb))
}

/// The control's own action, or None when it has none after all.
fn pattern<T: Interface>(
    element: &IUIAutomationElement,
    id: UIA_PATTERN_ID,
) -> Result<Option<T>, PlatformError> {
    // SAFETY: live element; every caller names the interface that belongs to id.
    match unsafe { element.GetCurrentPatternAs::<T>(id) } {
        Ok(pattern) => Ok(Some(pattern)),
        // No pattern comes back as an error that carries a success code.
        Err(error) if error.code().is_ok() => Ok(None),
        Err(error) => Err(failed("that control cannot be used", &error)),
    }
}

fn timed_out(error: &windows::core::Error) -> bool {
    error.code() == RPC_E_TIMEOUT || error.code() == NO_ANSWER
}

/// Whether the call ended without an answer after it may have arrived.
fn broke_off(error: &windows::core::Error) -> bool {
    timed_out(error)
        || [CALL_CUT_OFF, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, GONE].contains(&error.code())
}

/// What is looked at right before the one call that changes something.
struct Gate<'run> {
    caller: &'run Caller,
    /// Whether the row of a list still shows the same item.
    same_row: &'run dyn Fn() -> Result<(), PlatformError>,
}

fn corner(window_id: &str) -> Result<(i32, i32), PlatformError> {
    let window = window_id
        .parse::<usize>()
        .map_err(|_| unavailable("invalid window identifier"))?;
    corner_of(window as _)
}

/// Makes the one call that changes something, unless the row shows another item
/// or the caller has left.
fn once(
    gate: &Gate<'_>,
    call: impl FnOnce() -> windows::core::Result<()>,
) -> Result<windows::core::Result<()>, PlatformError> {
    (gate.same_row)()?;
    if gate.caller.begin_action() {
        Ok(call())
    } else {
        Err(unavailable("nobody waits any more; nothing was done"))
    }
}

/// A press the app did not answer was still sent: it may have opened a dialog.
fn press_outcome(result: windows::core::Result<()>) -> Result<ActOutcome, PlatformError> {
    match result {
        Ok(()) => Ok(ActOutcome::Sent),
        Err(error) if timed_out(&error) || error.code() == CALL_CUT_OFF => Ok(ActOutcome::Sent),
        Err(error) => Err(not_done(&error)),
    }
}

/// Every action but a press: no answer means that the result is not known.
fn sent(result: windows::core::Result<()>) -> Result<(), PlatformError> {
    result.map_err(|error| not_done(&error))
}

fn not_done(error: &windows::core::Error) -> PlatformError {
    if broke_off(error) {
        unknown()
    } else {
        failed("the app refused the action", error)
    }
}

pub(super) fn unknown() -> PlatformError {
    PlatformError::ResultUnknown("the app did not answer; the result is unknown".into())
}

/// Looks until `done`; what cannot be read back was only sent.
fn confirm(done: impl Fn() -> windows::core::Result<bool>) -> ActOutcome {
    for look in 0..LOOKS {
        if look > 0 {
            std::thread::sleep(BETWEEN_LOOKS);
        }
        match done() {
            Ok(true) => return ActOutcome::Confirmed,
            Ok(false) => {}
            Err(_) => break,
        }
    }
    ActOutcome::Sent
}

fn press(element: &IUIAutomationElement, gate: &Gate<'_>) -> Result<ActOutcome, PlatformError> {
    let Some(pattern) = pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId)? else {
        return Ok(ActOutcome::Unsupported);
    };
    // SAFETY: live pattern; called exactly once, whatever it returns.
    press_outcome(once(gate, || unsafe { pattern.Invoke() })?)
}

/// Text fields give line breaks back as `\r\n`, `\n` or `\r`.
fn same_text(one: &str, other: &str) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    plain(one) == plain(other)
}

/// Whether `verb` changes this old kind of Win32 control without a word to its
/// app: the system sets a text, a row or a tab with a message that, other than
/// the mouse and the keyboard, sends no notification. `WinForms` and others
/// build on them, and only some make up for that.
fn tells_nobody(verb: ControlVerb, class: &str, style: i32) -> bool {
    let is = |kind: &str| class.eq_ignore_ascii_case(kind);
    match verb {
        ControlVerb::Fill => is("ComboBox") || (is("Edit") && style & ES_MULTILINE != 0),
        // A radio button is a button.
        ControlVerb::Select => {
            is("ListBox")
                || is("ComboLBox")
                || is("Button")
                || class.to_ascii_lowercase().contains("systabcontrol32")
        }
        _ => false,
    }
}

/// The nearest window from a control up, as a row or a tab has none of its own.
/// Nothing when that cannot be told.
fn first_window(up: impl Iterator<Item = windows::core::Result<isize>>) -> Option<RawWindow> {
    up.take(MAX_LEVELS)
        .find(|handle| !matches!(handle, Ok(0)))?
        .ok()
        .map(|handle| handle as RawWindow)
}

/// Whether mouse and keyboard have to do it for the app to hear of it. So they
/// do when that cannot be told.
fn is_silent(client: &Client, element: &IUIAutomationElement, verb: ControlVerb) -> bool {
    if !matches!(verb, ControlVerb::Fill | ControlVerb::Select) {
        return false;
    }
    let up = std::iter::once(Ok(element.clone())).chain(client.above(element));
    // SAFETY: live elements; the client's request cached this with them.
    let handles = up.map(|element| unsafe { element?.CachedNativeWindowHandle() });
    let Some(window) = first_window(handles.map(|handle| handle.map(|handle| handle.0))) else {
        return true;
    };
    let mut class = [0_u16; 256];
    // SAFETY: both APIs validate the handle; class holds 256 writable units. This
    // one names the system's own kind below the name an app gave it.
    let (length, style) = unsafe {
        (
            RealGetWindowClassW(window, class.as_mut_ptr(), 256),
            GetWindowLongW(window, GWL_STYLE),
        )
    };
    let length = usize::try_from(length).unwrap_or(0);
    length == 0
        || tells_nobody(
            verb,
            &String::from_utf16_lossy(class.get(..length).unwrap_or_default()),
            style,
        )
}

fn fill(
    element: &IUIAutomationElement,
    text: &str,
    gate: &Gate<'_>,
) -> Result<ActOutcome, PlatformError> {
    let Some(pattern) = pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId)? else {
        return Ok(ActOutcome::Unsupported);
    };
    let value = BSTR::from(text);
    // SAFETY: live pattern; the string outlives the call.
    sent(once(gate, || unsafe { pattern.SetValue(&value) })?)?;
    Ok(confirm(|| {
        // SAFETY: live pattern of a field just checked to be no password.
        unsafe { pattern.CurrentValue() }.map(|value| same_text(&value.to_string(), text))
    }))
}

fn toggle(element: &IUIAutomationElement, gate: &Gate<'_>) -> Result<ActOutcome, PlatformError> {
    let Some(pattern) = pattern::<IUIAutomationTogglePattern>(element, UIA_TogglePatternId)? else {
        return Ok(ActOutcome::Unsupported);
    };
    // SAFETY: live pattern; read-only.
    let before = unsafe { pattern.CurrentToggleState() }
        .map_err(|error| failed("that control cannot be used", &error))?;
    // SAFETY: live pattern; called exactly once.
    sent(once(gate, || unsafe { pattern.Toggle() })?)?;
    Ok(confirm(|| {
        // SAFETY: live pattern; read-only.
        unsafe { pattern.CurrentToggleState() }.map(|state| state != before)
    }))
}

fn select(element: &IUIAutomationElement, gate: &Gate<'_>) -> Result<ActOutcome, PlatformError> {
    let Some(pattern) =
        pattern::<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId)?
    else {
        return Ok(ActOutcome::Unsupported);
    };
    // SAFETY: live pattern; no pointers.
    sent(once(gate, || unsafe { pattern.Select() })?)?;
    Ok(confirm(|| {
        // SAFETY: live pattern; read-only.
        unsafe { pattern.CurrentIsSelected() }.map(BOOL::as_bool)
    }))
}

fn open(
    element: &IUIAutomationElement,
    open: bool,
    gate: &Gate<'_>,
) -> Result<ActOutcome, PlatformError> {
    let Some(pattern) =
        pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId)?
    else {
        return Ok(ActOutcome::Unsupported);
    };
    let wanted = if open {
        ExpandCollapseState_Expanded
    } else {
        ExpandCollapseState_Collapsed
    };
    let done = || {
        // SAFETY: live pattern; read-only.
        unsafe { pattern.CurrentExpandCollapseState() }.map(|state| state == wanted)
    };
    // Many apps refuse to open what is open already.
    if done().map_err(|error| failed("that control cannot be used", &error))? {
        return Ok(ActOutcome::Confirmed);
    }
    // SAFETY: live pattern; exactly one call is made.
    sent(once(gate, || unsafe {
        if open {
            pattern.Expand()
        } else {
            pattern.Collapse()
        }
    })?)?;
    Ok(confirm(done))
}

#[cfg(test)]
mod tests {
    use super::super::{
        read::Places,
        row::{changed, Value},
    };
    use super::*;
    use hamnava_platform::{ControlKey, ControlNode, ControlOrigin, ControlRole, MonitorBounds};
    use windows::{
        core::Error,
        Win32::Foundation::{E_ACCESSDENIED, E_FAIL},
    };

    fn code(code: u32) -> Error {
        Error::from_hresult(HRESULT(i32::from_ne_bytes(code.to_ne_bytes())))
    }

    #[test]
    fn nothing_is_called_once_the_caller_has_left() {
        let calls = std::cell::Cell::new(0);
        let caller = Caller::default();
        let gate = Gate {
            caller: &caller,
            same_row: &|| Ok(()),
        };
        let call = || {
            once(&gate, || {
                calls.set(calls.get() + 1);
                Ok(())
            })
        };
        assert!(call().is_ok());
        let error = call().unwrap_err();
        assert!(error.to_string().contains("nothing was done"));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn nothing_is_called_when_the_row_shows_another_item() {
        let caller = Caller::default();
        let gate = Gate {
            caller: &caller,
            same_row: &|| Err(changed()),
        };
        let error = once(&gate, || panic!("called")).unwrap_err();
        assert!(error.to_string().contains("the list has changed"));
        // It is looked at before the claim, so that nothing counts as sent.
        assert!(caller.begin_action());
    }

    #[test]
    fn the_row_is_looked_at_before_anything_else_is_said() {
        // A button that has no such action, and one that has.
        let mut seen = seen();
        seen.node.verbs = vec![ControlVerb::Press];
        let target = target();
        for verb in [ControlVerb::Expand, ControlVerb::Press] {
            let error = check(&seen, &target, verb, || Err(changed())).unwrap_err();
            assert!(error.to_string().contains("the list has changed"));
        }
        // What is known without it costs no look.
        seen.node.enabled = false;
        let error = check(&seen, &target, ControlVerb::Press, || panic!("looked"));
        assert!(error.unwrap_err().to_string().contains("disabled"));
    }

    #[test]
    fn old_controls_that_do_not_tell_their_app_are_not_used_directly() {
        const CHILD: i32 = 0x4000_0000;
        let lines = ES_MULTILINE | CHILD;
        let silent = [
            (ControlVerb::Fill, "Edit", lines),
            (ControlVerb::Fill, "EDIT", lines),
            (ControlVerb::Fill, "ComboBox", CHILD),
            (ControlVerb::Select, "ListBox", CHILD),
            (ControlVerb::Select, "Button", CHILD),
            (ControlVerb::Select, "SysTabControl32", CHILD),
            (
                ControlVerb::Select,
                "WindowsForms10.SysTabControl32.app.0.1",
                CHILD,
            ),
        ];
        for (verb, class, style) in silent {
            assert!(tells_nobody(verb, class, style), "{verb:?} {class}");
        }
        let heard = [
            (ControlVerb::Fill, "Edit", CHILD),
            (ControlVerb::Fill, "RICHEDIT50W", lines),
            (ControlVerb::Toggle, "Button", CHILD),
            (ControlVerb::Press, "Button", CHILD),
            (ControlVerb::Select, "SysListView32", CHILD),
            (ControlVerb::Select, "Chrome_WidgetWin_1", CHILD),
        ];
        for (verb, class, style) in heard {
            assert!(!tells_nobody(verb, class, style), "{verb:?} {class}");
        }
    }

    #[test]
    fn a_window_that_is_too_far_up_or_not_told_is_none() {
        let none = || std::iter::repeat_with(|| Ok(0));
        let window = |before| first_window(none().take(before).chain([Ok(7)]));
        assert_eq!(window(0), Some(7 as RawWindow));
        assert_eq!(window(63), Some(7 as RawWindow));
        assert_eq!(window(64), None);
        assert_eq!(first_window(none()), None);
        let broken = [Ok(0), Err(code(UIA_E_TIMEOUT)), Ok(7)];
        assert_eq!(first_window(broken.into_iter()), None);
        assert_eq!(first_window(std::iter::empty()), None);
    }

    #[test]
    fn line_endings_do_not_break_confirmation() {
        assert!(same_text("a\r\nb\r\n", "a\nb\n"));
        assert!(same_text("a\rb", "a\r\nb"));
        assert!(!same_text("a\n\nb", "a\nb"));
        assert!(!same_text("a", "a\n"));
        assert!(!same_text("a", "A"));
    }

    #[test]
    fn a_timed_out_press_counts_as_sent() {
        for result in [
            Ok(()),
            Err(code(UIA_E_TIMEOUT)),
            Err(Error::from_hresult(RPC_E_TIMEOUT)),
            Err(Error::from_hresult(CALL_CUT_OFF)),
        ] {
            assert_eq!(press_outcome(result).unwrap(), ActOutcome::Sent);
        }
    }

    #[test]
    fn other_press_errors_stay_errors() {
        for error in [
            code(UIA_E_ELEMENTNOTAVAILABLE),
            Error::from_hresult(E_FAIL),
            Error::from_hresult(E_ACCESSDENIED),
        ] {
            assert!(press_outcome(Err(error)).is_err());
        }
    }

    #[test]
    fn a_call_that_broke_off_has_an_unknown_result() {
        let broke_off = || {
            [
                code(UIA_E_TIMEOUT),
                code(UIA_E_ELEMENTNOTAVAILABLE),
                Error::from_hresult(RPC_E_TIMEOUT),
                Error::from_hresult(CALL_CUT_OFF),
                Error::from_hresult(RPC_E_DISCONNECTED),
                Error::from_hresult(RPC_E_SERVER_DIED),
            ]
        };
        for error in broke_off() {
            let reason = sent(Err(error)).unwrap_err().to_string();
            assert!(reason.contains("unknown"), "{reason}");
        }
        // A press is sent, or its error says the same.
        for error in broke_off() {
            if let Err(error) = press_outcome(Err(error)) {
                assert!(error.to_string().contains("unknown"));
            }
        }
        let refused = sent(Err(Error::from_hresult(E_FAIL))).unwrap_err();
        assert!(refused.to_string().contains("refused"));
        assert!(sent(Ok(())).is_ok());
    }

    #[test]
    fn reading_back_waits_for_a_late_change_and_gives_up() {
        let looks = std::cell::Cell::new(0);
        let on_look = |wanted| {
            looks.set(0);
            confirm(|| {
                looks.set(looks.get() + 1);
                Ok(looks.get() == wanted)
            })
        };
        assert_eq!(on_look(3), ActOutcome::Confirmed);
        assert_eq!(on_look(LOOKS + 1), ActOutcome::Sent);
        assert_eq!(looks.get(), LOOKS);
        assert_eq!(confirm(|| Err(code(UIA_E_TIMEOUT))), ActOutcome::Sent);
    }

    fn seen() -> Seen {
        Seen {
            may_read_value: true,
            row_value: Value::Unread,
            no_password: true,
            node: ControlNode {
                key: ControlKey(vec![1, 2]),
                parent: None,
                role: ControlRole::Edit,
                name: "Note".into(),
                value: None,
                automation_id: String::new(),
                bounds: MonitorBounds {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                },
                enabled: true,
                focused: false,
                password: false,
                checked: None,
                expanded: None,
                verbs: vec![ControlVerb::Fill],
                origin: ControlOrigin::Tree,
            },
        }
    }

    fn target() -> ControlTarget {
        ControlTarget {
            window_id: "1".into(),
            key: ControlKey(vec![1, 2]),
            role: ControlRole::Edit,
            name: "Note".into(),
        }
    }

    #[test]
    fn a_changed_disabled_or_secret_control_is_refused() {
        let fill = |seen: &Seen| check(seen, &target(), ControlVerb::Fill, || Ok(()));
        assert!(fill(&seen()).unwrap());
        let changes: [fn(&mut Seen); 5] = [
            |seen| seen.node.name = "Other".into(),
            |seen| seen.node.role = ControlRole::Button,
            |seen| seen.node.key = ControlKey(vec![3]),
            |seen| seen.node.enabled = false,
            |seen| seen.no_password = false,
        ];
        for change in changes {
            let mut seen = seen();
            change(&mut seen);
            assert!(fill(&seen).is_err());
        }
    }

    #[test]
    fn a_row_that_moved_into_this_place_is_refused() {
        let mut seen = seen();
        seen.node.key = ControlKey(Vec::new());
        let mut target = target();
        target.key = Places::default().key(None, &seen.node);
        assert!(check(&seen, &target, ControlVerb::Fill, || Ok(())).unwrap());
        // Even when the target carries the new name.
        seen.node.name = "Other".into();
        target.name = "Other".into();
        assert!(check(&seen, &target, ControlVerb::Fill, || Ok(())).is_err());
    }

    #[test]
    fn a_missing_action_is_unsupported_and_no_error() {
        assert!(!check(&seen(), &target(), ControlVerb::Press, || Ok(())).unwrap());
    }
}
