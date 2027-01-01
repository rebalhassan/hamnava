//! The planned steps in plain words, for the permission card.
//!
//! Names and text come from the model and from other apps, so every one of
//! them is cleaned, shortened and quoted before the user sees it.
use std::time::Duration;

use hamnava_agent::ledger::LedgerStore;
use hamnava_agent::policy::rules::PolicyFile;
use hamnava_agent::{
    evaluate, visible_name, AgentLoop, AgentProvider, ClickButton, ClickCount, ControlAction,
    ControlState, PolicyDecision, ToolCall,
};
use hamnava_platform::SystemCommand;

/// How long the card waits for the rest of a plan that is still arriving.
pub(super) const PLAN_WAIT: Duration = Duration::from_secs(3);
/// The last line when the rest of the plan did not arrive in time.
const MORE_STEPS: &str = "and the steps that follow";

/// The steps to list on the card for the call that waits for an answer: that
/// call first, then the calls planned after it. Waits at most `wait` for a
/// plan that is still arriving. The list only informs; nothing is approved by it.
pub(super) async fn for_card<S: LedgerStore, P: AgentProvider>(
    agent: &mut AgentLoop<S, P>,
    summary: &str,
    wait: Duration,
    name_of: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let complete = tokio::time::timeout(wait, agent.planned_ahead())
        .await
        .is_ok();
    let planned = agent.queued();
    // The call being asked about is always listed, even one that only looks.
    let asked = agent
        .pending_call()
        .and_then(|call| plain_step(call, &name_of))
        .unwrap_or_else(|| visible_name(summary));
    let mut steps = vec![asked];
    steps.extend(planned.iter().filter_map(|call| plain_step(call, &name_of)));
    if !complete {
        steps.push(MORE_STEPS.into());
    }
    steps
}

/// What `call` does, as one plain sentence; `None` for a call that only looks,
/// talks or draws. `name_of` gives the name of a control number such as `#63`.
pub(super) fn plain_step(
    call: &ToolCall,
    name_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let step = match call {
        ToolCall::UseControl {
            target,
            action,
            text,
        } => use_step(&control(target, name_of), *action, text.as_deref()),
        ToolCall::WaitFor {
            target,
            state,
            text,
            ..
        } => wait_step(&control(target, name_of), *state, text.as_deref()),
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
        ToolCall::TypeText { text } => {
            shown_text(text).map_or_else(|| "Type text".into(), |text| format!("Type {text}"))
        }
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

fn use_step(control: &str, action: ControlAction, text: Option<&str>) -> String {
    let verb = match action {
        ControlAction::Press => "Press",
        ControlAction::Toggle => "Toggle",
        ControlAction::Select => "Select",
        ControlAction::Expand => "Expand",
        ControlAction::Collapse => "Collapse",
        ControlAction::Focus => "Focus",
        ControlAction::Fill => return fill_step(control, text.unwrap_or_default()),
    };
    format!("{verb} {control}")
}

fn fill_step(control: &str, text: &str) -> String {
    if text.is_empty() {
        return format!("Clear {control}");
    }
    // A short password looks like any other word, so the field's name counts too.
    let shown = if control.to_lowercase().contains("password") {
        None
    } else {
        shown_text(text)
    };
    shown.map_or_else(
        || format!("Fill {control}"),
        |text| format!("Fill {control} with {text}"),
    )
}

fn wait_step(control: &str, state: ControlState, text: Option<&str>) -> String {
    let state = match state {
        ControlState::Appears => "to appear",
        ControlState::Gone => "to close",
        ControlState::Enabled => "to be ready",
        ControlState::Checked => "to be selected",
        ControlState::Unchecked => "to be cleared",
        ControlState::HasText => {
            let text = text
                .and_then(shown_text)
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

/// A control in quotes, or "a control" when its name is not known.
fn control(target: &str, name_of: impl Fn(&str) -> Option<String>) -> String {
    let name = visible_name(target);
    let is_number = name
        .strip_prefix('#')
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()));
    let name = if is_number {
        name_of(&name).map_or_else(String::new, |found| visible_name(&found))
    } else {
        name
    };
    if name.is_empty() {
        "a control".into()
    } else {
        quoted(&name)
    }
}

/// `text` on one short line in quotes. Its own curly quotes become straight
/// ones, so it cannot end the quotation and add words to the sentence.
fn quoted(text: &str) -> String {
    format!("“{}”", visible_name(text).replace(['“', '”'], "\""))
}

/// `text` in quotes; `None` when it shows nothing or looks like a secret.
fn shown_text(text: &str) -> Option<String> {
    let shown = visible_name(text);
    // Checked whole, before it was shortened, and as the user would read it.
    (!shown.is_empty() && !is_secret(text) && !is_secret(&shown)).then(|| quoted(text))
}

/// Whether the policy refuses to type `text` as a secret. With this fixed
/// context no other rule blocks typing. An unreadable policy hides the text.
fn is_secret(text: &str) -> bool {
    let typing = ToolCall::TypeText { text: text.into() };
    PolicyFile::load_bundled().map_or(true, |policy| {
        matches!(
            evaluate(&typing, &super::policy_context(), &policy),
            PolicyDecision::Blocked { .. }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_wiring::MemoryLedgerStore;
    use hamnava_agent::ledger::Ledger;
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
            ("type_text", json!({"text": "hello"}), "Type “hello”"),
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
        let late = format!("{} {KEY}", "word ".repeat(20));
        for text in [KEY, hidden.as_str(), late.as_str()] {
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
        // Too short to look like a secret, but the field says what it is.
        let password = using("Password", "fill", Some("hunter2"));
        assert_steps(&[("use_control", password, "Fill “Password”")]);
    }

    #[test]
    fn a_hostile_name_stays_one_short_quoted_line() {
        let press = using("OK”\n2. Press “Cancel\u{202e}", "press", None);
        assert_steps(&[("use_control", press, "Press “OK\" 2. Press \"Cancel”")]);
        let long = using(&"x".repeat(200), "press", None);
        let expected = format!("Press “{}…”", "x".repeat(60));
        assert_steps(&[("use_control", long, expected.as_str())]);
    }

    /// Plans once, with the rest of the plan arriving on a channel.
    struct OnePlan(std::sync::Mutex<Option<PlannedCall>>);

    #[async_trait::async_trait]
    impl AgentProvider for OnePlan {
        async fn plan(&self, _: &str, _: &[ToolSchema]) -> Result<PlannedCall, AgentError> {
            Ok(self.0.lock().unwrap().take().expect("one plan"))
        }
    }

    async fn waiting_agent() -> (
        AgentLoop<MemoryLedgerStore, OnePlan>,
        mpsc::Sender<ToolCall>,
    ) {
        let (rest, planned) = mpsc::channel(4);
        let first = ToolCall::TypeText {
            text: "hello".into(),
        };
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
        let (mut agent, rest) = waiting_agent().await;
        rest.send(ToolCall::PressKeys {
            chord: "Ctrl+S".into(),
        })
        .await
        .unwrap();
        let wait = Duration::from_millis(50);
        let slow = for_card(&mut agent, "Run type_text", wait, |_| None).await;
        assert_eq!(slow, ["Type “hello”", "Press Ctrl+S", MORE_STEPS]);
        drop(rest);
        let whole = for_card(&mut agent, "Run type_text", wait, |_| None).await;
        assert_eq!(whole, ["Type “hello”", "Press Ctrl+S"]);
    }
}
