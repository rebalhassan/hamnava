//! Pure, deterministic tool-call classification. No I/O, no `async`.
use crate::chord::canonical_chord;
use crate::error::AgentError;
use crate::policy::rules::{MatchPredicate, PolicyFile, Rule, RuleAction};
use crate::policy::{PolicyContext, PolicyDecision, RiskLevel};
use crate::tool::{ControlAction, ToolCall};

/// Whether `text` looks like a password, key or card number.
///
/// Known secret-shaped substrings, mirroring the redaction pattern set
/// used by `hamnava-memory` (SEC-44 sibling check). Kept local and small
/// deliberately — this is a hard block, not a generalized secret scanner.
///
/// Invisible characters inside a secret do not hide it. Pass the whole text,
/// not a shortened one.
///
/// # Examples
/// ```
/// use hamnava_agent::looks_like_secret;
/// assert!(looks_like_secret("pass\u{200b}word: hunter2"));
/// assert!(!looks_like_secret("notes.txt"));
/// ```
#[must_use]
pub fn looks_like_secret(text: &str) -> bool {
    // Line breaks stay: without them, two words would become one.
    let visible: String = text
        .chars()
        .filter(|c| c.is_whitespace() || !is_invisible(*c))
        .collect();
    has_secret_shape(text) || has_secret_shape(&visible)
}

fn has_secret_shape(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let card_like = text.chars().filter(char::is_ascii_digit).count() >= 13 && text.len() <= 24;
    has_sk_key(text) || lower.contains("api_key") || lower.contains("password:") || card_like
}

/// True when `text` holds an `sk-`-prefixed key: the prefix starts a word
/// and is followed by a long run of key characters. A bare substring check
/// would also match prose such as "task-list" or "risk-free".
fn has_sk_key(text: &str) -> bool {
    const MIN_KEY_BODY: usize = 16;
    let is_key_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    text.match_indices("sk-").any(|(start, _)| {
        let starts_word = text[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !c.is_ascii_alphanumeric());
        starts_word
            && text[start + 3..]
                .chars()
                .take_while(|&c| is_key_char(c))
                .count()
                >= MIN_KEY_BODY
    })
}

/// True when `needles` contains a case-insensitive substring of `haystack`.
fn contains_any(haystack: &str, needles: &[String]) -> bool {
    let lower = haystack.to_ascii_lowercase();
    needles
        .iter()
        .any(|n| lower.contains(&n.to_ascii_lowercase()))
}

/// Foreground predicates: `foreground_class_in` and
/// `foreground_title_matches` are alternatives when both are present (a
/// privileged prompt is recognised by either its class or its title), unless
/// `foreground_needs_both` is set. Then a title that says nothing counts as a hit,
/// because it could be the one that the rule is about.
fn foreground_matches(m: &MatchPredicate, ctx: &PolicyContext) -> bool {
    if m.foreground_class_in.is_none() && m.foreground_title_matches.is_none() {
        return true;
    }
    let Some(fg) = &ctx.foreground else {
        return false;
    };
    let class_hit = m.foreground_class_in.as_ref().is_some_and(|classes| {
        fg.app_id.as_ref().is_some_and(|id| {
            classes.iter().any(|c| {
                let normalized_id = id.to_ascii_lowercase();
                let normalized_class = c.to_ascii_lowercase();
                normalized_class.trim_end_matches(".exe") == normalized_id.trim_end_matches(".exe")
            })
        })
    });
    let title_hit = m.foreground_title_matches.as_ref().is_some_and(|titles| {
        fg.title
            .as_ref()
            .is_some_and(|title| contains_any(title, titles))
    });
    if m.foreground_needs_both == Some(true) {
        let is_silent = fg.title.as_ref().map_or(true, |title| {
            title.chars().all(|c| c.is_whitespace() || is_invisible(c))
        });
        class_hit && (title_hit || is_silent)
    } else {
        class_hit || title_hit
    }
}

fn matches_predicate(m: &MatchPredicate, call: &ToolCall, ctx: &PolicyContext) -> bool {
    if m.tool
        .as_ref()
        .is_some_and(|tool| tool != call.name().as_ref())
    {
        return false;
    }
    if m.tool_in
        .as_ref()
        .is_some_and(|tools| !tools.iter().any(|t| t == call.name().as_ref()))
    {
        return false;
    }
    if let Some(chords) = &m.chord_in {
        let ToolCall::PressKeys { chord } = call else {
            return false;
        };
        let canonical = canonical_chord(chord);
        if !chords.iter().any(|c| canonical_chord(c) == canonical) {
            return false;
        }
    }
    if m.text_matches_secret_pattern == Some(true) {
        let (ToolCall::TypeText { text }
        | ToolCall::UseControl {
            text: Some(text), ..
        }) = call
        else {
            return false;
        };
        if !looks_like_secret(text) {
            return false;
        }
    }
    if let Some(needles) = &m.code_contains {
        let ToolCall::Canvas { code, .. } = call else {
            return false;
        };
        if !needles.iter().any(|needle| code.contains(needle.as_str())) {
            return false;
        }
    }
    // Sensitive-foreground rules must not prevent observation, questions or
    // completion; the agent needs those paths to explain a refusal and stop.
    if (m.foreground_class_in.is_some() || m.foreground_title_matches.is_some())
        && !call.is_state_changing()
    {
        return false;
    }
    if !foreground_matches(m, ctx) {
        return false;
    }
    if m.foreground_unavailable == Some(true) && ctx.foreground.is_some() {
        return false;
    }
    if let Some(phrases) = &m.observation_text_matches {
        // Only state-changing calls are held back by what the screen shows;
        // observe/wait/ask_user/done must stay available so the run can
        // re-observe or stop instead of deadlocking.
        if !call.is_state_changing() {
            return false;
        }
        let Some(obs) = &ctx.last_observation_text else {
            return false;
        };
        if !contains_any(obs, phrases) {
            return false;
        }
    }
    if let Some(rate) = &m.session_rate_exceeds {
        let current = match rate.metric.as_str() {
            "clicks_per_second" => ctx.session_clicks_last_second,
            "chars_per_second" => ctx.session_chars_typed_last_second,
            _ => return false,
        };
        if current <= rate.limit {
            return false;
        }
    }
    true
}

fn decision_for_rule(rule: &Rule) -> PolicyDecision {
    match rule.action {
        RuleAction::Auto => PolicyDecision::Auto,
        RuleAction::Confirm => PolicyDecision::Confirm {
            summary: rule.description.clone(),
            risk: RiskLevel::Medium,
            rule_id: Some(rule.id.clone()),
        },
        RuleAction::Block => PolicyDecision::Blocked {
            reason: rule.reason.clone(),
            rule_id: Some(rule.id.clone()),
        },
    }
}

/// The file and document tools' defaults, from the driver's facts about
/// the target: writing something new or something this run made is
/// automatic; replacing, editing or moving the user's own files asks.
fn file_default(call: &ToolCall, ctx: &PolicyContext) -> Option<PolicyDecision> {
    let confirm = |summary: String| PolicyDecision::Confirm {
        summary,
        risk: RiskLevel::Medium,
        rule_id: None,
    };
    let decision = match call {
        ToolCall::WriteFile { path, .. } | ToolCall::SaveDocument { path, .. }
            if ctx.target_exists && !ctx.created_by_this_run =>
        {
            confirm(format!("Overwrite {path}"))
        }
        ToolCall::EditFile { path, .. } if !ctx.created_by_this_run => {
            confirm(format!("Edit {path}"))
        }
        ToolCall::MovePath { from, to } if !ctx.created_by_this_run => {
            confirm(format!("Move {from} to {to}"))
        }
        ToolCall::ListDir { .. }
        | ToolCall::ReadFile { .. }
        | ToolCall::FindFiles { .. }
        | ToolCall::ReadDocument { .. }
        | ToolCall::WebSearch { .. }
        | ToolCall::FetchUrl { .. }
        | ToolCall::WriteFile { .. }
        | ToolCall::SaveDocument { .. }
        | ToolCall::EditFile { .. }
        | ToolCall::MovePath { .. } => PolicyDecision::Auto,
        ToolCall::TrashPath { path } => confirm(format!("Move {path} to the recycle bin")),
        ToolCall::DownloadFile { url, path } => confirm(format!("Download {url} to {path}")),
        _ => return None,
    };
    Some(decision)
}

/// Characters of a control's name shown on the permission card.
const MAX_SUMMARY_NAME: usize = 60;

/// What a call does, in words for the permission card: one short line.
/// `None` for the tools whose card names the tool.
fn action_words(call: &ToolCall) -> Option<String> {
    let (target, action) = match call {
        ToolCall::UseControl { target, action, .. } => (target, action),
        ToolCall::SystemCommand { command, value } => {
            return Some(system_words(command, value.as_deref()));
        }
        _ => return None,
    };
    let verb = match action {
        ControlAction::Press => "Press",
        ControlAction::Fill => "Fill",
        ControlAction::Toggle => "Toggle",
        ControlAction::Select => "Select",
        ControlAction::Expand => "Expand",
        ControlAction::Collapse => "Collapse",
        ControlAction::Focus => "Focus",
    };
    Some(format!("{verb} {}", control_name(target)))
}

/// What a system command does, in words.
fn system_words(command: &str, value: Option<&str>) -> String {
    use hamnava_platform::SystemCommand as Command;
    let words = match Command::parse(command, value) {
        Ok(Command::Minimize) => "Minimize the window",
        Ok(Command::Maximize) => "Maximize the window",
        Ok(Command::Restore) => "Restore the window",
        Ok(Command::LeftHalf) => "Move the window to the left half of the screen",
        Ok(Command::RightHalf) => "Move the window to the right half of the screen",
        Ok(Command::OpenSettings(_)) => {
            let page = value.unwrap_or_default().replace('_', " ");
            return format!("Open {page} settings");
        }
        Ok(Command::SetVolume(volume)) => return format!("Set volume to {volume}"),
        Ok(Command::Mute) => "Mute the sound",
        Ok(Command::Unmute) => "Unmute the sound",
        Ok(Command::PlayPause) => "Play or pause media",
        Ok(Command::NextTrack) => "Play the next track",
        Ok(Command::PreviousTrack) => "Play the previous track",
        // Parsed calls were checked already; anything else names nothing.
        Err(_) => "Run a system command",
    };
    words.into()
}

/// Whether `c` shows nothing itself: control characters, and formatting that
/// hides or reorders the text around it.
fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Zero-width non-joiner and joiner: invisible, but they shape the letters
/// and emoji on both sides of them.
const fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// One word without its invisible characters. A joiner stays only between
/// two visible characters.
fn visible_word(word: &str) -> String {
    let mut shown = String::new();
    let mut joiner = None;
    for c in word.chars() {
        if is_joiner(c) {
            joiner = Some(c);
        } else if !is_invisible(c) {
            if let Some(joiner) = joiner.take().filter(|_| !shown.is_empty()) {
                shown.push(joiner);
            }
            shown.push(c);
        }
    }
    shown
}

/// Untrusted text, such as a control's name, as the user may see it.
///
/// It is on one line, without invisible or direction-changing characters, and
/// cut with `…` after 60 characters. Empty when nothing in it is visible.
///
/// # Examples
/// ```
/// use hamnava_agent::visible_name;
/// assert_eq!(visible_name("Save\n as\u{202e}"), "Save as");
/// assert_eq!(visible_name("\u{200b}"), "");
/// ```
#[must_use]
pub fn visible_name(text: &str) -> String {
    let words = text
        .split_whitespace()
        .map(visible_word)
        .filter(|word| !word.is_empty());
    let name = words.collect::<Vec<_>>().join(" ");
    let mut chars = name.chars();
    let short: String = chars.by_ref().take(MAX_SUMMARY_NAME).collect();
    if chars.next().is_none() {
        return name;
    }
    format!("{}…", short.trim_end_matches(is_joiner))
}

/// A control's visible name on one short line. A control number like `#63`
/// means nothing to the user; a bare `7` is a name, as on a calculator.
fn control_name(target: &str) -> String {
    let name = visible_name(target);
    let is_number = name
        .strip_prefix('#')
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()));
    if name.is_empty() || is_number {
        return "a control".into();
    }
    name
}

fn default_for_tool(call: &ToolCall, ctx: &PolicyContext, file: &PolicyFile) -> PolicyDecision {
    if let ToolCall::Mcp { server, tool, .. } = call {
        return PolicyDecision::Confirm {
            summary: format!("Run {tool} from {server}"),
            risk: RiskLevel::Medium,
            rule_id: None,
        };
    }
    if let Some(decision) = file_default(call, ctx) {
        return decision;
    }
    match file.defaults.get(call.name().as_ref()) {
        Some(RuleAction::Auto) => PolicyDecision::Auto,
        Some(RuleAction::Confirm) => PolicyDecision::Confirm {
            summary: match call {
                // Name the chord so the user is never approving blind.
                ToolCall::PressKeys { chord } => format!("Press {chord}"),
                _ => action_words(call).unwrap_or_else(|| format!("Run {}", call.name())),
            },
            risk: RiskLevel::Low,
            rule_id: None,
        },
        Some(RuleAction::Block) | None => PolicyDecision::Blocked {
            reason: "no default policy for this tool".into(),
            rule_id: None,
        },
    }
}

/// Strictness order used to pick among several matching rules.
const fn severity(action: RuleAction) -> u8 {
    match action {
        RuleAction::Auto => 0,
        RuleAction::Confirm => 1,
        RuleAction::Block => 2,
    }
}

/// Classifies one `ToolCall` against the loaded rule set.
///
/// Every matching rule is considered and the most restrictive wins
/// (Block over Confirm over Auto), so an earlier Confirm rule can never
/// hide a later Block; ties go to the earlier rule. With no match the
/// `defaults` apply. The §9.4 downgrade — pointer tracking unavailable
/// forces `Confirm` on every state-changing tool — is applied last, so it
/// can only ever raise a decision's strictness, never lower it.
#[must_use]
pub fn evaluate(call: &ToolCall, ctx: &PolicyContext, file: &PolicyFile) -> PolicyDecision {
    let winner = file
        .rules
        .iter()
        .filter(|r| !(r.user_overridable && ctx.builtin_auto_approved))
        .filter(|r| matches_predicate(&r.matcher, call, ctx))
        .fold(None::<&Rule>, |best, rule| match best {
            Some(b) if severity(b.action) >= severity(rule.action) => Some(b),
            _ => Some(rule),
        });
    let base = winner.map_or_else(
        || {
            let preapproved = match call {
                ToolCall::Mcp { .. } => ctx.mcp_auto_approved,
                _ => ctx.builtin_auto_approved,
            };
            if preapproved {
                PolicyDecision::Auto
            } else {
                default_for_tool(call, ctx, file)
            }
        },
        decision_for_rule,
    );
    // An address the run never saw could carry anything the model read
    // (file text in a query string): no rule or preapproval lets it go
    // out unasked.
    if let Some(url) = call.web_address() {
        if !ctx.url_known && !matches!(base, PolicyDecision::Blocked { .. }) {
            return PolicyDecision::Confirm {
                summary: format!("Open an address that did not come from you or a search: {url}"),
                risk: RiskLevel::High,
                rule_id: None,
            };
        }
    }
    if ctx.builtin_ask_required && matches!(base, PolicyDecision::Auto) {
        return PolicyDecision::Confirm {
            summary: action_words(call).unwrap_or_else(|| format!("Run {}", call.name())),
            risk: RiskLevel::Low,
            rule_id: None,
        };
    }

    if !(ctx.pointer_tracking_available
        || ctx.mcp_auto_approved && matches!(call, ToolCall::Mcp { .. }))
        && call.needs_pointer_watch()
        && matches!(base, PolicyDecision::Auto)
    {
        return PolicyDecision::Confirm {
            summary: format!(
                "{} (no pointer tracking available)",
                action_words(call).unwrap_or_else(|| format!("Confirm {}", call.name()))
            ),
            risk: RiskLevel::Medium,
            rule_id: None,
        };
    }
    base
}

/// Adapter implementing the [`PolicyEngine`] trait over the pure
/// [`evaluate`] fn.
#[derive(Debug)]
pub struct DefaultPolicyEngine {
    file: PolicyFile,
}

impl DefaultPolicyEngine {
    /// Loads the bundled policy file.
    ///
    /// # Errors
    /// Returns [`AgentError::PolicyFile`] if the bundled `policy.toml`
    /// fails to parse or validate.
    pub fn new() -> Result<Self, AgentError> {
        Ok(Self {
            file: PolicyFile::load_bundled()?,
        })
    }
}

/// Deterministic classification interface.
pub trait PolicyEngine: Send + Sync {
    /// Classifies `call` given the freshly gathered `ctx`.
    fn classify(&self, call: &ToolCall, ctx: &PolicyContext) -> PolicyDecision;
}

impl PolicyEngine for DefaultPolicyEngine {
    fn classify(&self, call: &ToolCall, ctx: &PolicyContext) -> PolicyDecision {
        evaluate(call, ctx, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::rules::PolicyFile;
    use crate::policy::{PolicyContext, PolicyDecision, TrustLevel};
    use crate::tool::{ClickButton, ClickCount, ToolCall};
    use hamnava_platform::ForegroundWindowInfo;

    mod controls;
    mod stage2_tools;

    #[test]
    fn invisible_characters_do_not_hide_a_secret() {
        for text in [
            "sk-ant-\u{200d}api03-abcdefghijklmnop",
            "s\u{200b}k-ant-api03-abcdefghijklmnop",
            "pass\u{200c}word: x",
            "4111\u{2060}1111\u{2060}1111\u{2060}1111",
            // Visible only as it stands: joined up, the key would not start a word.
            "x\u{200b}sk-ant-api03-abcdefghijklmnop",
            "desk\nsk-ant-api03-abcdefghijklmnop",
        ] {
            assert!(looks_like_secret(text), "{text:?}");
        }
        assert!(!looks_like_secret(
            "\u{645}\u{6cc}\u{200c}\u{62e} task-list"
        ));
    }

    #[test]
    fn a_visible_name_keeps_a_joiner_only_between_visible_characters() {
        // A Persian word, a joined emoji, and one whose selector is dropped.
        let persian = "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}";
        let emoji = "\u{1f468}\u{200d}\u{1f469}";
        for (text, expected) in [
            (persian, persian),
            (emoji, emoji),
            (
                "\u{2764}\u{fe0f}\u{200d}\u{1f525}",
                "\u{2764}\u{200d}\u{1f525}",
            ),
            ("\u{200d}Save\u{200c} as\u{200d}", "Save as"),
            ("\u{200c}\u{200d}", ""),
        ] {
            assert_eq!(visible_name(text), expected, "{text:?}");
        }
        let cut = format!("{}\u{200d}bc", "a".repeat(59));
        assert_eq!(visible_name(&cut), format!("{}…", "a".repeat(59)));
    }

    #[test]
    fn mcp_auto_approval_skips_downgrade_but_never_blocks() {
        let mut ctx = base_ctx();
        ctx.pointer_tracking_available = false;
        let call = ToolCall::Mcp {
            server: "fake".into(),
            tool: "echo".into(),
            arguments: serde_json::json!({}),
        };
        let file = PolicyFile::load_bundled().unwrap();
        assert!(matches!(
            evaluate(&call, &ctx, &file),
            PolicyDecision::Confirm { .. }
        ));
        ctx.mcp_auto_approved = true;
        assert!(matches!(evaluate(&call, &ctx, &file), PolicyDecision::Auto));
        ctx.foreground.as_mut().unwrap().title = Some("screen lock".into());
        assert!(matches!(
            evaluate(&call, &ctx, &file),
            PolicyDecision::Blocked { .. }
        ));
    }

    fn base_ctx() -> PolicyContext {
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

    fn file() -> PolicyFile {
        PolicyFile::load_bundled().unwrap()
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

    #[test]
    fn builtin_preapproval_turns_default_confirm_into_auto() {
        let mut ctx = base_ctx();
        assert!(matches!(
            evaluate(&click(), &ctx, &file()),
            PolicyDecision::Confirm { .. }
        ));
        ctx.builtin_auto_approved = true;
        assert!(matches!(
            evaluate(&click(), &ctx, &file()),
            PolicyDecision::Auto
        ));
    }

    #[test]
    fn builtin_preapproval_never_overrides_rules() {
        let mut ctx = base_ctx();
        ctx.builtin_auto_approved = true;
        ctx.foreground.as_mut().unwrap().title = Some("screen lock".into());
        assert!(matches!(
            evaluate(&click(), &ctx, &file()),
            PolicyDecision::Blocked { .. }
        ));
        ctx.foreground = None; // forced confirm-typing rule
        let typing = ToolCall::TypeText {
            text: "hello".into(),
        };
        assert!(matches!(
            evaluate(&typing, &ctx, &file()),
            PolicyDecision::Confirm { .. }
        ));
    }

    #[test]
    fn always_allow_overrides_the_sensitive_tool_confirm_but_not_blocks() {
        let open = ToolCall::OpenApplication {
            app_id: "org.kde.kwrite".into(),
        };
        let mut ctx = base_ctx();
        assert!(matches!(
            evaluate(&open, &ctx, &file()),
            PolicyDecision::Confirm { .. }
        ));
        ctx.builtin_auto_approved = true;
        assert!(matches!(
            evaluate(&open, &ctx, &file()),
            PolicyDecision::Auto
        ));
        let power = ToolCall::PressKeys {
            chord: "Alt+F4".into(),
        };
        assert!(matches!(
            evaluate(&power, &ctx, &file()),
            PolicyDecision::Blocked { .. }
        ));
    }

    #[test]
    fn ask_turns_a_default_auto_tool_into_confirm() {
        let mut ctx = base_ctx();
        assert!(matches!(
            evaluate(&ToolCall::Observe, &ctx, &file()),
            PolicyDecision::Auto
        ));
        ctx.builtin_ask_required = true;
        assert!(matches!(
            evaluate(&ToolCall::Observe, &ctx, &file()),
            PolicyDecision::Confirm { .. }
        ));
    }

    #[test]
    fn always_allow_needs_no_pointer_tracking_for_tools_the_pointer_cannot_misdirect() {
        let mut ctx = base_ctx();
        ctx.pointer_tracking_available = false;
        ctx.builtin_auto_approved = true;
        for call in [
            ToolCall::OpenApplication {
                app_id: "notepad".into(),
            },
            ToolCall::FocusWindow {
                window_id: "1".into(),
            },
            ToolCall::WriteClipboard { text: "x".into() },
        ] {
            assert!(
                matches!(evaluate(&call, &ctx, &file()), PolicyDecision::Auto),
                "{}",
                call.name()
            );
        }
        let typing = ToolCall::TypeText { text: "x".into() };
        assert!(matches!(
            evaluate(&typing, &ctx, &file()),
            PolicyDecision::Confirm { .. }
        ));
    }

    #[test]
    fn builtin_preapproval_still_downgrades_without_pointer_tracking() {
        let mut ctx = base_ctx();
        ctx.builtin_auto_approved = true;
        ctx.pointer_tracking_available = false;
        assert!(matches!(
            evaluate(&click(), &ctx, &file()),
            PolicyDecision::Confirm { .. }
        ));
    }

    #[test]
    fn block_chord_power_blocks_alt_f4() {
        let call = ToolCall::PressKeys {
            chord: "Alt+F4".into(),
        };
        let d = evaluate(&call, &base_ctx(), &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn sk_key_heuristic_ignores_prose_with_sk_substrings() {
        for prose in [
            "risk-free trial",
            "task-list",
            "my desk-lamp",
            "disk-usage report",
        ] {
            assert!(!looks_like_secret(prose), "{prose:?} flagged as a secret");
        }
        assert!(looks_like_secret("key: sk-ant-api03-abcdefghijklmnop"));
        assert!(looks_like_secret("(sk-proj-ABCDEFGHIJKLMNOPQR)"));
    }

    #[test]
    fn block_secret_text_blocks_password_shaped_payload() {
        let call = ToolCall::TypeText {
            text: "sk-ANTAPIKEY1234567890abcdef".into(),
        };
        let d = evaluate(&call, &base_ctx(), &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn block_privileged_foreground_blocks_polkit() {
        let mut ctx = base_ctx();
        ctx.foreground = Some(ForegroundWindowInfo {
            title: Some("Authentication Required".into()),
            app_id: Some("polkit-gnome-authentication-agent-1".into()),
        });
        let d = evaluate(&click(), &ctx, &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn block_privileged_foreground_blocks_lock_screen_title_alone() {
        let mut ctx = base_ctx();
        ctx.foreground = Some(ForegroundWindowInfo {
            title: Some("Screen Lock".into()),
            app_id: Some("someshell".into()),
        });
        let d = evaluate(&click(), &ctx, &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn escalate_password_context_blocks_with_override() {
        let mut ctx = base_ctx();
        ctx.last_observation_text = Some("Please enter password to continue".into());
        let d = evaluate(&click(), &ctx, &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn password_context_does_not_block_observe_or_done() {
        let mut ctx = base_ctx();
        ctx.last_observation_text = Some("Please enter password to continue".into());
        assert!(matches!(
            evaluate(&ToolCall::Observe, &ctx, &file()),
            PolicyDecision::Auto
        ));
        let done = ToolCall::Done {
            summary: "stopped".into(),
        };
        assert!(matches!(
            evaluate(&done, &ctx, &file()),
            PolicyDecision::Auto
        ));
    }

    #[test]
    fn confirm_typing_when_foreground_unknown_forces_confirm() {
        let mut ctx = base_ctx();
        ctx.foreground = None;
        let call = ToolCall::TypeText {
            text: "hello".into(),
        };
        let d = evaluate(&call, &ctx, &file());
        assert!(matches!(d, PolicyDecision::Confirm { .. }));
    }

    #[test]
    fn rate_limit_clicks_blocks_above_threshold() {
        let mut ctx = base_ctx();
        ctx.session_clicks_last_second = 6;
        let d = evaluate(&click(), &ctx, &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn rate_limit_typing_blocks_above_threshold() {
        let mut ctx = base_ctx();
        ctx.session_chars_typed_last_second = 250;
        let call = ToolCall::TypeText { text: "x".into() };
        let d = evaluate(&call, &ctx, &file());
        assert!(matches!(d, PolicyDecision::Blocked { .. }));
    }

    #[test]
    fn defaults_apply_when_no_rule_matches() {
        let d = evaluate(&ToolCall::Observe, &base_ctx(), &file());
        assert!(matches!(d, PolicyDecision::Auto));
    }

    #[test]
    fn pointer_tracking_unavailable_downgrades_state_changing_tool_to_confirm() {
        let mut ctx = base_ctx();
        ctx.pointer_tracking_available = false;
        let call = ToolCall::Scroll {
            u: 0.5,
            v: 0.5,
            monitor: "0".into(),
            dx: 0,
            dy: 10,
        };
        let d = evaluate(&call, &ctx, &file());
        assert!(matches!(d, PolicyDecision::Confirm { .. }));
    }

    #[test]
    fn power_chord_variants_are_all_blocked() {
        for chord in [
            "alt+f4",
            "ALT+F4",
            "F4+Alt",
            "Control+Alt+Del",
            "Delete+Alt+Ctrl",
            "Command+Q",
            "Meta+q",
            "Cmd+Ctrl+Q",
            "Option+Cmd+Esc",
        ] {
            let call = ToolCall::PressKeys {
                chord: chord.into(),
            };
            let d = evaluate(&call, &base_ctx(), &file());
            assert!(
                matches!(d, PolicyDecision::Blocked { .. }),
                "{chord} must be blocked, got {d:?}"
            );
        }
    }

    #[test]
    fn default_press_keys_confirm_names_the_chord() {
        let call = ToolCall::PressKeys {
            chord: "Ctrl+S".into(),
        };
        let PolicyDecision::Confirm { summary, .. } = evaluate(&call, &base_ctx(), &file()) else {
            panic!("expected Confirm");
        };
        assert!(summary.contains("Ctrl+S"), "summary was {summary:?}");
    }

    #[test]
    fn privileged_foreground_class_match_ignores_case() {
        let mut ctx = base_ctx();
        ctx.foreground = Some(ForegroundWindowInfo {
            title: None,
            app_id: Some("consent.exe".into()),
        });
        let scroll = ToolCall::Scroll {
            u: 0.5,
            v: 0.5,
            monitor: "0".into(),
            dx: 0,
            dy: 5,
        };
        assert!(matches!(
            evaluate(&scroll, &ctx, &file()),
            PolicyDecision::Blocked { .. }
        ));
    }

    #[test]
    fn a_later_block_rule_beats_an_earlier_confirm_rule() {
        let mut ctx = base_ctx();
        ctx.foreground = None;
        ctx.session_chars_typed_last_second = 250;
        let call = ToolCall::TypeText { text: "x".into() };
        assert!(matches!(
            evaluate(&call, &ctx, &file()),
            PolicyDecision::Blocked { .. }
        ));
    }

    #[test]
    fn pointer_tracking_unavailable_leaves_observe_automatic() {
        let mut ctx = base_ctx();
        ctx.pointer_tracking_available = false;
        let d = evaluate(&ToolCall::Observe, &ctx, &file());
        assert!(matches!(d, PolicyDecision::Auto));
    }
}
