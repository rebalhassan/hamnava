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

fn system(command: &str, value: Option<&str>) -> ToolCall {
    ToolCall::SystemCommand {
        command: command.into(),
        value: value.map(Into::into),
    }
}

#[test]
fn system_commands_come_from_the_fixed_list() {
    for (input, expected) in [
        (json!({"command":"maximize"}), system("maximize", None)),
        (json!({"command":"mute","value":""}), system("mute", None)),
        (json!({"command":"mute","value":null}), system("mute", None)),
        (
            json!({"command":"set_volume","value":"30"}),
            system("set_volume", Some("30")),
        ),
        (
            json!({"command":"open_settings","value":"display"}),
            system("open_settings", Some("display")),
        ),
    ] {
        let call = parse("system_command", input.clone()).unwrap();
        assert_eq!(call, expected, "{input}");
        assert_eq!(call.name(), "system_command");
        assert!(call.controls_computer() && call.is_state_changing());
        assert!(call.needs_pointer_watch() && call.changes_screen());
    }
    for input in [
        json!({"command":"close"}),
        json!({"command":""}),
        json!({"command":"open_settings"}),
        json!({"command":"open_settings","value":"ms-settings:display"}),
        json!({"command":"set_volume","value":"101"}),
        json!({"command":"set_volume","value":"-1"}),
        json!({"command":"mute","value":"now"}),
    ] {
        let result = parse("system_command", input.clone());
        assert!(can_be_replanned(&result), "{input}: {result:?}");
    }
}

#[test]
fn the_system_command_schema_names_every_command_and_page() {
    let schema = schema_of("system_command");
    assert_eq!(schema["required"], json!(["command"]));
    assert_eq!(
        schema["properties"]["command"]["enum"],
        json!(hamnava_platform::SystemCommand::NAMES)
    );
    let description = crate::schema::builtin_schemas()
        .into_iter()
        .find(|schema| schema.name == "system_command")
        .unwrap()
        .description;
    for (page, _) in hamnava_platform::SettingsPage::ALL {
        assert!(description.contains(page), "{page}");
    }
    assert!(crate::PREAPPROVABLE_TOOLS.contains(&"system_command"));
}

#[test]
fn a_system_value_may_be_a_json_number() {
    assert_eq!(
        parse("system_command", json!({"command":"set_volume","value":30})).unwrap(),
        system("set_volume", Some("30"))
    );
    assert_eq!(
        schema_of("system_command")["properties"]["value"]["type"],
        "string"
    );
}

#[test]
fn every_wrong_system_command_can_be_planned_again() {
    for input in [
        json!({"command":"set_volume","value":101}),
        json!({"command":"set_volume","value":-1}),
        json!({"command":"set_volume","value":30.5}),
        json!({"command":"set_volume","value":[30]}),
        json!({"command":"mute","value":true}),
        json!({"command":"open_settings","value":{"page":"sound"}}),
        json!({"command":7}),
        json!({"command":null}),
        json!({"value":"30"}),
        json!({}),
        json!(null),
    ] {
        let result = parse("system_command", input.clone());
        assert!(can_be_replanned(&result), "{input}: {result:?}");
    }
}

#[test]
fn a_run_without_controls_is_told_to_wait_after_opening_an_app() {
    let wait = |hidden: &[&str]| {
        let hidden = hidden.iter().map(|name| (*name).to_owned()).collect();
        let registry = crate::schema::McpToolRegistry::default();
        crate::schema::offered(crate::role::AgentRole::Main, &registry, &hidden)
            .into_iter()
            .find(|schema| schema.name == "wait")
            .unwrap()
            .description
    };
    let old = "Pause 100-5000 ms, for example after opening an app so its window can appear.";
    assert_eq!(wait(&["wait_for"]), old);
    assert!(!wait(&[]).contains("opening an app"));
}
