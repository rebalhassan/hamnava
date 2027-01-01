//! Deterministic policy engine: `rules` parses `policy.toml`, `evaluate`
//! classifies each tool call against it.
pub mod evaluate;
pub mod rules;

pub use evaluate::{evaluate, DefaultPolicyEngine, PolicyEngine};

use hamnava_platform::ForegroundWindowInfo;
use serde::{Deserialize, Serialize};

use crate::tool::ToolCall;

/// Everything the policy engine needs to classify a call, gathered fresh
/// by the agent loop before every `evaluate()` call. Contains no I/O
/// itself.
// Each flag is an independent fact about this call that rules match on.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct PolicyContext {
    /// Foreground window info, or `None` if C6 is unavailable (FR-59).
    pub foreground: Option<ForegroundWindowInfo>,
    /// Trusted native sensitive-input hints or OS window text, never model output.
    pub last_observation_text: Option<String>,
    /// Supervised vs. semi-autonomous trust level for this session.
    pub trust_level: TrustLevel,
    /// Clicks issued by this agent run in the last rolling second.
    pub session_clicks_last_second: u32,
    /// Characters typed by this agent run in the last rolling second.
    pub session_chars_typed_last_second: u32,
    /// True when pointer tracking (C2) is unavailable on this platform —
    /// drives the §9.4 downgrade independently of any single rule.
    pub pointer_tracking_available: bool,
    /// Explicit user auto approval for the current registered MCP call only.
    pub mcp_auto_approved: bool,
    /// Explicit user pre-approval of the current built-in call only.
    pub builtin_auto_approved: bool,
    /// The user chose Ask for the current built-in call: never run it unconfirmed.
    pub builtin_ask_required: bool,
    /// The file a writing call targets already exists (driver-supplied).
    pub target_exists: bool,
    /// This run created that file (driver-supplied).
    pub created_by_this_run: bool,
    /// The run has seen the web address this call opens; the agent loop
    /// sets it from its own record just before classifying.
    pub url_known: bool,
}

/// Built-in tools the user may set to Always allow, Ask or Never. `done`
/// and `ask_user` are left out: the loop cannot finish or ask without them.
pub const PREAPPROVABLE_TOOLS: [&str; 32] = [
    "observe",
    "move_pointer",
    "click",
    "scroll",
    "type_text",
    "press_keys",
    "open_application",
    "wait",
    "drag",
    "click_on",
    "list_windows",
    "focus_window",
    "open_url",
    "read_clipboard",
    "write_clipboard",
    "remember",
    "recall",
    "draw",
    "canvas",
    "open_canvas",
    "canvas_assets",
    "list_dir",
    "read_file",
    "find_files",
    "read_document",
    "web_search",
    "fetch_url",
    "find_control",
    "show_part",
    "use_control",
    "wait_for",
    "system_command",
];

/// How much autonomy the user has granted this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustLevel {
    /// Every state-changing call needs confirmation.
    Supervised,
    /// Low-risk calls may run without confirmation.
    SemiAutonomous,
}

/// Risk shown on a confirm card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    /// Reversible, low impact.
    Low,
    /// Meaningful but recoverable.
    Medium,
    /// Hard to undo or sensitive.
    High,
}

/// Coarse classification, used for ledger rows and the proptest invariant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolicyClass {
    /// Runs without asking.
    Auto,
    /// Needs user confirmation.
    Confirm,
    /// Refused outright.
    Blocked,
}

/// The engine's verdict for one `ToolCall`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Run without asking.
    Auto,
    /// Ask the user first.
    Confirm {
        /// One-line description shown on the confirm card.
        summary: String,
        /// Risk shown on the confirm card.
        risk: RiskLevel,
        /// Id of the rule that fired, or `None` for defaults and the
        /// §9.4 downgrade.
        rule_id: Option<String>,
    },
    /// Refuse the call.
    Blocked {
        /// Why the call was refused.
        reason: String,
        /// Id of the rule that fired, or `None` for the no-default case.
        rule_id: Option<String>,
    },
}

impl PolicyDecision {
    /// The coarse [`PolicyClass`] of this decision.
    #[must_use]
    pub const fn class(&self) -> PolicyClass {
        match self {
            Self::Auto => PolicyClass::Auto,
            Self::Confirm { .. } => PolicyClass::Confirm,
            Self::Blocked { .. } => PolicyClass::Blocked,
        }
    }
}

/// Agent sub-machine states. These feed `hamnava-core`'s `transition()` match arms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    /// Asking the model for the next tool call.
    Planning,
    /// Capturing the screen.
    Observing,
    /// Waiting on a confirm card.
    AwaitingConfirm,
    /// A question is waiting for a user answer.
    AwaitingAnswer,
    /// Injecting input.
    Executing,
    /// Paused by the interrupt monitor.
    Paused,
    /// Run finished.
    Done,
}

/// One append-only ledger row (SEC-33). Serialized to canonical JSON for
/// hashing by the ledger writer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LedgerEntry {
    /// Step index within the run.
    pub step: u32,
    /// The call that was classified.
    pub tool_call: ToolCall,
    /// Policy class assigned to the call.
    pub class: PolicyClass,
    /// Id of the policy rule that decided the call, `None` for defaults
    /// and the §9.4 downgrade (SEC-33 traceability).
    pub rule_id: Option<String>,
    /// Outcome text once the call finished.
    pub outcome: Option<String>,
    /// Hash of the previous entry (all zeros for the first).
    #[serde(with = "hash_hex")]
    pub prev_hash: [u8; 32],
    /// Hash of this entry.
    #[serde(with = "hash_hex")]
    pub hash: [u8; 32],
    /// Unix timestamp in milliseconds.
    pub timestamp_ms: u64,
}

mod hash_hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let s = String::deserialize(d)?;
        let v = hex::decode(&s).map_err(serde::de::Error::custom)?;
        v.try_into()
            .map_err(|_| serde::de::Error::custom("expected 32 bytes"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_context_constructs_with_no_foreground_info() {
        let ctx = PolicyContext {
            foreground: None,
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
        };
        assert_eq!(ctx.trust_level, TrustLevel::Supervised);
    }

    #[test]
    fn policy_decision_confirm_carries_summary_and_risk() {
        let d = PolicyDecision::Confirm {
            summary: "click Save".into(),
            risk: RiskLevel::Low,
            rule_id: None,
        };
        match d {
            PolicyDecision::Confirm { summary, risk, .. } => {
                assert_eq!(summary, "click Save");
                assert_eq!(risk, RiskLevel::Low);
            }
            _ => panic!("expected Confirm"),
        }
    }

    #[test]
    fn ledger_entry_round_trips_through_json_with_hex_hashes() {
        let entry = LedgerEntry {
            step: 1,
            tool_call: crate::tool::ToolCall::Observe,
            class: PolicyClass::Auto,
            rule_id: None,
            outcome: None,
            prev_hash: [0u8; 32],
            hash: [7u8; 32],
            timestamp_ms: 42,
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains(&"07".repeat(32)));
        let back: LedgerEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back.hash, [7u8; 32]);
        assert_eq!(back.class, PolicyClass::Auto);
    }
}
