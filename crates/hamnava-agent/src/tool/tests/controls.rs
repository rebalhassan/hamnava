//! Calls that find, use and wait for the controls of other apps.
use super::*;

// Callers hand over json! literals; taking them by value reads best.
#[allow(clippy::needless_pass_by_value)]
fn parse(name: &str, input: serde_json::Value) -> Result<ToolCall, AgentError> {
    ToolCall::from_json(json!({"name": name, "input": input}))
}

fn use_control(action: ControlAction, text: Option<&str>) -> ToolCall {
    ToolCall::UseControl {
        target: "#63".into(),
        action,
        text: text.map(Into::into),
    }
}

/// The model is told about these and plans again; other errors end the run.
fn can_be_replanned(result: &Result<ToolCall, AgentError>) -> bool {
    matches!(
        result,
        Err(AgentError::OutOfBounds(_) | AgentError::TextTooLong { .. })
    )
}

#[test]
fn control_calls_parse_and_enforce_their_limits() {
    for (name, input) in [
        ("find_control", json!({"query":"x".repeat(200)})),
        ("show_part", json!({"id":"#51"})),
        (
            "use_control",
            json!({"target":"x".repeat(200),"action":"press"}),
        ),
        (
            "use_control",
            json!({"target":"#60","action":"fill","text":"x".repeat(5_000)}),
        ),
        ("wait_for", json!({"target":"Save as","state":"appears"})),
        (
            "wait_for",
            json!({"target":"Save as","state":"gone","timeout_ms":100}),
        ),
        (
            "wait_for",
            json!({"target":"#60","state":"has_text","text":"a","timeout_ms":10_000}),
        ),
    ] {
        let call = parse(name, input.clone()).unwrap_or_else(|e| panic!("{name} {input}: {e}"));
        assert_eq!(call.name(), name);
        let back: ToolCall = serde_json::from_value(serde_json::to_value(&call).unwrap()).unwrap();
        assert_eq!(back, call);
    }
    for (name, input) in [
        ("find_control", json!({"query":" "})),
        ("find_control", json!({"query":"x".repeat(201)})),
        ("show_part", json!({"id":"x".repeat(201)})),
        ("use_control", json!({"target":"","action":"press"})),
        (
            "use_control",
            json!({"target":"x".repeat(201),"action":"press"}),
        ),
        ("use_control", json!({"target":"#60","action":"fill"})),
        (
            "use_control",
            json!({"target":"#60","action":"fill","text":"x".repeat(5_001)}),
        ),
        (
            "use_control",
            json!({"target":"#60","action":"press","text":"a"}),
        ),
        ("wait_for", json!({"target":" ","state":"gone"})),
        ("wait_for", json!({"target":"x".repeat(201),"state":"gone"})),
        ("wait_for", json!({"target":"#60","state":"has_text"})),
        (
            "wait_for",
            json!({"target":"#60","state":"has_text","text":""}),
        ),
        (
            "wait_for",
            json!({"target":"#60","state":"has_text","text":"x".repeat(5_001)}),
        ),
        (
            "wait_for",
            json!({"target":"#60","state":"gone","timeout_ms":99}),
        ),
        (
            "wait_for",
            json!({"target":"#60","state":"gone","timeout_ms":10_001}),
        ),
    ] {
        let result = parse(name, input.clone());
        assert!(can_be_replanned(&result), "{name} {input}: {result:?}");
    }
    assert!(parse("use_control", json!({"target":"#60","action":"delete"})).is_err());
    assert!(parse("wait_for", json!({"target":"#60","state":"soon"})).is_err());
}

#[test]
fn empty_and_null_optional_fields_count_as_absent() {
    for input in [json!({}), json!(null), json!({"id":null}), json!({"id":""})] {
        assert_eq!(
            parse("show_part", input.clone()).unwrap(),
            ToolCall::ShowPart { id: None },
            "{input}"
        );
    }
    assert_eq!(
        ToolCall::from_json(json!({"name":"show_part"})).unwrap(),
        ToolCall::ShowPart { id: None }
    );
    for text in [json!(null), json!("")] {
        assert_eq!(
            parse(
                "use_control",
                json!({"target":"#63","action":"press","text":text})
            )
            .unwrap(),
            use_control(ControlAction::Press, None)
        );
        assert_eq!(
            parse(
                "wait_for",
                json!({"target":"#63","state":"gone","text":text,"timeout_ms":null})
            )
            .unwrap(),
            ToolCall::WaitFor {
                target: "#63".into(),
                state: ControlState::Gone,
                text: None,
                timeout_ms: None,
            }
        );
    }
    // An empty fill clears the field; only a missing text is a mistake.
    assert_eq!(
        parse(
            "use_control",
            json!({"target":"#63","action":"fill","text":""})
        )
        .unwrap(),
        use_control(ControlAction::Fill, Some(""))
    );
    assert!(can_be_replanned(&parse(
        "use_control",
        json!({"target":"#63","action":"fill","text":null})
    )));
}

#[test]
fn only_use_control_controls_the_computer() {
    let used = use_control(ControlAction::Press, None);
    assert!(used.controls_computer() && used.is_state_changing());
    assert!(used.needs_pointer_watch() && used.changes_screen());
    let wait = parse("wait_for", json!({"target":"#1","state":"gone"})).unwrap();
    for (call, changes_screen) in [
        (ToolCall::FindControl { query: "a".into() }, false),
        (ToolCall::ShowPart { id: None }, false),
        (wait, true),
    ] {
        assert!(!call.controls_computer(), "{}", call.name());
        assert!(!call.is_state_changing(), "{}", call.name());
        assert!(!call.needs_pointer_watch(), "{}", call.name());
        assert_eq!(call.changes_screen(), changes_screen, "{}", call.name());
    }
}

/// The offered schema of `name`.
fn schema_of(name: &str) -> serde_json::Value {
    crate::schema::builtin_schemas()
        .into_iter()
        .find(|schema| schema.name == name)
        .unwrap_or_else(|| panic!("{name} has no schema"))
        .input_schema
}

#[test]
fn control_schemas_require_only_what_the_calls_need() {
    for (name, required) in [
        ("find_control", json!(["query"])),
        ("show_part", json!([])),
        ("use_control", json!(["target", "action"])),
        ("wait_for", json!(["target", "state"])),
    ] {
        assert_eq!(schema_of(name)["required"], required, "{name}");
        assert!(crate::PREAPPROVABLE_TOOLS.contains(&name), "{name}");
    }
}

#[test]
fn every_offered_action_and_state_parses() {
    let listed = |tool: &str, field: &str| {
        let values = schema_of(tool)["properties"][field]["enum"].clone();
        serde_json::from_value::<Vec<String>>(values).unwrap()
    };
    let actions = listed("use_control", "action");
    assert_eq!(actions.len(), 7);
    for action in actions {
        let text = (action == "fill").then_some("a");
        let input = json!({"target":"#1","action":action,"text":text});
        assert!(parse("use_control", input).is_ok(), "{action}");
    }
    let states = listed("wait_for", "state");
    assert_eq!(states.len(), 6);
    for state in states {
        let input = json!({"target":"#1","state":state,"text":"a"});
        assert!(parse("wait_for", input).is_ok(), "{state}");
    }
}
