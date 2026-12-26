//! Stage 2: file, document and web tool calls — parsing, caps, flags.
use super::*;
use crate::tool::DocumentFormat;

// Callers hand over json! literals; taking them by value reads best.
#[allow(clippy::needless_pass_by_value)]
fn parse(name: &str, input: serde_json::Value) -> Result<ToolCall, AgentError> {
    ToolCall::from_json(serde_json::json!({"name": name, "input": input}))
}

fn long(n: usize) -> String {
    "a".repeat(n)
}

const TWELVE: [&str; 12] = [
    "list_dir",
    "read_file",
    "find_files",
    "write_file",
    "edit_file",
    "move_path",
    "trash_path",
    "read_document",
    "save_document",
    "web_search",
    "fetch_url",
    "download_file",
];

fn one_of_each() -> Vec<ToolCall> {
    vec![
        ToolCall::ListDir {
            path: "C:/docs".into(),
        },
        ToolCall::ReadFile {
            path: "C:/docs/a.txt".into(),
            offset: None,
        },
        ToolCall::FindFiles {
            root: "C:/docs".into(),
            name: None,
            text: None,
        },
        ToolCall::WriteFile {
            path: "C:/docs/a.txt".into(),
            content: "hi".into(),
        },
        ToolCall::EditFile {
            path: "C:/docs/a.txt".into(),
            old: "a".into(),
            new: "b".into(),
        },
        ToolCall::MovePath {
            from: "C:/docs/a".into(),
            to: "C:/docs/b".into(),
        },
        ToolCall::TrashPath {
            path: "C:/docs/a".into(),
        },
        ToolCall::ReadDocument {
            path: "C:/docs/a.pdf".into(),
            offset: None,
        },
        ToolCall::SaveDocument {
            path: "C:/docs/a.docx".into(),
            format: DocumentFormat::Docx,
            markdown: "# Hi".into(),
        },
        ToolCall::WebSearch {
            query: "tides".into(),
        },
        ToolCall::FetchUrl {
            url: "https://a.example/x".into(),
            offset: None,
        },
        ToolCall::DownloadFile {
            url: "https://a.example/x.zip".into(),
            path: "C:/docs/x.zip".into(),
        },
    ]
}

#[test]
fn every_new_variant_names_itself_in_snake_case() {
    let names: Vec<String> = one_of_each()
        .iter()
        .map(|c| c.name().into_owned())
        .collect();
    assert_eq!(names, TWELVE.map(String::from).to_vec());
}

#[test]
fn every_new_variant_round_trips_through_serde() {
    for call in one_of_each() {
        let json = serde_json::to_value(&call).unwrap();
        assert_eq!(json["name"], call.name().as_ref());
        let back: ToolCall = serde_json::from_value(json).unwrap();
        assert_eq!(back, call);
    }
}

#[test]
fn the_twelve_are_builtin_tool_names_with_schemas() {
    for name in TWELVE {
        assert!(
            BUILTIN_TOOL_NAMES.contains(&name),
            "{name} not a builtin name"
        );
        assert!(
            crate::schema::builtin_schemas()
                .iter()
                .any(|s| s.name == name),
            "{name} has no schema"
        );
    }
}

#[test]
fn file_reading_calls_parse() {
    assert_eq!(
        parse("list_dir", serde_json::json!({"path":"C:/docs"})).unwrap(),
        ToolCall::ListDir {
            path: "C:/docs".into()
        }
    );
    assert_eq!(
        parse("read_file", serde_json::json!({"path":"C:/docs/a.txt"})).unwrap(),
        ToolCall::ReadFile {
            path: "C:/docs/a.txt".into(),
            offset: None
        }
    );
    assert_eq!(
        parse(
            "read_file",
            serde_json::json!({"path":"C:/docs/a.txt","offset":4000})
        )
        .unwrap(),
        ToolCall::ReadFile {
            path: "C:/docs/a.txt".into(),
            offset: Some(4000)
        }
    );
    assert_eq!(
        parse("find_files", serde_json::json!({"root":"C:/docs"})).unwrap(),
        ToolCall::FindFiles {
            root: "C:/docs".into(),
            name: None,
            text: None
        }
    );
    assert_eq!(
        parse(
            "find_files",
            serde_json::json!({"root":"C:/docs","name":"*.md","text":"tide"})
        )
        .unwrap(),
        ToolCall::FindFiles {
            root: "C:/docs".into(),
            name: Some("*.md".into()),
            text: Some("tide".into()),
        }
    );
    assert_eq!(
        parse(
            "read_document",
            serde_json::json!({"path":"C:/docs/a.pdf","offset":8000})
        )
        .unwrap(),
        ToolCall::ReadDocument {
            path: "C:/docs/a.pdf".into(),
            offset: Some(8000)
        }
    );
}

#[test]
fn file_changing_calls_parse() {
    assert_eq!(
        parse(
            "write_file",
            serde_json::json!({"path":"C:/docs/a.txt","content":"hi"})
        )
        .unwrap(),
        ToolCall::WriteFile {
            path: "C:/docs/a.txt".into(),
            content: "hi".into()
        }
    );
    assert_eq!(
        parse(
            "edit_file",
            serde_json::json!({"path":"C:/docs/a.txt","old":"a","new":"b"})
        )
        .unwrap(),
        ToolCall::EditFile {
            path: "C:/docs/a.txt".into(),
            old: "a".into(),
            new: "b".into(),
        }
    );
    assert_eq!(
        parse(
            "move_path",
            serde_json::json!({"from":"C:/docs/a","to":"C:/docs/b"})
        )
        .unwrap(),
        ToolCall::MovePath {
            from: "C:/docs/a".into(),
            to: "C:/docs/b".into()
        }
    );
    assert_eq!(
        parse("trash_path", serde_json::json!({"path":"C:/docs/a"})).unwrap(),
        ToolCall::TrashPath {
            path: "C:/docs/a".into()
        }
    );
}

#[test]
fn save_document_parses_both_formats_and_rejects_others() {
    for (raw, format) in [("docx", DocumentFormat::Docx), ("pdf", DocumentFormat::Pdf)] {
        assert_eq!(
            parse(
                "save_document",
                serde_json::json!({"path":"C:/docs/a","format":raw,"markdown":"# Hi"})
            )
            .unwrap(),
            ToolCall::SaveDocument {
                path: "C:/docs/a".into(),
                format,
                markdown: "# Hi".into(),
            }
        );
    }
    for bad in ["doc", "xlsx", "DOCX", "", "odt"] {
        assert!(
            parse(
                "save_document",
                serde_json::json!({"path":"C:/docs/a","format":bad,"markdown":"x"})
            )
            .is_err(),
            "format {bad:?} must be rejected"
        );
    }
    assert!(
        parse(
            "save_document",
            serde_json::json!({"path":"C:/docs/a","markdown":"x"})
        )
        .is_err(),
        "format is required"
    );
}

#[test]
fn document_format_serialises_lowercase() {
    assert_eq!(serde_json::to_value(DocumentFormat::Docx).unwrap(), "docx");
    assert_eq!(serde_json::to_value(DocumentFormat::Pdf).unwrap(), "pdf");
    let from_root: crate::DocumentFormat =
        serde_json::from_value(serde_json::json!("pdf")).unwrap();
    assert_eq!(from_root, DocumentFormat::Pdf);
}

#[test]
fn web_calls_parse() {
    assert_eq!(
        parse("web_search", serde_json::json!({"query":"tidal power"})).unwrap(),
        ToolCall::WebSearch {
            query: "tidal power".into()
        }
    );
    assert_eq!(
        parse(
            "fetch_url",
            serde_json::json!({"url":"https://a.example/x"})
        )
        .unwrap(),
        ToolCall::FetchUrl {
            url: "https://a.example/x".into(),
            offset: None
        }
    );
    assert_eq!(
        parse(
            "fetch_url",
            serde_json::json!({"url":"https://a.example/x","offset":4000})
        )
        .unwrap(),
        ToolCall::FetchUrl {
            url: "https://a.example/x".into(),
            offset: Some(4000)
        }
    );
    assert_eq!(
        parse(
            "download_file",
            serde_json::json!({"url":"https://a.example/x.zip","path":"C:/docs/x.zip"})
        )
        .unwrap(),
        ToolCall::DownloadFile {
            url: "https://a.example/x.zip".into(),
            path: "C:/docs/x.zip".into(),
        }
    );
}

#[test]
fn a_missing_required_field_is_rejected() {
    for (name, input) in [
        ("list_dir", serde_json::json!({})),
        ("read_file", serde_json::json!({"offset":1})),
        ("find_files", serde_json::json!({"name":"x"})),
        ("write_file", serde_json::json!({"path":"p"})),
        ("edit_file", serde_json::json!({"path":"p","old":"a"})),
        ("move_path", serde_json::json!({"from":"a"})),
        ("trash_path", serde_json::json!({})),
        ("web_search", serde_json::json!({})),
        ("fetch_url", serde_json::json!({})),
        (
            "download_file",
            serde_json::json!({"url":"https://a.example/x"}),
        ),
    ] {
        assert!(
            parse(name, input).is_err(),
            "{name} without its fields must fail"
        );
    }
}

#[test]
// A table of tool names and input builders reads best inline.
#[allow(clippy::type_complexity)]
fn path_fields_are_capped_at_400_characters() {
    let ok = long(400);
    let bad = long(401);
    // (tool, builder taking the path-like text for the field under test)
    let cases: Vec<(&str, Box<dyn Fn(&str) -> serde_json::Value>)> = vec![
        ("list_dir", Box::new(|p| serde_json::json!({"path":p}))),
        ("read_file", Box::new(|p| serde_json::json!({"path":p}))),
        ("find_files", Box::new(|p| serde_json::json!({"root":p}))),
        (
            "write_file",
            Box::new(|p| serde_json::json!({"path":p,"content":"x"})),
        ),
        (
            "edit_file",
            Box::new(|p| serde_json::json!({"path":p,"old":"a","new":"b"})),
        ),
        (
            "move_path",
            Box::new(|p| serde_json::json!({"from":p,"to":"C:/docs/b"})),
        ),
        (
            "move_path",
            Box::new(|p| serde_json::json!({"from":"C:/docs/a","to":p})),
        ),
        ("trash_path", Box::new(|p| serde_json::json!({"path":p}))),
        ("read_document", Box::new(|p| serde_json::json!({"path":p}))),
        (
            "save_document",
            Box::new(|p| serde_json::json!({"path":p,"format":"pdf","markdown":"x"})),
        ),
        (
            "download_file",
            Box::new(|p| serde_json::json!({"url":"https://a.example/x","path":p})),
        ),
    ];
    for (name, build) in &cases {
        assert!(
            parse(name, build(&ok)).is_ok(),
            "{name}: 400 chars must pass"
        );
        assert!(
            parse(name, build(&bad)).is_err(),
            "{name}: 401 chars must be rejected"
        );
    }
}

#[test]
fn text_bodies_are_capped_at_200_000_characters() {
    let ok = long(200_000);
    let bad = long(200_001);
    assert!(parse("write_file", serde_json::json!({"path":"p","content":ok})).is_ok());
    assert!(parse("write_file", serde_json::json!({"path":"p","content":bad})).is_err());
    assert!(parse(
        "save_document",
        serde_json::json!({"path":"p","format":"docx","markdown":ok})
    )
    .is_ok());
    assert!(parse(
        "save_document",
        serde_json::json!({"path":"p","format":"docx","markdown":bad})
    )
    .is_err());
    assert!(parse(
        "edit_file",
        serde_json::json!({"path":"p","old":ok,"new":"b"})
    )
    .is_ok());
    assert!(parse(
        "edit_file",
        serde_json::json!({"path":"p","old":bad,"new":"b"})
    )
    .is_err());
    assert!(parse(
        "edit_file",
        serde_json::json!({"path":"p","old":"a","new":ok})
    )
    .is_ok());
    assert!(parse(
        "edit_file",
        serde_json::json!({"path":"p","old":"a","new":bad})
    )
    .is_err());
}

#[test]
fn caps_count_characters_not_bytes() {
    // 400 two-byte characters are 800 bytes but still within the cap.
    let wide = "é".repeat(400);
    assert!(parse("list_dir", serde_json::json!({"path":wide})).is_ok());
    assert!(parse("list_dir", serde_json::json!({"path":"é".repeat(401)})).is_err());
}

#[test]
fn queries_are_capped_at_300_characters() {
    assert!(parse("web_search", serde_json::json!({"query":long(300)})).is_ok());
    assert!(parse("web_search", serde_json::json!({"query":long(301)})).is_err());
}

#[test]
fn urls_are_capped_at_2000_characters() {
    let url = |n: usize| format!("https://a.example/{}", long(n - "https://a.example/".len()));
    assert_eq!(url(2000).chars().count(), 2000);
    assert!(parse("fetch_url", serde_json::json!({"url":url(2000)})).is_ok());
    assert!(parse("fetch_url", serde_json::json!({"url":url(2001)})).is_err());
    assert!(parse(
        "download_file",
        serde_json::json!({"url":url(2000),"path":"p"})
    )
    .is_ok());
    assert!(parse(
        "download_file",
        serde_json::json!({"url":url(2001),"path":"p"})
    )
    .is_err());
}

#[test]
fn spawn_agent_without_folders_still_parses_with_an_empty_list() {
    let call = parse(
        "spawn_agent",
        serde_json::json!({"name":"Essay","brief":"Write 800 words","tasks":["outline"]}),
    )
    .unwrap();
    let ToolCall::SpawnAgent { folders, tasks, .. } = call else {
        panic!("expected SpawnAgent");
    };
    assert_eq!(folders, Vec::<String>::new());
    assert_eq!(tasks, vec!["outline".to_string()]);
}

#[test]
fn spawn_agent_carries_its_folders() {
    let call = parse(
        "spawn_agent",
        serde_json::json!({"name":"Essay","brief":"b","tasks":[],"folders":["C:/docs","C:/notes"]}),
    )
    .unwrap();
    let ToolCall::SpawnAgent { folders, .. } = call else {
        panic!("expected SpawnAgent");
    };
    assert_eq!(folders, vec!["C:/docs".to_string(), "C:/notes".to_string()]);
}

#[test]
fn state_changing_flags_cover_exactly_the_writing_tools() {
    let changing = [
        "write_file",
        "save_document",
        "edit_file",
        "move_path",
        "trash_path",
        "download_file",
    ];
    for call in one_of_each() {
        let name = call.name().into_owned();
        assert_eq!(
            call.is_state_changing(),
            changing.contains(&name.as_str()),
            "is_state_changing for {name}"
        );
    }
}

#[test]
fn none_of_the_twelve_changes_the_screen_or_controls_the_computer() {
    for call in one_of_each() {
        assert!(!call.changes_screen(), "{} changes_screen", call.name());
        assert!(
            !call.controls_computer(),
            "{} controls_computer",
            call.name()
        );
    }
}

#[test]
fn the_read_only_new_tools_are_preapprovable_and_the_rest_are_not() {
    for name in [
        "list_dir",
        "read_file",
        "find_files",
        "read_document",
        "web_search",
        "fetch_url",
    ] {
        assert!(
            crate::PREAPPROVABLE_TOOLS.contains(&name),
            "{name} should be"
        );
    }
    for name in [
        "write_file",
        "save_document",
        "edit_file",
        "move_path",
        "trash_path",
        "download_file",
    ] {
        assert!(
            !crate::PREAPPROVABLE_TOOLS.contains(&name),
            "{name} must not be preapprovable"
        );
    }
}

#[test]
fn mcp_names_cannot_impersonate_the_new_tools() {
    assert!(
        ToolCall::from_json(serde_json::json!({"name":"mcp__x__read_file","input":{}})).is_err()
    );
}
