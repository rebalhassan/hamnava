//! Property tests for the policy engine's safety invariants.
use hamnava_agent::policy::rules::PolicyFile;
use hamnava_agent::tool::{ClickButton, ClickCount, ControlAction, ToolCall};
use hamnava_agent::{evaluate, PolicyContext, PolicyDecision, TrustLevel};
use hamnava_platform::ForegroundWindowInfo;
use proptest::prelude::*;

fn arb_state_changing_call() -> impl Strategy<Value = ToolCall> {
    prop_oneof![
        (any::<f64>(), any::<f64>()).prop_map(|(u, v)| ToolCall::Click {
            u: u.clamp(0.0, 1.0),
            v: v.clamp(0.0, 1.0),
            monitor: "0".into(),
            button: ClickButton::Left,
            count: ClickCount::One,
        }),
        "[a-zA-Z ]{0,50}".prop_map(|text| ToolCall::TypeText { text }),
        "[A-Za-z]{1,10}(\\+[A-Za-z]{1,10}){0,3}".prop_map(|chord| ToolCall::PressKeys { chord }),
        (any::<i32>(), any::<i32>()).prop_map(|(dx, dy)| ToolCall::Scroll {
            u: 0.5,
            v: 0.5,
            monitor: "0".into(),
            dx,
            dy,
        }),
        "[a-z.]{1,20}".prop_map(|app_id| ToolCall::OpenApplication { app_id }),
        "[a-zA-Z# ]{1,20}".prop_map(|target| ToolCall::UseControl {
            target,
            action: ControlAction::Press,
            text: None,
        }),
    ]
}

fn arb_ctx() -> impl Strategy<Value = PolicyContext> {
    (any::<bool>(), 0u32..10, 0u32..300, any::<bool>()).prop_map(|(has_fg, clicks, chars, semi)| {
        PolicyContext {
            foreground: if has_fg {
                Some(ForegroundWindowInfo {
                    title: Some("App".into()),
                    app_id: Some("app".into()),
                })
            } else {
                None
            },
            last_observation_text: None,
            trust_level: if semi {
                TrustLevel::SemiAutonomous
            } else {
                TrustLevel::Supervised
            },
            session_clicks_last_second: clicks,
            session_chars_typed_last_second: chars,
            pointer_tracking_available: false, // the invariant under test
            mcp_auto_approved: false,
            builtin_auto_approved: false,
            builtin_ask_required: false,
            target_exists: false,
            created_by_this_run: false,
            url_known: false,
        }
    })
}

proptest! {
    #[test]
    fn no_auto_for_state_changing_tool_without_pointer_tracking(
        call in arb_state_changing_call(),
        ctx in arb_ctx(),
    ) {
        let file = PolicyFile::load_bundled().unwrap();
        let decision = evaluate(&call, &ctx, &file);
        prop_assert!(!matches!(decision, PolicyDecision::Auto));
    }
}
