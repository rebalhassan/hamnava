//! The planned steps in plain words, for the permission card.
//!
//! Names and text come from the model and from other apps, so every one of
//! them is cleaned, shortened and quoted before the user sees it.
use std::time::Duration;

use hamnava_agent::ledger::LedgerStore;
use hamnava_agent::{
    looks_like_secret, visible_name, AgentLoop, AgentProvider, ClickButton, ClickCount,
    ControlAction, ControlState, ToolCall,
};
use hamnava_platform::SystemCommand;

/// How long the card waits for the rest of a plan that is still arriving.
pub(super) const PLAN_WAIT: Duration = Duration::from_secs(3);
/// The last line when the rest of the plan did not arrive in time.
const MORE_STEPS: &str = "and the steps that follow";

/// The steps to list on the card for the call that waits for an answer: that
/// call first, then the calls planned after it. For a call that controls the
/// computer it waits at most `wait` for a plan that is still arriving; other
/// calls are approved on their own, so their card comes at once. The list only
/// informs; nothing is approved by it.
pub(super) async fn for_card<S: LedgerStore, P: AgentProvider>(
    agent: &mut AgentLoop<S, P>,
    summary: &str,
    wait: Duration,
    name_of: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let waits = agent
        .pending_call()
        .is_some_and(ToolCall::controls_computer);
    let wait = if waits { wait } else { Duration::ZERO };
    // Without a wait this still takes in what has arrived.
    let complete = tokio::time::timeout(wait, agent.planned_ahead())
        .await
        .is_ok();
    let asked = agent.pending_call().cloned();
    let calls: Vec<ToolCall> = asked.into_iter().chain(agent.queued()).collect();
    let mut steps = plain_steps(&calls, summary, name_of);
    if waits && !complete {
        steps.push(MORE_STEPS.into());
    }
    steps
}

/// The lines for `calls`, the one being asked about first. Typed text is shown
/// only when it is clear that it goes into a field that may show it.
fn plain_steps(
    calls: &[ToolCall],
    summary: &str,
    name_of: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut steps = Vec::new();
    let mut typing_into: Option<String> = None;
    for (index, call) in calls.iter().enumerate() {
        let step = match call {
            ToolCall::TypeText { text } => Some(type_step(
                text_for(typing_into.as_deref(), text)
                    .filter(|_| !leaves_field(text))
                    .as_deref(),
            )),
            _ => plain_step(call, &name_of),
        };
        typing_into = field_after(typing_into, call, &name_of);
        // The call being asked about is always listed, even one that only looks.
        steps.extend(step.or_else(|| (index == 0).then(|| visible_name(summary))));
    }
    steps
}

/// The name of the text field that surely has the keyboard after `call`, when
/// `field` had it before. Anything not named here makes that unclear, so a
/// tool added later hides the text typed after it.
fn field_after(
    field: Option<String>,
    call: &ToolCall,
    name_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    match call {
        ToolCall::ClickOn {
            description: target,
            button: ClickButton::Left,
            ..
        }
        | ToolCall::UseControl {
            target,
            action: ControlAction::Focus,
            ..
        } => known_name(target, name_of).filter(|name| is_text_field(name)),
        ToolCall::TypeText { text } if !leaves_field(text) => field,
        ToolCall::PressKeys { chord } if stays_in_field(chord) => field,
        _ => None,
    }
}

/// Whether a name ends in words for a text field, as in "File name edit".
/// "Budget document" and "Add field" are as often a file or a button.
/// "Edit" alone is more often a menu or a button.
fn is_text_field(name: &str) -> bool {
    let words = name_words(name);
    match words.as_slice() {
        [.., before, last] => match last.as_str() {
            "edit" | "textbox" | "editor" => true,
            "box" | "field" | "input" => matches!(before.as_str(), "text" | "search"),
            _ => false,
        },
        _ => false,
    }
}

/// Whether typing `text` presses Tab or Enter on the way, or the like.
fn leaves_field(text: &str) -> bool {
    text.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// Whether a chord edits the field it is pressed in. Tab and Enter, for
/// example, can lead from a user name to the password.
fn stays_in_field(chord: &str) -> bool {
    ["ctrl+a", "cmd+a", "backspace", "delete"]
        .iter()
        .any(|known| chord.eq_ignore_ascii_case(known))
}

/// What `call` does, as one plain sentence; `None` for a call that only looks,
/// talks or draws. `name_of` gives the name of a control number such as `#63`.
/// A single call does not say where typed text goes, so that text is left out.
pub(super) fn plain_step(
    call: &ToolCall,
    name_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let step = match call {
        ToolCall::UseControl {
            target,
            action,
            text,
        } => use_step(
            known_name(target, name_of).as_deref(),
            *action,
            text.as_deref(),
        ),
        ToolCall::WaitFor {
            target,
            state,
            text,
            ..
        } => wait_step(
            known_name(target, name_of).as_deref(),
            *state,
            text.as_deref(),
        ),
        ToolCall::SystemCommand { command, value } => system_step(command, value.as_deref()),
        ToolCall::MovePointer { .. } => "Move the pointer".into(),
        ToolCall::Click { button, count, .. } => {
            format!("{} a point on the screen", click_words(*button, *count))
        }
        ToolCall::ClickOn {
            description,
            button,
            count,
        } => format!("{} {}", click_words(*button, *count), quoted(description)),
        ToolCall::Scroll { .. } => "Scroll".into(),
        ToolCall::Drag { .. } => "Drag on the screen".into(),
        ToolCall::TypeText { .. } => type_step(None),
        ToolCall::PressKeys { chord } => format!("Press {}", visible_name(chord)),
        ToolCall::OpenApplication { app_id } => format!("Open {}", quoted(app_id)),
        ToolCall::FocusWindow { .. } => "Switch to another window".into(),
        ToolCall::OpenUrl { url } => format!("Open {}", quoted(url)),
        ToolCall::WriteClipboard { text } => shown_text(text).map_or_else(
            || "Put text on the clipboard".into(),
            |text| format!("Put {text} on the clipboard"),
        ),
        ToolCall::Remember { fact } => shown_text(fact).map_or_else(
            || "Remember a fact".into(),
            |fact| format!("Remember {fact}"),
        ),
        ToolCall::WriteFile { path, .. } => format!("Write the file {}", quoted(path)),
        ToolCall::EditFile { path, .. } => format!("Edit the file {}", quoted(path)),
        ToolCall::SaveDocument { path, .. } => format!("Save the document {}", quoted(path)),
        ToolCall::MovePath { from, to } => format!("Move {} to {}", quoted(from), quoted(to)),
        ToolCall::TrashPath { path } => format!("Move {} to the recycle bin", quoted(path)),
        ToolCall::DownloadFile { url, path } => {
            format!("Download {} to {}", quoted(url), quoted(path))
        }
        ToolCall::Mcp { server, tool, .. } => {
            format!("Run {} from {}", quoted(tool), quoted(server))
        }
        // Listed by name, so a new tool has to be given its words here.
        ToolCall::Observe
        | ToolCall::Wait { .. }
        | ToolCall::AskUser { .. }
        | ToolCall::Done { .. }
        | ToolCall::ListWindows
        | ToolCall::ReadClipboard
        | ToolCall::Recall { .. }
        | ToolCall::Draw { .. }
        | ToolCall::Canvas { .. }
        | ToolCall::OpenCanvas { .. }
        | ToolCall::CanvasAssets { .. }
        | ToolCall::SpawnAgent { .. }
        | ToolCall::MessageAgent { .. }
        | ToolCall::ListAgents
        | ToolCall::StopAgent { .. }
        | ToolCall::SetTasks { .. }
        | ToolCall::Report(_)
        | ToolCall::ListDir { .. }
        | ToolCall::ReadFile { .. }
        | ToolCall::FindFiles { .. }
        | ToolCall::ReadDocument { .. }
        | ToolCall::WebSearch { .. }
        | ToolCall::FetchUrl { .. }
        | ToolCall::FindControl { .. }
        | ToolCall::ShowPart { .. } => return None,
    };
    Some(step)
}

fn type_step(shown: Option<&str>) -> String {
    shown.map_or_else(|| "Type text".into(), |text| format!("Type {text}"))
}

fn use_step(name: Option<&str>, action: ControlAction, text: Option<&str>) -> String {
    let verb = match action {
        ControlAction::Press => "Press",
        ControlAction::Toggle => "Toggle",
        ControlAction::Select => "Select",
        ControlAction::Expand => "Expand",
        ControlAction::Collapse => "Collapse",
        ControlAction::Focus => "Focus",
        ControlAction::Fill => return fill_step(name, text.unwrap_or_default()),
    };
    format!("{verb} {}", control(name))
}

fn fill_step(name: Option<&str>, text: &str) -> String {
    let control = control(name);
    if text.is_empty() {
        return format!("Clear {control}");
    }
    text_for(name, text).map_or_else(
        || format!("Fill {control}"),
        |text| format!("Fill {control} with {text}"),
    )
}

fn wait_step(name: Option<&str>, state: ControlState, text: Option<&str>) -> String {
    let control = control(name);
    let state = match state {
        ControlState::Appears => "to appear",
        ControlState::Gone => "to close",
        ControlState::Enabled => "to be ready",
        ControlState::Checked => "to be selected",
        ControlState::Unchecked => "to be cleared",
        ControlState::HasText => {
            let text = text
                .and_then(|text| text_for(name, text))
                .unwrap_or_else(|| "some text".into());
            return format!("Wait for {control} to show {text}");
        }
    };
    format!("Wait for {control} {state}")
}

fn system_step(command: &str, value: Option<&str>) -> String {
    let words = match SystemCommand::parse(command, value) {
        Ok(SystemCommand::Minimize) => "Minimize the window",
        Ok(SystemCommand::Maximize) => "Maximize the window",
        Ok(SystemCommand::Restore) => "Restore the window",
        Ok(SystemCommand::LeftHalf) => "Move the window to the left half of the screen",
        Ok(SystemCommand::RightHalf) => "Move the window to the right half of the screen",
        Ok(SystemCommand::OpenSettings(_)) => {
            let page = value.unwrap_or_default().replace('_', " ");
            return format!("Open the {page} settings");
        }
        Ok(SystemCommand::SetVolume(volume)) => return format!("Set the volume to {volume}"),
        Ok(SystemCommand::Mute) => "Mute the sound",
        Ok(SystemCommand::Unmute) => "Unmute the sound",
        Ok(SystemCommand::PlayPause) => "Play or pause media",
        Ok(SystemCommand::NextTrack) => "Play the next track",
        Ok(SystemCommand::PreviousTrack) => "Play the previous track",
        // Planned calls were checked already, so this names nothing.
        Err(_) => "Run a system command",
    };
    words.into()
}

const fn click_words(button: ClickButton, count: ClickCount) -> &'static str {
    match (button, count) {
        (ClickButton::Left, ClickCount::One) => "Click",
        (ClickButton::Left, ClickCount::Two) => "Double-click",
        (ClickButton::Right, ClickCount::One) => "Right-click",
        (ClickButton::Right, ClickCount::Two) => "Double right-click",
        (ClickButton::Middle, ClickCount::One) => "Middle-click",
        (ClickButton::Middle, ClickCount::Two) => "Double middle-click",
    }
}

/// The whole name of the control a call means, if it is known.
fn known_name(target: &str, name_of: impl Fn(&str) -> Option<String>) -> Option<String> {
    let shown = visible_name(target);
    let is_number = shown
        .strip_prefix('#')
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()));
    let name = if is_number {
        name_of(&shown)?
    } else {
        target.to_owned()
    };
    (!visible_name(&name).is_empty()).then_some(name)
}

/// A control in quotes, or "a control" when its name is not known.
fn control(name: Option<&str>) -> String {
    name.map_or_else(|| "a control".into(), quoted)
}

/// `text` in quotes when it goes into a field that may show it. A short
/// password looks like any other word, so only the field's name can tell.
fn text_for(field: Option<&str>, text: &str) -> Option<String> {
    field
        .filter(|name| !is_private_field(name))
        .and_then(|_| shown_text(text))
}

/// Whether a field's name says that it takes a password or a code.
fn is_private_field(name: &str) -> bool {
    /// Found anywhere in the name, with its spaces and signs left out.
    const PARTS: [&str; 14] = [
        "password",
        "passcode",
        "passphrase",
        "passwd",
        "onetimecode",
        "verificationcode",
        "securitycode",
        "authenticator",
        "cvv",
        "cvc",
        "گذرواژه",
        "پسورد",
        "کلمهعبور",
        "رمزعبور",
    ];
    /// Whole words only: "Shipping", "Footprint" and the Persian word for
    /// cryptocurrency hold some of these letters too.
    const WORDS: [&str; 5] = ["pin", "otp", "2fa", "csc", "رمز"];
    let words = name_words(name);
    let joined = words.concat();
    PARTS.iter().any(|part| joined.contains(part))
        || words
            .iter()
            // Persian joins the parts of one word with a zero-width non-joiner.
            .chain(&name_words(&name.replace('\u{200c}', " ")))
            .any(|word| WORDS.contains(&word.as_str()))
}

/// The words of a name in lower case, with their English and Persian letters
/// and digits only, so that no invisible character can hide one.
fn name_words(name: &str) -> Vec<String> {
    let is_persian = |c| {
        matches!(
            c,
            '\u{620}'..='\u{63f}' | '\u{641}'..='\u{64a}' | '\u{671}'..='\u{6d3}'
        )
    };
    name.split(|c: char| {
        c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '،' | '؛' | '؟')
    })
    .map(|word| {
        word.chars()
            .filter(|c| c.is_ascii_alphanumeric() || is_persian(*c))
            .map(|c| c.to_ascii_lowercase())
            .collect()
    })
    .filter(|word: &String| !word.is_empty())
    .collect()
}

/// `text` on one short line in quotes. Its own curly quotes become straight
/// ones, so it cannot end the quotation and add words to the sentence.
fn quoted(text: &str) -> String {
    format!("“{}”", visible_name(text).replace(['“', '”'], "\""))
}

/// `text` in quotes; `None` when it shows nothing or looks like a secret.
fn shown_text(text: &str) -> Option<String> {
    (!visible_name(text).is_empty() && !looks_like_secret(text)).then(|| quoted(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_wiring::MemoryLedgerStore;
    use hamnava_agent::ledger::Ledger;
    use hamnava_agent::policy::rules::PolicyFile;
    use hamnava_agent::{AgentError, AgentLoopLimits, PlanStream, PlannedCall, ToolSchema};
    use hamnava_memory::SqliteSchemaMigrator;
    use serde_json::json;
    use tokio::sync::mpsc;

    const KEY: &str = "sk-ANTAPIKEY1234567890abcdef";

    fn step(name: &str, input: &serde_json::Value) -> Option<String> {
        let call = serde_json::from_value(json!({"name": name, "input": input})).unwrap();
        plain_step(&call, |id| (id == "#63").then(|| "Save\nbutton".into()))
    }

    fn assert_steps(cases: &[(&str, serde_json::Value, &str)]) {
        for (name, input, expected) in cases {
            assert_eq!(step(name, input).as_deref(), Some(*expected), "{name}");
        }
    }

    fn using(target: &str, action: &str, text: Option<&str>) -> serde_json::Value {
        json!({"target": target, "action": action, "text": text})
    }

    #[test]
    fn steps_read_as_plain_sentences() {
        for (target, action, text, expected) in [
            (
                "File name",
                "fill",
                Some("notes.txt"),
                "Fill “File name” with “notes.txt”",
            ),
            ("File name", "fill", Some(""), "Clear “File name”"),
            ("Save", "press", None, "Press “Save”"),
            ("#63", "press", None, "Press “Save button”"),
            ("#7", "press", None, "Press a control"),
            ("Dark mode", "toggle", None, "Toggle “Dark mode”"),
        ] {
            assert_steps(&[("use_control", using(target, action, text), expected)]);
        }
        assert_steps(&[
            (
                "wait_for",
                json!({"target": "Save as", "state": "gone"}),
                "Wait for “Save as” to close",
            ),
            (
                "wait_for",
                json!({"target": "#7", "state": "appears"}),
                "Wait for a control to appear",
            ),
            (
                "wait_for",
                json!({"target": "Status", "state": "has_text", "text": "Done"}),
                "Wait for “Status” to show “Done”",
            ),
            (
                "system_command",
                json!({"command": "set_volume", "value": "30"}),
                "Set the volume to 30",
            ),
            (
                "system_command",
                json!({"command": "open_settings", "value": "date_time"}),
                "Open the date time settings",
            ),
        ]);
    }

    #[test]
    fn the_older_tools_read_as_plain_sentences_too() {
        let click = json!({"description": "Downloads link", "button": "left", "count": "2"});
        assert_steps(&[
            ("click_on", click, "Double-click “Downloads link”"),
            ("press_keys", json!({"chord": "Ctrl+S"}), "Press Ctrl+S"),
            (
                "open_application",
                json!({"app_id": "Spotify"}),
                "Open “Spotify”",
            ),
            (
                "open_url",
                json!({"url": "https://a.example/"}),
                "Open “https://a.example/”",
            ),
            (
                "trash_path",
                json!({"path": "old.txt"}),
                "Move “old.txt” to the recycle bin",
            ),
        ]);
    }

    #[test]
    fn a_call_that_only_looks_is_no_step() {
        for (name, input) in [
            ("find_control", json!({"query": "save"})),
            ("show_part", json!({})),
            ("read_file", json!({"path": "a.txt"})),
            ("wait", json!({"ms": 500})),
            ("done", json!({"summary": "ok"})),
        ] {
            assert_eq!(step(name, &input), None, "{name}");
        }
    }

    #[test]
    fn a_secret_is_never_shown() {
        let hidden = KEY.replace("API", "A\u{200b}PI");
        let joined = KEY.replace("API", "A\u{200d}PI");
        let late = format!("{} {joined}", "word ".repeat(20));
        for text in [KEY, hidden.as_str(), joined.as_str(), late.as_str()] {
            assert_steps(&[
                (
                    "use_control",
                    using("Key", "fill", Some(text)),
                    "Fill “Key”",
                ),
                ("type_text", json!({"text": text}), "Type text"),
                (
                    "write_clipboard",
                    json!({"text": text}),
                    "Put text on the clipboard",
                ),
                ("remember", json!({"fact": text}), "Remember a fact"),
                (
                    "wait_for",
                    json!({"target": "Key", "state": "has_text", "text": text}),
                    "Wait for “Key” to show some text",
                ),
            ]);
        }
        assert_eq!(
            lines(&[click_on("Notes edit"), typing(KEY)]),
            ["Click “Notes edit”", "Type text"]
        );
    }

    #[test]
    fn a_hostile_name_stays_one_short_quoted_line() {
        let press = using("OK”\n2. Press “Cancel\u{202e}", "press", None);
        assert_steps(&[("use_control", press, "Press “OK\" 2. Press \"Cancel”")]);
        let long = using(&"x".repeat(200), "press", None);
        let expected = format!("Press “{}…”", "x".repeat(60));
        assert_steps(&[("use_control", long, expected.as_str())]);
    }

    /// The card's lines for `calls`, where only `#63` has a known name.
    fn lines(calls: &[(&str, serde_json::Value)]) -> Vec<String> {
        let calls: Vec<ToolCall> = calls
            .iter()
            .map(|(name, input)| {
                serde_json::from_value(json!({"name": name, "input": input})).unwrap()
            })
            .collect();
        plain_steps(&calls, "the summary", |id| {
            (id == "#63").then(|| "User name edit".into())
        })
    }

    fn click_on(target: &str) -> (&'static str, serde_json::Value) {
        (
            "click_on",
            json!({"description": target, "button": "left", "count": "1"}),
        )
    }

    fn typing(text: &str) -> (&'static str, serde_json::Value) {
        ("type_text", json!({"text": text}))
    }

    fn pressing(chord: &str) -> (&'static str, serde_json::Value) {
        ("press_keys", json!({"chord": chord}))
    }

    #[test]
    fn a_password_field_or_an_unknown_one_never_shows_its_text() {
        let far = format!("{} password", "long ".repeat(20));
        for name in [
            "Password",
            "NEW PASSWORD edit",
            "Passcode",
            "PIN",
            "Card pin:",
            "One-time code",
            "OTP",
            "Verification code",
            "CVV2",
            "Security code",
            "Pass\u{200d}word",
            far.as_str(),
        ] {
            let fill = step("use_control", &using(name, "fill", Some("hunter2"))).unwrap();
            assert!(fill.starts_with("Fill “"), "{fill}");
            let wait = json!({"target": name, "state": "has_text", "text": "hunter2"});
            let wait = step("wait_for", &wait).unwrap();
            let typed = lines(&[click_on(name), typing("hunter2")]);
            assert_eq!(typed.last().unwrap(), "Type text", "{name}");
            for line in [&fill, &wait] {
                assert!(!line.contains("hunter2"), "{line}");
            }
        }
        assert_steps(&[
            (
                "use_control",
                using("#12", "fill", Some("hunter2")),
                "Fill a control",
            ),
            (
                "use_control",
                using("#63", "fill", Some("rebal")),
                "Fill “Save button” with “rebal”",
            ),
            (
                "use_control",
                using("Shipping address", "fill", Some("Main St")),
                "Fill “Shipping address” with “Main St”",
            ),
        ]);
    }

    fn focus(target: &str) -> (&'static str, serde_json::Value) {
        ("use_control", using(target, "focus", None))
    }

    /// The last line, for the text typed after `before`.
    fn typed_after(before: &[(&str, serde_json::Value)], text: &str) -> String {
        let mut calls = before.to_vec();
        calls.push(typing(text));
        lines(&calls).pop().unwrap()
    }

    #[test]
    fn typed_text_shows_right_after_a_named_text_field_gets_the_keyboard() {
        for before in [
            vec![click_on("User name edit")],
            vec![click_on("Address text field")],
            vec![click_on("Notes text box")],
            vec![click_on("Chat text input")],
            vec![click_on("Code Editor")],
            vec![focus("Search box")],
            vec![focus("#63")],
            vec![click_on("Notes edit"), pressing("Ctrl+A")],
            vec![click_on("Notes edit"), typing("first")],
        ] {
            assert_eq!(typed_after(&before, "hello"), "Type “hello”", "{before:?}");
        }
    }

    #[test]
    fn typed_text_is_hidden_unless_it_is_clear_where_it_goes() {
        let click = |button: &str| {
            (
                "click_on",
                json!({"description": "Notes edit", "button": button, "count": "1"}),
            )
        };
        for before in [
            vec![],
            vec![
                ("use_control", using("Next button", "press", None)),
                (
                    "wait_for",
                    json!({"target": "Password edit", "state": "appears"}),
                ),
            ],
            vec![click_on("Sign in button"), ("wait", json!({"ms": 500}))],
            vec![click_on("Sign in button")],
            vec![click_on("User name")],
            vec![click_on("Edit")],
            vec![click_on("Edit button")],
            vec![click_on("Budget document")],
            vec![click_on("Add field")],
            vec![click_on("Chat input")],
            vec![click_on("Password edit")],
            vec![focus("#12")],
            vec![click("right")],
        ] {
            assert_eq!(typed_after(&before, "hunter2"), "Type text", "{before:?}");
        }
    }

    #[test]
    fn any_other_step_makes_it_unclear_where_text_goes() {
        let on_notes = |action: &str| ("use_control", using("Notes edit", action, None));
        for between in [
            pressing("Tab"),
            pressing("Enter"),
            on_notes("press"),
            on_notes("toggle"),
            on_notes("select"),
            on_notes("expand"),
            on_notes("collapse"),
            ("use_control", using("Notes edit", "fill", Some("a"))),
            ("wait", json!({"ms": 100})),
            (
                "wait_for",
                json!({"target": "Notes edit", "state": "enabled"}),
            ),
            ("open_application", json!({"app_id": "Spotify"})),
            // Nothing names these in the rule, as with a tool added later.
            ("system_command", json!({"command": "mute"})),
            ("find_control", json!({"query": "a"})),
            ("recall", json!({"query": "a"})),
            ("mcp", json!({"server": "s", "tool": "t", "arguments": {}})),
        ] {
            let before = [click_on("User name edit"), between];
            assert_eq!(typed_after(&before, "hunter2"), "Type text", "{before:?}");
        }
    }

    #[test]
    fn text_that_leaves_its_field_is_hidden_and_so_is_what_follows() {
        for text in ["rebal\thunter2", "rebal\nhunter2", "rebal\r", "a\u{2028}b"] {
            let field = click_on("User name edit");
            assert_eq!(
                typed_after(std::slice::from_ref(&field), text),
                "Type text",
                "{text:?}"
            );
            let after = typed_after(&[field, typing(text)], "hunter2");
            assert_eq!(after, "Type text", "{text:?}");
        }
    }

    #[test]
    fn the_names_of_private_fields_are_known_in_english_and_persian() {
        for name in [
            "Passphrase",
            "passwd",
            "2FA code",
            "Authenticator code",
            "CSC",
            "\u{631}\u{645}\u{632}",
            "\u{631}\u{645}\u{632} \u{639}\u{628}\u{648}\u{631}",
            "\u{631}\u{645}\u{632}\u{200c}\u{639}\u{628}\u{648}\u{631}",
            "\u{6af}\u{630}\u{631}\u{648}\u{627}\u{698}\u{647}",
            "\u{6af}\u{630}\u{631}\u{200c}\u{648}\u{627}\u{698}\u{647}",
            "\u{67e}\u{633}\u{648}\u{631}\u{62f}",
            // Other words for a password, in two words and joined.
            "\u{6a9}\u{644}\u{645}\u{647} \u{639}\u{628}\u{648}\u{631}",
            "\u{6a9}\u{644}\u{645}\u{647}\u{200c}\u{639}\u{628}\u{648}\u{631}",
            "\u{631}\u{645}\u{632}\u{639}\u{628}\u{648}\u{631}",
        ] {
            assert!(is_private_field(name), "{name:?}");
        }
        for name in [
            "Shipping address",
            "Footprint",
            "Room 2 fabric",
            // Cryptocurrency: it starts with the Persian word for "password".
            "\u{631}\u{645}\u{632}\u{627}\u{631}\u{632}",
            "\u{646}\u{627}\u{645}",
        ] {
            assert!(!is_private_field(name), "{name:?}");
        }
    }

    /// Plans once, with the rest of the plan arriving on a channel.
    struct OnePlan(std::sync::Mutex<Option<PlannedCall>>);

    #[async_trait::async_trait]
    impl AgentProvider for OnePlan {
        async fn plan(&self, _: &str, _: &[ToolSchema]) -> Result<PlannedCall, AgentError> {
            Ok(self.0.lock().unwrap().take().expect("one plan"))
        }
    }

    async fn waiting_agent(
        first: ToolCall,
    ) -> (
        AgentLoop<MemoryLedgerStore, OnePlan>,
        mpsc::Sender<ToolCall>,
    ) {
        let (rest, planned) = mpsc::channel(4);
        let plan = PlannedCall::Stream(first, String::new(), PlanStream::new(planned, None));
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        SqliteSchemaMigrator.migrate_to_latest(&mut conn).unwrap();
        let mut agent = AgentLoop::new(
            "run".into(),
            "type".into(),
            Ledger::new(MemoryLedgerStore::new(conn)),
            PolicyFile::load_bundled().unwrap(),
            OnePlan(std::sync::Mutex::new(Some(plan))),
            AgentLoopLimits {
                max_steps: 30,
                max_wall_seconds: 180,
                max_consecutive_failures: 5,
                max_ask_user_calls: 3,
            },
            super::super::policy_context(),
        );
        agent.run_step().await.unwrap();
        assert!(agent.pending_call().is_some());
        (agent, rest)
    }

    #[tokio::test]
    async fn a_slow_plan_lists_what_arrived_and_says_more_follows() {
        let (mut agent, rest) = waiting_agent(ToolCall::ClickOn {
            description: "Notes edit".into(),
            button: ClickButton::Left,
            count: ClickCount::One,
        })
        .await;
        rest.send(ToolCall::TypeText {
            text: "hello".into(),
        })
        .await
        .unwrap();
        let wait = Duration::from_millis(50);
        let slow = for_card(&mut agent, "Run click_on", wait, |_| None).await;
        assert_eq!(slow, ["Click “Notes edit”", "Type “hello”", MORE_STEPS]);
        drop(rest);
        let whole = for_card(&mut agent, "Run click_on", wait, |_| None).await;
        assert_eq!(whole, ["Click “Notes edit”", "Type “hello”"]);
    }

    #[tokio::test]
    async fn a_card_for_a_file_does_not_wait_for_the_rest_of_the_plan() {
        let (mut agent, rest) = waiting_agent(ToolCall::TrashPath {
            path: "old.txt".into(),
        })
        .await;
        let started = std::time::Instant::now();
        let steps = for_card(&mut agent, "Run trash_path", PLAN_WAIT, |_| None).await;
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(steps.len(), 1, "{steps:?}");
        // What is there already is listed as before.
        rest.send(ToolCall::TypeText {
            text: "hello".into(),
        })
        .await
        .unwrap();
        let steps = for_card(&mut agent, "Run trash_path", PLAN_WAIT, |_| None).await;
        assert_eq!(steps.len(), 2, "{steps:?}");
    }
}
