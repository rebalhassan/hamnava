//! Stage 2: every role is offered the twelve file, document and web tools.
use super::*;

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

const ROLES: [AgentRole; 3] = [
    AgentRole::Main,
    AgentRole::MainUnattended,
    AgentRole::Worker,
];

#[test]
fn every_role_allows_all_twelve_by_name() {
    for role in ROLES {
        for name in TWELVE {
            assert!(role.allows_name(name), "{role:?} must allow {name}");
        }
    }
}

#[test]
fn every_role_lists_all_twelve_schemas() {
    for role in ROLES {
        let names: Vec<String> = schemas_for(role, &McpToolRegistry::default())
            .into_iter()
            .map(|s| s.name)
            .collect();
        for name in TWELVE {
            assert!(
                names.iter().any(|n| n == name),
                "{role:?} schema list lacks {name}"
            );
        }
    }
}

#[test]
fn every_role_allows_each_of_the_twelve_calls() {
    use crate::tool::DocumentFormat;
    let calls = [
        ToolCall::ListDir { path: "p".into() },
        ToolCall::ReadFile {
            path: "p".into(),
            offset: None,
        },
        ToolCall::FindFiles {
            root: "p".into(),
            name: None,
            text: None,
        },
        ToolCall::WriteFile {
            path: "p".into(),
            content: "c".into(),
        },
        ToolCall::EditFile {
            path: "p".into(),
            old: "a".into(),
            new: "b".into(),
        },
        ToolCall::MovePath {
            from: "a".into(),
            to: "b".into(),
        },
        ToolCall::TrashPath { path: "p".into() },
        ToolCall::ReadDocument {
            path: "p".into(),
            offset: None,
        },
        ToolCall::SaveDocument {
            path: "p".into(),
            format: DocumentFormat::Pdf,
            markdown: "m".into(),
        },
        ToolCall::WebSearch { query: "q".into() },
        ToolCall::FetchUrl {
            url: "https://a.example".into(),
            offset: None,
        },
        ToolCall::DownloadFile {
            url: "https://a.example/x".into(),
            path: "p".into(),
        },
    ];
    for role in ROLES {
        for call in &calls {
            assert!(role.allows(call), "{role:?} must allow {}", call.name());
        }
    }
}

#[test]
fn a_worker_still_has_no_screen_tool_after_the_new_tools() {
    assert!(!AgentRole::Worker.allows_name("click"));
    assert!(!AgentRole::Worker.allows_name("open_url"));
    assert!(!AgentRole::MainUnattended.allows_name("open_url"));
}
