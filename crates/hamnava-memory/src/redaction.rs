//! FR-49 redaction: strips emails, phone numbers, card-shaped digit runs,
//! and API-key-shaped strings before any candidate text is written.
use std::sync::LazyLock;

use regex::Regex;

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}")
        .expect("EMAIL regex literal is compile-time-known valid")
});
static PHONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\+?\d{1,3}[-.\s]?)?(\(?\d{3}\)?[-.\s]?){2}\d{4}")
        .expect("PHONE regex literal is compile-time-known valid")
});
static CARD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b\d(?:[ -]?\d){12,18}\b").expect("CARD regex literal is compile-time-known valid")
});
static API_KEY: LazyLock<Regex> = LazyLock::new(|| {
    // Long unbroken alphanumeric runs with a plausible provider prefix or
    // enough entropy-looking length to be a credential, not prose.
    Regex::new(r"\b(sk-[A-Za-z0-9]{20,}|[A-Za-z0-9_-]{32,})\b")
        .expect("API_KEY regex literal is compile-time-known valid")
});

/// Replaces every match of the four patterns with `[REDACTED]`.
///
/// Order matters: card-shaped digits and API keys are checked before
/// phone numbers, so a long digit run is not partially masked by the
/// shorter phone pattern first.
#[must_use]
pub fn redact(text: &str) -> String {
    let text = EMAIL.replace_all(text, "[REDACTED]");
    let text = CARD.replace_all(&text, "[REDACTED]");
    let text = API_KEY.replace_all(&text, "[REDACTED]");
    let text = PHONE.replace_all(&text, "[REDACTED]");
    text.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_email() {
        assert_eq!(
            redact("contact me at jane.doe@example.com please"),
            "contact me at [REDACTED] please"
        );
    }

    #[test]
    fn redacts_phone_number() {
        assert_eq!(redact("call 555-123-4567 now"), "call [REDACTED] now");
    }

    #[test]
    fn redacts_card_shaped_digits() {
        assert_eq!(
            redact("card 4111 1111 1111 1111 exp"),
            "card [REDACTED] exp"
        );
    }

    #[test]
    fn redacts_api_key_shaped_string() {
        assert_eq!(
            redact("key is sk-abcdefghijklmnopqrstuvwxyz123456"),
            "key is [REDACTED]"
        );
    }

    #[test]
    fn leaves_ordinary_prose_untouched() {
        let s = "the user prefers dark mode and works on the hamnava project";
        assert_eq!(redact(s), s);
    }
}
