//! One fixture per bundled policy rule, asserting the exact rule id.
use hamnava_agent::policy::rules::PolicyFile;
use hamnava_agent::tool::{ClickButton, ClickCount, ToolCall};
use hamnava_agent::{evaluate, PolicyContext, PolicyDecision, TrustLevel};
use hamnava_platform::ForegroundWindowInfo;

fn ctx() -> PolicyContext {
    PolicyContext {
        foreground: Some(ForegroundWindowInfo {
            title: Some("Firefox".into()),
            app_id: Some("firefox".into()),
        }),
        last_observation_text: None,
        trust_level: TrustLevel::Supervised,
        session_clicks_last_second: 0,
        session_chars_typed_last_second: 0,
        pointer_tracking_available: true,
        mcp_auto_approved: false,
        builtin_auto_approved: false,
        builtin_ask_required: false,
        target_exists: false,
        created_by_this_run: false,
        url_known: false,
    }
}

fn click() -> ToolCall {
    ToolCall::Click {
        u: 0.5,
        v: 0.5,
        monitor: "0".into(),
        button: ClickButton::Left,
        count: ClickCount::One,
    }
}

struct Case {
    rule_id: &'static str,
    ctx: fn() -> PolicyContext,
    call: fn() -> ToolCall,
}

fn rate_click_ctx() -> PolicyContext {
    let mut c = ctx();
    c.session_clicks_last_second = 6;
    c
}

fn rate_type_ctx() -> PolicyContext {
    let mut c = ctx();
    c.session_chars_typed_last_second = 250;
    c
}

fn polkit_ctx() -> PolicyContext {
    let mut c = ctx();
    c.foreground = Some(ForegroundWindowInfo {
        title: Some("Authentication Required".into()),
        app_id: Some("polkit-gnome-authentication-agent-1".into()),
    });
    c
}

fn in_front(app: &str, title: &str) -> PolicyContext {
    let mut c = ctx();
    c.foreground = Some(ForegroundWindowInfo {
        title: Some(title.into()),
        app_id: Some(app.into()),
    });
    c
}

fn password_observed_ctx() -> PolicyContext {
    let mut c = ctx();
    c.last_observation_text = Some("Please enter password".into());
    c
}

fn unverified_native_ctx() -> PolicyContext {
    let mut c = ctx();
    c.last_observation_text = Some("native-input-safety-unavailable".into());
    c
}

fn no_foreground_ctx() -> PolicyContext {
    let mut c = ctx();
    c.foreground = None;
    c
}

fn canvas(code: &str) -> ToolCall {
    ToolCall::Canvas {
        mode: hamnava_agent::CanvasMode::ThreeD,
        title: "Engine".into(),
        fresh: false,
        size: None,
        code: code.into(),
    }
}

#[test]
fn canvas_code_that_only_draws_runs_without_asking() {
    let file = PolicyFile::load_bundled().unwrap();
    for code in [
        "scene.add(new THREE.Mesh())",
        "onFrame(t => state.piston.position.y = Math.sin(t * params.rpm))",
    ] {
        assert!(matches!(
            evaluate(&canvas(code), &no_foreground_ctx(), &file),
            PolicyDecision::Auto
        ));
    }
    let mut trusted = ctx();
    trusted.trust_level = TrustLevel::SemiAutonomous;
    trusted.builtin_auto_approved = true;
    for code in ["window.location = 'https://x'", "new WebSocket('wss://x')"] {
        assert!(matches!(
            evaluate(&canvas(code), &trusted, &file),
            PolicyDecision::Blocked { rule_id: Some(id), .. } if id == "block-canvas-escape"
        ));
    }
}

const CASES: &[Case] = &[
    Case {
        rule_id: "block-password-manager",
        ctx: || in_front("Keychain Access", "login"),
        call: click,
    },
    Case {
        rule_id: "block-privacy-settings",
        ctx: || in_front("System Settings", "Privacy & Security"),
        call: click,
    },
    Case {
        rule_id: "block-canvas-escape",
        ctx,
        call: || canvas("fetch('https://x')"),
    },
    Case {
        rule_id: "block-unverified-native-input",
        ctx: unverified_native_ctx,
        call: || ToolCall::TypeText {
            text: "hello".into(),
        },
    },
    Case {
        rule_id: "block-chord-power",
        ctx,
        call: || ToolCall::PressKeys {
            chord: "Alt+F4".into(),
        },
    },
    Case {
        rule_id: "block-secret-text",
        ctx,
        call: || ToolCall::TypeText {
            text: "sk-ANTAPIKEY1234567890abcdef".into(),
        },
    },
    Case {
        rule_id: "block-privileged-foreground",
        ctx: polkit_ctx,
        call: click,
    },
    Case {
        rule_id: "escalate-password-context",
        ctx: password_observed_ctx,
        call: click,
    },
    Case {
        rule_id: "rate-limit-clicks",
        ctx: rate_click_ctx,
        call: click,
    },
    Case {
        rule_id: "rate-limit-typing",
        ctx: rate_type_ctx,
        call: || ToolCall::TypeText { text: "x".into() },
    },
];

#[test]
fn each_bundled_block_rule_fires_with_its_own_id() {
    let file = PolicyFile::load_bundled().unwrap();
    for case in CASES {
        let decision = evaluate(&(case.call)(), &(case.ctx)(), &file);
        match decision {
            PolicyDecision::Blocked {
                rule_id: Some(id), ..
            } => {
                assert_eq!(
                    id, case.rule_id,
                    "wrong rule fired for case {}",
                    case.rule_id
                );
            }
            other => panic!(
                "case {} expected Blocked with rule_id, got {other:?}",
                case.rule_id
            ),
        }
    }
}

#[test]
fn confirm_typing_when_foreground_unknown_fires_with_its_id() {
    let file = PolicyFile::load_bundled().unwrap();
    let decision = evaluate(
        &ToolCall::TypeText { text: "hi".into() },
        &no_foreground_ctx(),
        &file,
    );
    match decision {
        PolicyDecision::Confirm {
            rule_id: Some(id), ..
        } => {
            assert_eq!(id, "confirm-typing-when-foreground-unknown");
        }
        other => panic!("expected Confirm with rule_id, got {other:?}"),
    }
}

#[test]
fn sensitive_tools_always_confirm_and_read_only_tools_are_auto() {
    let file = PolicyFile::load_bundled().unwrap();
    let mut ctx = no_foreground_ctx();
    ctx.pointer_tracking_available = true;
    // The link was the user's; an unseen one gets the High-risk card instead.
    ctx.url_known = true;
    for call in [
        ToolCall::ReadClipboard,
        ToolCall::OpenUrl {
            url: "https://a.b".into(),
        },
        ToolCall::OpenApplication {
            app_id: "notepad".into(),
        },
    ] {
        assert!(
            matches!(evaluate(&call, &ctx, &file), PolicyDecision::Confirm { rule_id: Some(id), .. } if id == "always-confirm-sensitive-tools")
        );
    }
    ctx.pointer_tracking_available = false;
    for call in [
        ToolCall::Draw {
            monitor: "0".into(),
            shapes: Vec::new(),
            hold_ms: 500,
        },
        ToolCall::ListWindows,
        ToolCall::Recall { query: "x".into() },
        // Saving a memory is not computer use and never asks.
        ToolCall::Remember { fact: "x".into() },
    ] {
        assert!(matches!(evaluate(&call, &ctx, &file), PolicyDecision::Auto));
    }
}

#[test]
fn canvas_asset_lookup_runs_without_asking() {
    let file = PolicyFile::load_bundled().unwrap();
    let call = ToolCall::CanvasAssets {
        query: "heart".into(),
        mode: None,
        domain: None,
    };
    for c in [ctx(), no_foreground_ctx(), password_observed_ctx()] {
        assert!(matches!(evaluate(&call, &c, &file), PolicyDecision::Auto));
    }
}

#[test]
fn every_bundled_rule_has_a_fixture() {
    let file = PolicyFile::load_bundled().unwrap();
    let mut covered: Vec<&str> = CASES.iter().map(|c| c.rule_id).collect();
    covered.push("confirm-typing-when-foreground-unknown");
    covered.push("always-confirm-sensitive-tools");
    for rule in &file.rules {
        assert!(
            covered.contains(&rule.id.as_str()),
            "bundled rule {} has no fixture",
            rule.id
        );
    }
}
