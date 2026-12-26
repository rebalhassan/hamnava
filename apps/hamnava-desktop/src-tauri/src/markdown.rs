//! Renders assistant response text as sanitized HTML. See
//! `DESIGN_Core.md` §7.4. Called once per response, on the full
//! accumulated text after `ResponseComplete` — never per-`TextDelta`
//! chunk (Global Constraints).
use pulldown_cmark::{html, Options, Parser};

/// Renders `text` as sanitized HTML.
///
/// Never fails: `pulldown-cmark` has no error path for malformed
/// markdown (it degrades gracefully, treating anything it can't parse as
/// literal text), and `ammonia::clean` only strips disallowed content —
/// it doesn't reject input either.
#[must_use]
pub fn render(text: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    let parser = Parser::new_ext(text, options);
    let mut unsafe_html = String::new();
    html::push_html(&mut unsafe_html, parser);
    // Default ammonia policy: strips `<script>`, event handlers
    // (`onclick` etc.), `javascript:`/`data:` URLs — appropriate for
    // model-generated text, which this crate treats as untrusted input
    // no differently from any other external content reaching a webview.
    ammonia::clean(&unsafe_html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_basic_markdown() {
        let html = render("**bold** and _italic_");
        assert!(html.contains("<strong>bold</strong>"));
        assert!(html.contains("<em>italic</em>"));
    }

    #[test]
    fn strips_script_tags() {
        let html = render("<script>alert('x')</script>hello");
        assert!(!html.contains("<script"));
        assert!(html.contains("hello"));
    }

    #[test]
    fn malformed_input_degrades_to_literal_text_instead_of_panicking() {
        let html = render("[unclosed link(");
        assert!(html.contains("unclosed link"));
    }
}
