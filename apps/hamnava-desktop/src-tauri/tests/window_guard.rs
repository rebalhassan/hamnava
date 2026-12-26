//! Verifies SEC-24: a command invoked from a window not on its
//! allow-list is rejected. Uses `tauri::test`'s `MockRuntime` to
//! build a real `tauri::Window` in-process, without a display server —
//! `require_window` (`hamnava_lib::bridge::window_guard`) is generic
//! over the runtime specifically so it can run against that mock window
//! here as well as the real one in production.

use hamnava_lib::bridge::window_guard::{require_window, WindowError};

#[test]
fn speech_commands_are_scoped_to_native_owners() {
    use hamnava_lib::bridge::tts_commands::{TTS_PANEL_ONLY, TTS_SETUP_ONLY, TTS_STATUS_ONLY};
    let app = tauri::test::mock_app();
    for label in ["panel", "settings", "inspector", "snip"] {
        let webview = tauri::WebviewWindowBuilder::new(&app, label, Default::default())
            .build()
            .unwrap();
        let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();
        assert_eq!(
            require_window(&window, TTS_SETUP_ONLY).is_ok(),
            label == "settings"
        );
        assert_eq!(
            require_window(&window, TTS_PANEL_ONLY).is_ok(),
            label == "panel"
        );
        assert_eq!(
            require_window(&window, TTS_STATUS_ONLY).is_ok(),
            matches!(label, "panel" | "settings")
        );
    }
}

#[test]
fn voice_window_guards_reject_inspector_and_snip() {
    use hamnava_lib::bridge::voice_commands::{
        VOICE_PANEL_ONLY, VOICE_SETUP_ONLY, VOICE_STATUS_ONLY,
    };
    let app = tauri::test::mock_app();
    for label in ["inspector", "snip"] {
        let webview = tauri::WebviewWindowBuilder::new(&app, label, Default::default())
            .build()
            .unwrap();
        let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();
        for allowed in [VOICE_PANEL_ONLY, VOICE_SETUP_ONLY, VOICE_STATUS_ONLY] {
            assert!(matches!(
                require_window(&window, allowed),
                Err(WindowError::Forbidden { .. })
            ));
        }
    }
    assert_eq!(VOICE_PANEL_ONLY, &["panel"]);
    assert_eq!(VOICE_SETUP_ONLY, &["settings"]);
}

#[test]
fn submit_prompt_from_settings_window_is_rejected() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "settings", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    // `submit_prompt` (bridge::commands) is allow-listed to "panel" only.
    let result = require_window(&window, &["panel"]);

    match result {
        Err(WindowError::Forbidden { label }) => assert_eq!(label, "settings"),
        other => {
            panic!("expected Err(WindowError::Forbidden {{ label: \"settings\" }}), got {other:?}")
        }
    }
}

#[test]
fn submit_prompt_from_panel_window_is_accepted() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "panel", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    assert!(require_window(&window, &["panel"]).is_ok());
}

#[test]
fn pet_commands_from_inspector_window_are_rejected() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "inspector", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    // pet_config, pet_uses_layer_shell, pet_drag_start, pet_drag_delta, pet_layout, pet_input_region,
    // save_pet_position, and pet_hide
    // (bridge::commands) are all allow-listed to "panel" only.
    let result = require_window(&window, &["panel"]);

    match result {
        Err(WindowError::Forbidden { label }) => assert_eq!(label, "inspector"),
        other => {
            panic!("expected Err(WindowError::Forbidden {{ label: \"inspector\" }}), got {other:?}")
        }
    }
}

#[test]
fn pet_commands_from_panel_window_are_accepted() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "panel", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    assert!(require_window(&window, &["panel"]).is_ok());
}

/// `set_api_key` (bridge::commands) is allow-listed to "settings" only.
/// The guard must reject a call from the panel window before
/// `set_api_key_with`'s write is ever reached — this test covers the
/// guard side of that; `commands.rs`'s own `set_api_key_tests` module
/// covers that the write logic itself behaves correctly once the guard
/// has already let a call through.
#[test]
fn set_api_key_from_panel_window_is_rejected() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "panel", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    let result = require_window(&window, &["settings"]);

    match result {
        Err(WindowError::Forbidden { label }) => assert_eq!(label, "panel"),
        other => {
            panic!("expected Err(WindowError::Forbidden {{ label: \"panel\" }}), got {other:?}")
        }
    }
}

#[test]
fn set_api_key_from_settings_window_is_accepted() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "settings", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    assert!(require_window(&window, &["settings"]).is_ok());
}

#[test]
fn hotkey_status_is_panel_or_settings_only() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "inspector", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    // hotkey_status (bridge::commands) is allow-listed to "panel" and "settings".
    let result = require_window(&window, &["panel", "settings"]);

    assert!(matches!(result, Err(WindowError::Forbidden { .. })));
}

#[test]
fn snip_commands_are_snip_window_only() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "panel", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    // snip_preview, snip_commit and snip_cancel (bridge::commands) are
    // allow-listed to "snip" only.
    let result = require_window(&window, &["snip"]);

    assert!(matches!(result, Err(WindowError::Forbidden { .. })));
}

#[test]
fn pet_snip_start_is_rejected_from_the_snip_window() {
    let app = tauri::test::mock_app();
    let webview = tauri::WebviewWindowBuilder::new(&app, "snip", Default::default())
        .build()
        .expect("mock webview window builds without a display server");
    let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();

    // pet_snip_start, pet_snip_clear and pet_snip_available are "panel" only.
    let result = require_window(&window, &["panel"]);

    assert!(matches!(result, Err(WindowError::Forbidden { .. })));
}

#[test]
fn memory_commands_are_settings_window_only() {
    let app = tauri::test::mock_app();
    for label in ["panel", "settings", "snip"] {
        let webview = tauri::WebviewWindowBuilder::new(&app, label, Default::default())
            .build()
            .expect("mock webview window builds without a display server");
        let window = AsRef::<tauri::Webview<_>>::as_ref(&webview).window();
        // memory_list / memory_search / memory_delete (bridge::commands) are
        // allow-listed to "settings" only, now that the Memory tab lives there.
        assert_eq!(
            require_window(&window, &["settings"]).is_ok(),
            label == "settings"
        );
    }
}
