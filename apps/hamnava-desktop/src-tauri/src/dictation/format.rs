fn after_cue<'text>(text: &'text str, cue: &str) -> Option<&'text str> {
    text.get(..cue.len())?
        .eq_ignore_ascii_case(cue)
        .then(|| text.get(cue.len()..))
        .flatten()
}

/// Applies spoken layout cues where the field takes line breaks; otherwise
/// returns one whitespace-normalized line.
pub(super) fn format_text(text: &str, line_breaks: bool) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !line_breaks {
        return normalized;
    }
    let mut formatted = String::with_capacity(normalized.len());
    for chunk in normalized.split_inclusive([',', ';', '.', '?', '!']) {
        let candidate = chunk.trim_start();
        if let Some(rest) = after_cue(candidate, "bullet ") {
            if !formatted.is_empty() {
                formatted.push('\n');
            }
            formatted.push_str("- ");
            formatted.push_str(rest.trim_end_matches([',', ';']));
        } else if let Some(rest) = after_cue(candidate, "new paragraph ") {
            if !formatted.is_empty() {
                formatted.push_str("\n\n");
            }
            formatted.push_str(rest);
        } else if let Some(rest) = after_cue(candidate, "new line ") {
            if !formatted.is_empty() {
                formatted.push('\n');
            }
            formatted.push_str(rest);
        } else {
            formatted.push_str(chunk);
        }
    }
    formatted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictation_format_notes_and_message() {
        assert_eq!(
            format_text("Bullet pick up milk, bullet call Sam.", true),
            "- pick up milk\n- call Sam."
        );
        assert_eq!(
            format_text("An actual bullet point.\n  Café 😁", false),
            "An actual bullet point. Café 😁"
        );
    }

    #[test]
    fn dictation_format_literal_bullet() {
        assert_eq!(
            format_text("That was a bullet point.", true),
            "That was a bullet point."
        );
        assert_eq!(
            format_text("A note. New paragraph Now this.", true),
            "A note.\n\nNow this."
        );
        assert_eq!(
            format_text("Dear Sam, new line Thanks.", true),
            "Dear Sam,\nThanks."
        );
        assert_eq!(
            format_text("Dear Sam, new line Thanks.", false),
            "Dear Sam, new line Thanks."
        );
    }
}
