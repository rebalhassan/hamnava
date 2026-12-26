//! Speech payload normalization and validated path identifier contracts.
#![cfg(feature = "tts")]

use hamnava_audio::tts::{SpokenText, VoiceId};
use hamnava_audio::TtsError;
use proptest::prelude::*;

fn spoken(source: &str) -> Option<String> {
    SpokenText::from_reply(source.to_owned())
        .unwrap()
        .map(|text| text.expose().to_owned())
}

#[test]
fn speech_is_prose_not_markup_or_destinations() {
    assert_eq!(spoken("Read [Settings](https://private.test) and `ready`.\n\n```rs\nSECRET_CODE\n```\n![SECRET_ALT](x)"), Some("Read Settings and ready.".into()));
    assert_eq!(spoken("```\ncode only\n```"), None);
    assert_eq!(spoken("    indented secret code\n"), None);
    assert_eq!(spoken(" \n\n"), None);
    assert_eq!(
        spoken("# Heading\n\n- First\n- Second\n\nText **bold** and *plain*."),
        Some("Heading First Second Text bold and plain.".into())
    );
}

#[test]
fn raw_html_images_and_autolinks_are_not_transmitted() {
    assert_eq!(spoken("<div>SECRET_HTML</div>\n\nRead <span>prose</span>.\n\n<https://private.test> ![SECRET_ALT](private.png)"), Some("Read prose.".into()));
    assert_eq!(spoken("<script>SECRET_SCRIPT</script>"), None);
    assert_eq!(spoken("![![nested](inside)](outside)"), None);
    assert_eq!(
        spoken("Read [label](https://private.test \"SECRET_TITLE\")."),
        Some("Read label.".into())
    );
}

#[test]
fn bare_urls_are_removed_without_losing_inline_code_or_entity_safety() {
    assert_eq!(
        spoken("Visit https://private.test/path?a=1 then use `std::path`."),
        Some("Visit then use std::path.".into())
    );
    assert_eq!(
        spoken("Visit https://private.test/path?a=1&amp;SECRET_QUERY=y then finish."),
        Some("Visit then finish.".into())
    );
    assert_eq!(
        spoken("ftp://private.test/file mailto:private@example.test"),
        None
    );
    assert_eq!(spoken("https://private.test/"), None);
    let huge_url = format!(
        "Read https://private.test/{} then stop.",
        "x".repeat(10_000)
    );
    assert_eq!(spoken(&huge_url), Some("Read then stop.".into()));
}

#[test]
fn speech_neutralizes_ssml_without_changing_the_displayed_source() {
    let source = "Use `<break time=\"3s\" />` and a &lt; b &gt; c.";
    assert_eq!(
        spoken(source),
        Some("Use ‹break time=\"3s\" /› and a ‹ b › c.".into())
    );
    assert!(source.contains("<break"));
    let text = SpokenText::from_reply("CONFIDENTIAL_REPLY".into())
        .unwrap()
        .unwrap();
    assert!(!format!("{text:?}").contains("CONFIDENTIAL_REPLY"));
}

#[test]
fn normalized_unicode_scalar_cap_skips_instead_of_truncating() {
    let boundary = SpokenText::from_reply("界".repeat(4000)).unwrap().unwrap();
    assert_eq!(boundary.expose().chars().count(), 4000);
    assert_eq!(
        SpokenText::from_reply("界".repeat(4001)).unwrap_err(),
        TtsError::TooLong
    );
    assert_eq!(
        SpokenText::from_reply(format!("{} ```\nignored\n```", "a".repeat(4001))).unwrap_err(),
        TtsError::TooLong
    );
    let excluded = format!("{}\n\n```\n{}\n```", "界".repeat(4000), "x".repeat(10_000));
    assert_eq!(spoken(&excluded), Some("界".repeat(4000)));
    assert_eq!(
        spoken(&format!("{} https://private.test/path", "界".repeat(4000))),
        Some("界".repeat(4000))
    );
    assert_eq!(
        SpokenText::preview().expose(),
        "Hello, I'm Hamnava. This is my voice."
    );
}

#[test]
fn voice_ids_cannot_escape_the_single_path_segment() {
    for invalid in ["", "../x?key=bad", "a/b", "a%2Fb", "a b", "a#b", "é", "a\n"] {
        assert!(matches!(
            VoiceId::parse(invalid.into()),
            Err(TtsError::InvalidVoice)
        ));
    }
    let valid = VoiceId::parse("Ab09_-".into()).unwrap();
    assert_eq!(valid.as_str(), "Ab09_-");
    assert_eq!(serde_json::to_string(&valid).unwrap(), "\"Ab09_-\"");
    assert!(VoiceId::parse("v".repeat(128)).is_ok());
    assert!(VoiceId::parse("v".repeat(129)).is_err());
}

proptest! {
    #[test]
    fn arbitrary_unicode_markdown_is_bounded_and_never_leaves_speech_tags(source in any::<String>()) {
        match SpokenText::from_reply(source) {
            Ok(Some(text)) => {
                prop_assert!(text.expose().chars().count() <= 4000);
                prop_assert!(!text.expose().contains(['<', '>']));
                prop_assert!(!text.expose().is_empty());
            }
            Ok(None) | Err(TtsError::TooLong) => {},
            Err(error) => prop_assert!(false, "unexpected code {}", error.code()),
        }
    }

    #[test]
    fn arbitrary_voice_strings_fail_closed(raw in any::<String>()) {
        let valid = !raw.is_empty() && raw.len() <= 128 && raw.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        let result = VoiceId::parse(raw.clone());
        prop_assert_eq!(result.is_ok(), valid);
        if let Ok(voice) = result {
            prop_assert_eq!(voice.as_str(), raw);
        }
    }
}

proptest! {
    #[test]
    fn a_long_reply_is_split_into_short_parts_without_losing_a_character(
        words in prop::collection::vec("[a-z。é]{1,900}[.!?]?", 1..60)
    ) {
        let reply = words.join(" ");
        let parts = SpokenText::parts_from_reply(reply.clone()).unwrap();
        if parts.len() > 1 {
            prop_assert!(parts.iter().all(|part| (1..=600).contains(&part.expose().chars().count())));
        }
        let bare = |text: &str| text.split_whitespace().collect::<String>();
        let spoken: String = parts.iter().map(|part| bare(part.expose())).collect();
        prop_assert_eq!(spoken, bare(&reply));
    }
}
