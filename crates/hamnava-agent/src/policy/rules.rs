//! Parses `policy.toml` (bundled, not user-editable).
use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::error::AgentError;
use crate::policy::TrustLevel;

const BUNDLED_POLICY: &str = include_str!("../../policy.toml");

const REQUIRED_TOOLS: [&str; 46] = crate::tool::BUILTIN_TOOL_NAMES;

/// The parsed `policy.toml`.
#[derive(Debug, Deserialize)]
pub struct PolicyFile {
    /// Schema version of the file.
    pub version: u32,
    /// Default action per tool name when no rule matches.
    pub defaults: HashMap<String, RuleAction>,
    /// Ordered rules; the first match wins.
    pub rules: Vec<Rule>,
}

/// One policy rule.
#[derive(Debug, Deserialize)]
pub struct Rule {
    /// Stable identifier, asserted by the per-rule fixture tests.
    pub id: String,
    /// Human-readable description.
    pub description: String,
    /// Conditions that must all hold for the rule to fire.
    #[serde(rename = "match")]
    pub matcher: MatchPredicate,
    /// What to do when the rule fires.
    pub action: RuleAction,
    /// Reason shown to the user.
    pub reason: String,
    /// Trust level at which a block becomes eligible for a typed-"yes"
    /// override in the UI.
    #[serde(default)]
    pub override_allowed_at_trust: Option<TrustLevelToml>,
    /// When true, the rule applies at every trust level.
    #[serde(default)]
    pub force_regardless_of_trust: bool,
    /// When true, a user's Always allow for the tool skips this rule.
    #[serde(default)]
    pub user_overridable: bool,
}

/// `TrustLevel` is not `Deserialize` in `policy/mod.rs` (it is a runtime
/// enum shared with `PolicyContext`); this local wrapper owns the TOML
/// string mapping and converts on use.
#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevelToml {
    /// Maps to [`TrustLevel::Supervised`].
    Supervised,
    /// Maps to [`TrustLevel::SemiAutonomous`].
    SemiAutonomous,
}

impl From<TrustLevelToml> for TrustLevel {
    fn from(t: TrustLevelToml) -> Self {
        match t {
            TrustLevelToml::Supervised => Self::Supervised,
            TrustLevelToml::SemiAutonomous => Self::SemiAutonomous,
        }
    }
}

/// Conditions of a rule; every present field must match.
#[derive(Debug, Deserialize, Default)]
pub struct MatchPredicate {
    /// Exact tool name.
    pub tool: Option<String>,
    /// Any of these tool names.
    pub tool_in: Option<Vec<String>>,
    /// `press_keys` chord is one of these.
    pub chord_in: Option<Vec<String>>,
    /// `type_text` payload or `use_control` text looks like a secret.
    pub text_matches_secret_pattern: Option<bool>,
    /// `canvas` code contains one of these.
    pub code_contains: Option<Vec<String>>,
    /// Foreground window class/app id is one of these.
    pub foreground_class_in: Option<Vec<String>>,
    /// Foreground window title contains one of these.
    pub foreground_title_matches: Option<Vec<String>>,
    /// The class and the title must both match, and an empty or missing title
    /// matches. Otherwise one is enough.
    pub foreground_needs_both: Option<bool>,
    /// Foreground window info is unavailable.
    pub foreground_unavailable: Option<bool>,
    /// Last observation text contains one of these.
    pub observation_text_matches: Option<Vec<String>>,
    /// Session rate exceeds a limit.
    pub session_rate_exceeds: Option<RateLimit>,
}

/// A session rate ceiling.
#[derive(Debug, Deserialize, Clone)]
pub struct RateLimit {
    /// `clicks_per_second` or `chars_per_second`.
    pub metric: String,
    /// The ceiling.
    pub limit: u32,
}

/// What a rule or default does.
#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum RuleAction {
    /// Run without asking.
    Auto,
    /// Ask the user first.
    Confirm,
    /// Refuse.
    Block,
}

impl PolicyFile {
    /// Loads and validates the policy bundled into the binary at compile
    /// time.
    ///
    /// # Errors
    /// Returns [`AgentError::PolicyFile`] if the bundled TOML is malformed
    /// or fails validation — this should only happen if the bundled file
    /// itself was edited incorrectly, and CI's fixture test catches it
    /// before release.
    pub fn load_bundled() -> Result<Self, AgentError> {
        let file = Self::parse(BUNDLED_POLICY)?;
        file.validate()?;
        Ok(file)
    }

    /// Parses arbitrary TOML text into a `PolicyFile` without validating.
    /// Exposed for the fuzz target and tests; production code should call
    /// [`PolicyFile::load_bundled`].
    ///
    /// # Errors
    /// Returns [`AgentError::PolicyFile`] on any TOML syntax or shape
    /// error — the engine fails closed rather than falling back to a
    /// permissive default.
    pub fn parse(text: &str) -> Result<Self, AgentError> {
        toml::from_str(text).map_err(|e| AgentError::PolicyFile(e.to_string()))
    }

    /// Structural checks beyond what serde enforces: unique rule ids,
    /// non-empty `id`/`reason`, and defaults covering all ten tool names.
    ///
    /// # Errors
    /// Returns [`AgentError::PolicyFile`] describing the first violation
    /// found.
    pub fn validate(&self) -> Result<(), AgentError> {
        let mut seen = HashSet::new();
        for rule in &self.rules {
            if rule.id.is_empty() {
                return Err(AgentError::PolicyFile("rule with empty id".into()));
            }
            if !seen.insert(rule.id.clone()) {
                return Err(AgentError::PolicyFile(format!(
                    "duplicate rule id: {}",
                    rule.id
                )));
            }
            if rule.reason.is_empty() {
                return Err(AgentError::PolicyFile(format!(
                    "rule {} has empty reason",
                    rule.id
                )));
            }
        }
        for tool in REQUIRED_TOOLS {
            if !self.defaults.contains_key(tool) {
                return Err(AgentError::PolicyFile(format!(
                    "defaults missing entry for {tool}"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_policy_parses_and_validates() {
        let file = PolicyFile::load_bundled().expect("bundled policy.toml must parse");
        assert_eq!(file.version, 1);
        assert_eq!(file.rules.len(), 12);
        assert!(file.rules.iter().any(|r| r.id == "block-chord-power"));
    }

    #[test]
    fn malformed_toml_fails_closed() {
        let bad = "version = \"not a number\"\n[defaults]\n";
        let err = PolicyFile::parse(bad);
        assert!(err.is_err());
    }

    #[test]
    fn rule_ids_are_unique() {
        let file = PolicyFile::load_bundled().unwrap();
        let mut ids: Vec<&str> = file.rules.iter().map(|r| r.id.as_str()).collect();
        ids.sort_unstable();
        let mut deduped = ids.clone();
        deduped.dedup();
        assert_eq!(ids.len(), deduped.len(), "duplicate rule ids");
    }
}
