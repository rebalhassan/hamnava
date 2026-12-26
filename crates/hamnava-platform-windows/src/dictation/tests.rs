use super::*;

fn target(control: i32) -> DictationTarget {
    DictationTarget {
        window: 1,
        process: 2,
        control: vec![3, control],
        app: "notepad".into(),
        multiline: true,
        line_breaks: true,
    }
}

#[test]
fn dictation_guard_refuses_field_change() {
    let original = target(4);
    assert!(matches_target(&original, Some(&target(4))));
    assert!(!matches_target(&original, Some(&target(5))));
    assert!(!matches_target(&original, None));
}

#[test]
fn dictation_guard_never_turns_control_characters_into_keys() {
    assert!(text_units("hello 👋", false).is_some());
    for text in ["", "hello\nworld", "hello\r", "\t", "hello\0"] {
        assert!(text_units(text, false).is_none(), "{text:?}");
    }
    for text in ["", "hello\r\nworld", "\t", "hello\0"] {
        assert!(text_units(text, true).is_none(), "{text:?}");
    }
}

#[test]
fn dictation_guard_plans_soft_breaks_only_for_multiline_fields() {
    let a = Unit::Text(u16::from(b'a'));
    let b = Unit::Text(u16::from(b'b'));
    assert_eq!(text_units("a\nb", true), Some(vec![a, Unit::LineBreak, b]));
    assert_eq!(
        text_units("a\n\nb", true),
        Some(vec![a, Unit::LineBreak, Unit::LineBreak, b])
    );
    assert_eq!(text_units("a\n", true), Some(vec![a, Unit::LineBreak]));
    assert_eq!(text_units("a\nb", false), None);
}

#[test]
fn dictation_guard_soft_break_is_shift_enter_and_releases_shift() {
    let events = input_events(&[Unit::LineBreak]);
    let keys: Vec<_> = events
        .iter()
        // SAFETY (test): every planned event is a keyboard event.
        .map(|event| unsafe { (event.Anonymous.ki.wVk, event.Anonymous.ki.dwFlags) })
        .collect();
    assert_eq!(
        keys,
        vec![
            (VK_SHIFT, 0),
            (VK_RETURN, 0),
            (VK_RETURN, KEYEVENTF_KEYUP),
            (VK_SHIFT, KEYEVENTF_KEYUP),
        ]
    );
}

#[test]
fn dictation_guard_detects_multiline_edits_from_metadata_only() {
    assert!(is_win32_edit_class("Edit"));
    assert!(is_win32_edit_class("RICHEDIT50W"));
    assert!(!is_win32_edit_class("Chrome_RenderWidgetHostHWND"));
    let multiline = isize::try_from(ES_MULTILINE).unwrap();
    let want_return = isize::try_from(ES_WANTRETURN).unwrap();
    assert!(win32_edit_breaks(multiline | want_return));
    assert!(
        !win32_edit_breaks(multiline),
        "dialog Enter would press the default button"
    );
    assert!(aria_multiline("readonly=false;multiline=true"));
    assert!(!aria_multiline("multiline=false"));
    assert!(!aria_multiline(""));
}

#[test]
fn dictation_guard_partial_write_is_uncertain() {
    assert_eq!(write_outcome(4, 4), DictationInsert::Inserted);
    assert_eq!(write_outcome(3, 4), DictationInsert::Uncertain);
    assert_eq!(write_outcome(0, 4), DictationInsert::Refused);
}

#[test]
fn dictation_posts_every_character_to_a_text_box_that_reads_late() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowTextW, PeekMessageW, MSG,
        PM_REMOVE, WS_POPUP,
    };
    let class: Vec<u16> = "EDIT\0".encode_utf16().collect();
    let style = WS_POPUP | u32::try_from(ES_MULTILINE | ES_WANTRETURN).unwrap();
    // SAFETY: a hidden system text box owned, pumped and destroyed by this thread.
    unsafe {
        let field = CreateWindowExW(
            0,
            class.as_ptr(),
            ptr::null(),
            style,
            0,
            0,
            100,
            100,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        );
        assert!(!field.is_null());
        assert_eq!(class_name(field), "Edit");
        assert!(late_reader(field).is_none());
        let units = text_units("Hello wörld 👋.\nBye...", true).unwrap();
        // The whole burst is queued before the text box reads any of it.
        assert_eq!(post_units(field, &units), DictationInsert::Inserted);
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&raw mut message, field, 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&raw const message);
        }
        let mut text = [0_u16; 128];
        let len = usize::try_from(GetWindowTextW(field, text.as_mut_ptr(), 128)).unwrap();
        assert_eq!(
            String::from_utf16_lossy(&text[..len]),
            "Hello wörld 👋.\r\nBye..."
        );
        DestroyWindow(field);
        assert_eq!(post_units(field, &units), DictationInsert::Refused);
    }
}
