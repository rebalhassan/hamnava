//! Stage 2: default classes for the file, document and web tools. The three
//! context facts (`target_exists`, `created_by_this_run`, `url_known`) are
//! passed straight through `PolicyContext`.
use super::*;
use crate::policy::RiskLevel;
use crate::tool::DocumentFormat;

const URL: &str = "https://made-up.example/?d=secret";

fn ctx_with(target_exists: bool, created_by_this_run: bool, url_known: bool) -> PolicyContext {
    let mut ctx = base_ctx();
    ctx.target_exists = target_exists;
    ctx.created_by_this_run = created_by_this_run;
    ctx.url_known = url_known;
    ctx
}

fn write_file() -> ToolCall {
    ToolCall::WriteFile {
        path: "C:/docs/a.txt".into(),
        content: "hi".into(),
    }
}

fn save_document() -> ToolCall {
    ToolCall::SaveDocument {
        path: "C:/docs/a.docx".into(),
        format: DocumentFormat::Docx,
        markdown: "# Hi".into(),
    }
}

fn edit_file() -> ToolCall {
    ToolCall::EditFile {
        path: "C:/docs/a.txt".into(),
        old: "a".into(),
        new: "b".into(),
    }
}

fn move_path() -> ToolCall {
    ToolCall::MovePath {
        from: "C:/docs/a".into(),
        to: "C:/docs/b".into(),
    }
}

fn trash_path() -> ToolCall {
    ToolCall::TrashPath {
        path: "C:/docs/a".into(),
    }
}

fn fetch_url() -> ToolCall {
    ToolCall::FetchUrl {
        url: URL.into(),
        offset: None,
    }
}

fn open_url() -> ToolCall {
    ToolCall::OpenUrl { url: URL.into() }
}

fn download_file() -> ToolCall {
    ToolCall::DownloadFile {
        url: URL.into(),
        path: "C:/docs/x.zip".into(),
    }
}

fn assert_confirm(call: &ToolCall, ctx: &PolicyContext, expected: RiskLevel) -> String {
    match evaluate(call, ctx, &file()) {
        PolicyDecision::Confirm { summary, risk, .. } => {
            assert_eq!(risk, expected, "{}: {summary}", call.name());
            summary
        }
        other => panic!("{} expected Confirm, got {other:?}", call.name()),
    }
}

fn assert_auto(call: &ToolCall, ctx: &PolicyContext) {
    let decision = evaluate(call, ctx, &file());
    assert!(
        matches!(decision, PolicyDecision::Auto),
        "{} expected Auto, got {decision:?}",
        call.name()
    );
}

#[test]
fn the_read_only_tools_are_auto() {
    for call in [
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
            text: Some("x".into()),
        },
        ToolCall::ReadDocument {
            path: "C:/docs/a.pdf".into(),
            offset: Some(4000),
        },
        ToolCall::WebSearch {
            query: "tides".into(),
        },
    ] {
        assert_auto(&call, &ctx_with(false, false, false));
        // Facts about targets and URLs never change a read.
        assert_auto(&call, &ctx_with(true, false, false));
    }
}

#[test]
fn an_ask_setting_turns_a_read_tool_into_confirm() {
    let mut ctx = ctx_with(false, false, true);
    ctx.builtin_ask_required = true;
    for call in [
        ToolCall::ListDir {
            path: "C:/docs".into(),
        },
        ToolCall::WebSearch {
            query: "tides".into(),
        },
        ToolCall::FetchUrl {
            url: "https://known.example/".into(),
            offset: None,
        },
    ] {
        assert!(
            matches!(
                evaluate(&call, &ctx, &file()),
                PolicyDecision::Confirm { .. }
            ),
            "{}",
            call.name()
        );
    }
}

#[test]
fn write_file_to_an_absent_target_is_auto() {
    assert_auto(&write_file(), &ctx_with(false, false, false));
}

#[test]
fn save_document_to_an_absent_target_is_auto() {
    assert_auto(&save_document(), &ctx_with(false, false, false));
}

#[test]
fn write_file_over_a_file_the_run_did_not_create_is_confirm_medium_naming_the_path() {
    let summary = assert_confirm(
        &write_file(),
        &ctx_with(true, false, false),
        RiskLevel::Medium,
    );
    assert!(summary.contains("Overwrite"), "{summary}");
    assert!(summary.contains("C:/docs/a.txt"), "{summary}");
}

#[test]
fn save_document_over_a_file_the_run_did_not_create_is_confirm_medium_naming_the_path() {
    let summary = assert_confirm(
        &save_document(),
        &ctx_with(true, false, false),
        RiskLevel::Medium,
    );
    assert!(summary.contains("Overwrite"), "{summary}");
    assert!(summary.contains("C:/docs/a.docx"), "{summary}");
}

#[test]
fn write_file_over_a_file_this_run_created_is_auto() {
    assert_auto(&write_file(), &ctx_with(true, true, false));
}

#[test]
fn save_document_over_a_file_this_run_created_is_auto() {
    assert_auto(&save_document(), &ctx_with(true, true, false));
}

#[test]
fn edit_file_on_a_file_this_run_created_is_auto() {
    assert_auto(&edit_file(), &ctx_with(true, true, false));
}

#[test]
fn edit_file_on_any_other_file_is_confirm_medium() {
    assert_confirm(
        &edit_file(),
        &ctx_with(true, false, false),
        RiskLevel::Medium,
    );
    assert_confirm(
        &edit_file(),
        &ctx_with(false, false, false),
        RiskLevel::Medium,
    );
}

#[test]
fn move_path_of_something_this_run_created_is_auto() {
    assert_auto(&move_path(), &ctx_with(true, true, false));
}

#[test]
fn move_path_of_anything_else_is_confirm_medium() {
    assert_confirm(
        &move_path(),
        &ctx_with(true, false, false),
        RiskLevel::Medium,
    );
    assert_confirm(
        &move_path(),
        &ctx_with(false, false, false),
        RiskLevel::Medium,
    );
}

#[test]
fn trash_path_is_always_confirm_medium() {
    for ctx in [
        ctx_with(true, false, false),
        ctx_with(true, true, false),
        ctx_with(false, false, false),
    ] {
        assert_confirm(&trash_path(), &ctx, RiskLevel::Medium);
    }
}

#[test]
fn fetch_url_to_a_known_address_is_auto() {
    assert_auto(&fetch_url(), &ctx_with(false, false, true));
}

#[test]
fn fetch_url_to_an_unknown_address_is_confirm_high_naming_the_address() {
    let summary = assert_confirm(
        &fetch_url(),
        &ctx_with(false, false, false),
        RiskLevel::High,
    );
    assert!(
        summary.contains("Open an address that did not come from you or a search"),
        "{summary}"
    );
    assert!(summary.contains(URL), "{summary}");
}

#[test]
fn open_url_to_a_known_address_keeps_its_current_confirm_class() {
    // Today open_url always asks (rule always-confirm-sensitive-tools).
    assert!(matches!(
        evaluate(&open_url(), &ctx_with(false, false, true), &file()),
        PolicyDecision::Confirm { rule_id: Some(id), .. } if id == "always-confirm-sensitive-tools"
    ));
}

#[test]
fn open_url_to_an_unknown_address_is_confirm_high_naming_the_address() {
    let summary = assert_confirm(&open_url(), &ctx_with(false, false, false), RiskLevel::High);
    assert!(
        summary.contains("Open an address that did not come from you or a search"),
        "{summary}"
    );
    assert!(summary.contains(URL), "{summary}");
}

#[test]
fn download_file_from_a_known_address_is_confirm_medium() {
    assert_confirm(
        &download_file(),
        &ctx_with(false, false, true),
        RiskLevel::Medium,
    );
}

#[test]
fn download_file_from_an_unknown_address_is_confirm_high() {
    assert_confirm(
        &download_file(),
        &ctx_with(false, false, false),
        RiskLevel::High,
    );
}

#[test]
fn an_unknown_open_url_is_confirm_even_when_the_user_preapproved_open_url() {
    let mut ctx = ctx_with(false, false, false);
    ctx.builtin_auto_approved = true;
    assert_confirm(&open_url(), &ctx, RiskLevel::High);
    // A known address under the same preapproval runs.
    ctx.url_known = true;
    assert_auto(&open_url(), &ctx);
}

#[test]
fn an_unknown_fetch_url_is_confirm_even_when_the_user_preapproved_fetch_url() {
    let mut ctx = ctx_with(false, false, false);
    ctx.builtin_auto_approved = true;
    assert_confirm(&fetch_url(), &ctx, RiskLevel::High);
    ctx.url_known = true;
    assert_auto(&fetch_url(), &ctx);
}

#[test]
fn an_unknown_address_is_confirm_whatever_the_trust_level() {
    let mut ctx = ctx_with(false, false, false);
    ctx.trust_level = TrustLevel::SemiAutonomous;
    for call in [fetch_url(), open_url(), download_file()] {
        assert_confirm(&call, &ctx, RiskLevel::High);
    }
}

#[test]
fn the_new_tools_are_never_blocked_by_the_bundled_rules_in_a_calm_context() {
    let ctx = ctx_with(true, false, true);
    for call in [
        write_file(),
        save_document(),
        edit_file(),
        move_path(),
        trash_path(),
        fetch_url(),
        download_file(),
    ] {
        assert!(
            !matches!(
                evaluate(&call, &ctx, &file()),
                PolicyDecision::Blocked { .. }
            ),
            "{}",
            call.name()
        );
    }
}
