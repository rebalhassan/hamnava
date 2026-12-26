//! Cuts streamed assistant text into speakable segments without losing a byte.

/// Longest segment emitted outside a code fence before a forced whitespace split.
const MAX_SEGMENT_BYTES: usize = 400;

/// Incremental, lossless sentence segmenter for streamed replies.
///
/// A boundary is a `.`, `!` or `?` followed by whitespace, or a newline, outside a
/// fenced code block. Text inside a fence is held until the fence closes.
///
/// # Examples
/// ```
/// use hamnava_core::ReplySegmenter;
/// let mut s = ReplySegmenter::new();
/// assert_eq!(s.push("Hi there. How"), vec!["Hi there. ".to_owned()]);
/// assert_eq!(s.finish(), "How");
/// ```
#[derive(Debug, Default)]
pub struct ReplySegmenter {
    buffer: String,
}

impl ReplySegmenter {
    /// Creates an empty segmenter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends one streamed delta and returns every segment it completed.
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.buffer.push_str(delta);
        let mut out = Vec::new();
        while let Some(end) = next_boundary(&self.buffer) {
            let rest = self.buffer.split_off(end);
            out.push(std::mem::replace(&mut self.buffer, rest));
        }
        out
    }

    /// Returns whatever text remains; empty when nothing is buffered.
    pub fn finish(&mut self) -> String {
        std::mem::take(&mut self.buffer)
    }
}

/// End offset of the first complete segment in `text`, if any.
///
/// Re-scans from the start each call so fence state is never stale; buffers stay
/// short outside fences, so the quadratic worst case is one long code block.
/// Any triple-backtick run toggles fence state, wherever it sits on a line (indented list items
/// and mid-line fences included), so code is never cut into spoken prose.
/// Every returned offset is a char boundary and at most `MAX_SEGMENT_BYTES`.
fn next_boundary(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut in_fence = false;
    let mut last_space = None;
    let mut index = 0;
    while index < bytes.len() {
        if bytes
            .get(index..)
            .is_some_and(|rest| rest.starts_with(b"```"))
        {
            in_fence = !in_fence;
            index = index.saturating_add(3);
            continue;
        }
        if in_fence {
            index = index.saturating_add(1);
            continue;
        }
        if index >= MAX_SEGMENT_BYTES {
            // No sentence end in sight: cut at the last space, or at the last
            // char boundary for text without spaces (e.g. CJK).
            return last_space.or_else(|| (1..=index).rev().find(|&at| text.is_char_boundary(at)));
        }
        let byte = bytes.get(index).copied().unwrap_or_default();
        if byte == b'\n' {
            return Some(index.saturating_add(1));
        }
        // A trailing `.` stays undecided until the next delta shows what follows.
        if matches!(byte, b'.' | b'!' | b'?')
            && index.saturating_add(2) <= MAX_SEGMENT_BYTES
            && bytes
                .get(index.saturating_add(1))
                .is_some_and(u8::is_ascii_whitespace)
        {
            return Some(index.saturating_add(2));
        }
        if byte.is_ascii_whitespace() {
            last_space = Some(index.saturating_add(1));
        }
        index = index.saturating_add(1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn run(deltas: &[&str]) -> Vec<String> {
        let mut segmenter = ReplySegmenter::new();
        let mut out: Vec<String> = deltas.iter().flat_map(|d| segmenter.push(d)).collect();
        out.push(segmenter.finish());
        out
    }

    #[test]
    fn first_sentence_is_released_before_the_reply_ends() {
        let mut segmenter = ReplySegmenter::new();
        assert_eq!(segmenter.push("Sure. The"), vec!["Sure. ".to_owned()]);
        assert_eq!(segmenter.finish(), "The");
    }

    #[test]
    fn decimals_and_mid_word_dots_do_not_split() {
        assert_eq!(
            run(&["Version 3.5 is out", "."]),
            vec!["Version 3.5 is out.".to_owned()]
        );
    }

    #[test]
    fn code_fence_is_never_split() {
        let out = run(&["Run this:\n```sh\necho a. b\n", "echo c!\n```\nDone."]);
        assert!(out.iter().all(|s| s.matches("```").count() % 2 == 0));
        assert_eq!(
            out.concat(),
            "Run this:\n```sh\necho a. b\necho c!\n```\nDone."
        );
    }

    #[test]
    fn long_run_without_punctuation_splits_at_whitespace() {
        let text = "word ".repeat(200);
        let out = run(&[&text]);
        assert!(out.len() > 1);
        assert!(out.iter().all(|s| s.len() <= MAX_SEGMENT_BYTES));
    }

    #[test]
    fn indented_and_mid_line_fences_are_never_split() {
        for text in [
            "Steps:\n   ```sh\n   echo a. b\n   ```\nDone.",
            "Run: ```\ncode. x\n```\nok.",
        ] {
            let out = run(&[text]);
            assert!(
                out.iter().all(|s| s.matches("```").count() % 2 == 0),
                "{out:?}"
            );
            assert_eq!(out.concat(), text);
        }
    }

    #[test]
    fn text_without_spaces_is_still_capped() {
        let text = "あ".repeat(300);
        let out = run(&[&text]);
        assert!(out.len() > 1);
        assert!(out.iter().all(|s| s.len() <= MAX_SEGMENT_BYTES));
        assert_eq!(out.concat(), text);
    }

    #[test]
    fn whitespace_at_the_cap_never_exceeds_it() {
        let text = format!("{} tail", "a".repeat(MAX_SEGMENT_BYTES));
        assert!(run(&[&text]).iter().all(|s| s.len() <= MAX_SEGMENT_BYTES));
    }

    proptest! {
        #[test]
        fn concatenation_is_lossless(chunks in proptest::collection::vec(".{0,40}", 0..20)) {
            let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
            prop_assert_eq!(run(&refs).concat(), chunks.concat());
        }
    }
}
