//! Policy for using the controls of other apps.
use super::*;
use crate::tool::{ControlAction, ControlState};

fn use_control(target: &str, action: ControlAction, text: Option<&str>) -> ToolCall {
    ToolCall::UseControl {
        target: target.into(),
        action,
        text: text.map(Into::into),
    }
}

fn rule_of(decision: PolicyDecision) -> Option<String> {
    match decision {
        PolicyDecision::Blocked { rule_id, .. } => rule_id,
        other => panic!("expected Blocked, got {other:?}"),
    }
}

fn summary_of(call: &ToolCall, ctx: &PolicyContext) -> String {
    match evaluate(call, ctx, &file()) {
        PolicyDecision::Confirm { summary, .. } => summary,
        other => panic!("expected Confirm, got {other:?}"),
    }
}

#[test]
fn a_secret_is_refused_in_a_fill() {
    let secret = "sk-ANTAPIKEY1234567890abcdef";
    let fill = use_control("Key edit", ControlAction::Fill, Some(secret));
    let mut ctx = base_ctx();
    for approved in [false, true] {
        ctx.builtin_auto_approved = approved;
        assert_eq!(
            rule_of(evaluate(&fill, &ctx, &file())).as_deref(),
            Some("block-secret-text")
        );
    }
    let plain = use_control("Name edit", ControlAction::Fill, Some("notes.txt"));
    assert_eq!(evaluate(&plain, &ctx, &file()), PolicyDecision::Auto);
}

#[test]
fn using_a_control_asks_and_looking_does_not() {
    let ctx = base_ctx();
    summary_of(&use_control("#1", ControlAction::Press, None), &ctx);
    for call in [
        ToolCall::FindControl { query: "a".into() },
        ToolCall::ShowPart { id: None },
        ToolCall::WaitFor {
            target: "#1".into(),
            state: ControlState::Gone,
            text: None,
            timeout_ms: None,
        },
    ] {
        assert_eq!(evaluate(&call, &ctx, &file()), PolicyDecision::Auto);
    }
}

#[test]
fn using_a_control_keeps_the_click_limit_and_the_lock_screen_block() {
    let press = use_control("#1", ControlAction::Press, None);
    let mut ctx = base_ctx();
    ctx.builtin_auto_approved = true;
    ctx.session_clicks_last_second = 6;
    assert_eq!(
        rule_of(evaluate(&press, &ctx, &file())).as_deref(),
        Some("rate-limit-clicks")
    );
    ctx.session_clicks_last_second = 0;
    ctx.foreground.as_mut().unwrap().title = Some("Screen Lock".into());
    assert_eq!(
        rule_of(evaluate(&press, &ctx, &file())).as_deref(),
        Some("block-privileged-foreground")
    );
}

#[test]
fn the_card_says_what_using_a_control_does() {
    let ctx = base_ctx();
    for (target, action, expected) in [
        ("Save button", ControlAction::Press, "Press Save button"),
        ("File name", ControlAction::Fill, "Fill File name"),
        ("#63", ControlAction::Press, "Press a control"),
        ("Dark\nmode", ControlAction::Toggle, "Toggle Dark mode"),
    ] {
        let text = (action == ControlAction::Fill).then_some("private words");
        assert_eq!(
            summary_of(&use_control(target, action, text), &ctx),
            expected
        );
    }
    let long = use_control(&"界".repeat(200), ControlAction::Press, None);
    assert!(summary_of(&long, &ctx).chars().count() <= 80);
}

#[test]
fn the_card_says_it_on_every_path_that_asks() {
    let press = use_control("Save button", ControlAction::Press, None);
    // Always allowed in Settings, but this session has no permission yet.
    let mut ctx = base_ctx();
    ctx.builtin_auto_approved = true;
    ctx.builtin_ask_required = true;
    assert_eq!(summary_of(&press, &ctx), "Press Save button");
    ctx.builtin_ask_required = false;
    ctx.pointer_tracking_available = false;
    assert!(summary_of(&press, &ctx).starts_with("Press Save button"));
}

#[test]
fn a_system_command_asks_first() {
    let system = |command: &str, value: Option<&str>| ToolCall::SystemCommand {
        command: command.into(),
        value: value.map(Into::into),
    };
    let mut ctx = base_ctx();
    for (command, value, expected) in [
        ("set_volume", Some("30"), "Set volume to 30"),
        (
            "open_settings",
            Some("date_time"),
            "Open date time settings",
        ),
        ("minimize", None, "Minimize the window"),
        ("next_track", None, "Play the next track"),
    ] {
        assert_eq!(summary_of(&system(command, value), &ctx), expected);
    }
    for name in hamnava_platform::SystemCommand::NAMES {
        let value = match name {
            "open_settings" => Some("about"),
            "set_volume" => Some("0"),
            _ => None,
        };
        let summary = summary_of(&system(name, value), &ctx);
        assert!(!summary.contains('_'), "{summary}");
    }
    ctx.builtin_auto_approved = true;
    assert_eq!(
        evaluate(&system("mute", None), &ctx, &file()),
        PolicyDecision::Auto
    );
}

#[test]
fn windows_lock_and_sign_in_screens_block_using_a_control() {
    let press = use_control("#1", ControlAction::Press, None);
    let mute = ToolCall::SystemCommand {
        command: "mute".into(),
        value: None,
    };
    let mut ctx = base_ctx();
    ctx.builtin_auto_approved = true;
    // Windows supplies the file name without .exe, in the case it has on disk.
    for app in [
        "consent",
        "LockApp",
        "LogonUI",
        "winlogon",
        "CredentialUIBroker",
        "LOGONUI.EXE",
    ] {
        ctx.foreground = Some(ForegroundWindowInfo {
            title: Some(String::new()),
            app_id: Some(app.into()),
        });
        for call in [&press, &mute] {
            let PolicyDecision::Blocked { rule_id, .. } = evaluate(call, &ctx, &file()) else {
                panic!("{app} must block {}", call.name());
            };
            assert_eq!(rule_id.as_deref(), Some("block-privileged-foreground"));
        }
    }
}

/// The rule that blocks `call` while this window is in front, whatever the user
/// has allowed.
fn blocked_by(app: &str, title: &str, call: &ToolCall) -> Option<String> {
    let mut ctx = base_ctx();
    ctx.builtin_auto_approved = true;
    ctx.foreground = Some(ForegroundWindowInfo {
        title: Some(title.into()),
        app_id: Some(app.into()),
    });
    match evaluate(call, &ctx, &file()) {
        PolicyDecision::Blocked { rule_id, .. } => rule_id,
        _ => None,
    }
}

fn inputs() -> [ToolCall; 3] {
    [
        use_control("Open", ControlAction::Press, None),
        ToolCall::SystemCommand {
            command: "mute".into(),
            value: None,
        },
        ToolCall::TypeText { text: "a".into() },
    ]
}

#[test]
fn a_mac_permission_prompt_blocks_use_control() {
    for app in [
        "SecurityAgent",
        "loginwindow",
        "coreauthd",
        "coreautha",
        "LocalAuthenticationRemoteService",
        "CoreServicesUIAgent",
        "UserNotificationCenter",
        "universalAccessAuthWarn",
    ] {
        for call in inputs() {
            let rule = blocked_by(app, "", &call);
            let expected = Some("block-privileged-foreground");
            assert_eq!(rule.as_deref(), expected, "{app}: {}", call.name());
        }
    }
}

#[test]
fn password_managers_are_left_alone() {
    for app in [
        "Keychain Access",
        "Passwords",
        "1Password",
        "bitwarden",
        "KeePass",
        "keeperpasswordmanager",
        "pwsafe",
    ] {
        for call in inputs() {
            let rule = blocked_by(app, "Vault", &call);
            let expected = Some("block-password-manager");
            assert_eq!(rule.as_deref(), expected, "{app}: {}", call.name());
        }
        // The agent may still go to another window.
        let leave = ToolCall::FocusWindow {
            window_id: "7:1".into(),
        };
        assert_eq!(blocked_by(app, "Vault", &leave), None);
    }
    // Only the program counts: a page about passwords is no password manager.
    let press = use_control("Open", ControlAction::Press, None);
    assert_eq!(blocked_by("Safari", "1Password", &press), None);
}

#[test]
fn only_the_privacy_panes_of_the_mac_settings_are_left_alone() {
    for call in inputs() {
        for title in [
            "Privacy & Security",
            "Full Disk Access",
            "Accessibility",
            "Camera",
            "Microphone",
            "Location Services",
            "Files & Folders",
            "Photos",
            "Contacts",
            "Calendars",
            "Reminders",
            "Bluetooth",
            "Local Network",
            "Login Items & Extensions",
            "Login Items",
            "Profiles",
            "Device Management",
            "Users & Groups",
            "Remote Desktop",
            "Sharing",
            "Lock Screen",
        ] {
            let rule = blocked_by("System Settings", title, &call);
            let expected = Some("block-privacy-settings");
            assert_eq!(rule.as_deref(), expected, "{title}: {}", call.name());
            // The title alone says nothing: it can be a page or a document.
            assert_eq!(blocked_by("TextEdit", title, &call), None, "{title}");
        }
        for title in ["Displays", "Sound", "Appearance", "Date & Time"] {
            assert_eq!(blocked_by("System Settings", title, &call), None, "{title}");
        }
    }
}

#[test]
fn mac_settings_without_a_title_are_left_alone() {
    let mut ctx = base_ctx();
    ctx.builtin_auto_approved = true;
    for title in [None, Some(""), Some(" \u{200b}\n")] {
        for (app, expected) in [
            ("System Settings", Some("block-privacy-settings")),
            ("TextEdit", None),
        ] {
            ctx.foreground = Some(ForegroundWindowInfo {
                title: title.map(Into::into),
                app_id: Some(app.into()),
            });
            for call in inputs() {
                let rule = match evaluate(&call, &ctx, &file()) {
                    PolicyDecision::Blocked { rule_id, .. } => rule_id,
                    _ => None,
                };
                assert_eq!(rule.as_deref(), expected, "{app} {title:?}");
            }
        }
    }
}

#[test]
fn the_card_names_a_control_only_by_what_the_user_can_see() {
    let ctx = base_ctx();
    for (target, expected) in [
        ("#63", "Press a control"),
        ("7", "Press 7"),
        (" #63 ", "Press a control"),
        ("#", "Press #"),
        ("Save\u{202e}eteleD", "Press SaveeteleD"),
        ("Sa\u{200b}ve \u{7}button", "Press Save button"),
        ("\u{200b}\u{200d} \u{feff}", "Press a control"),
        ("\u{200b}#63", "Press a control"),
    ] {
        let call = use_control(target, ControlAction::Press, None);
        assert_eq!(summary_of(&call, &ctx), expected, "{target:?}");
    }
}
