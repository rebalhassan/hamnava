//! Teamwork types shared by the main agent and its background workers.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::AgentError;

/// Longest worker name, in characters.
pub const MAX_WORKER_NAME: usize = 40;
/// Longest worker brief, in characters.
pub const MAX_BRIEF: usize = 4000;
/// Most items in a worker's task list.
pub const MAX_TASKS: usize = 12;
/// Longest task item, in characters.
pub const MAX_TASK_TEXT: usize = 120;
/// Longest message to a worker, in characters.
pub const MAX_MESSAGE: usize = 2000;
/// Longest report summary, in characters.
pub const MAX_SUMMARY: usize = 2000;
/// Most artifacts a report may name.
pub const MAX_ARTIFACTS: usize = 20;
/// Most open points a report may list.
pub const MAX_OPEN_POINTS: usize = 8;
/// Longest open point (and artifact name), in characters.
pub const MAX_OPEN_POINT: usize = 300;

/// A worker's id, shown to models and the UI as `w<N>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorkerId(pub u32);

impl fmt::Display for WorkerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "w{}", self.0)
    }
}

impl FromStr for WorkerId {
    type Err = AgentError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.strip_prefix('w')
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse().ok())
            .map(Self)
            .ok_or_else(|| {
                AgentError::InvalidToolCall(format!("{text:?} is not a worker id like \"w3\""))
            })
    }
}

impl Serialize for WorkerId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for WorkerId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// One line of a worker's task list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    /// What the task is.
    pub text: String,
    /// Whether the worker has finished it.
    #[serde(default)]
    pub done: bool,
}

/// How a worker's job ended, in its own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportStatus {
    /// The job is finished.
    Done,
    /// The worker cannot go on.
    Blocked,
    /// The worker needs an answer before it can go on.
    NeedsInput,
}

/// What a worker hands back when its job ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReport {
    /// How the job ended.
    pub status: ReportStatus,
    /// What was done or what is missing.
    pub summary: String,
    /// Names of things the worker made (files, drafts, records).
    #[serde(default)]
    pub artifacts: Vec<String>,
    /// Questions or loose ends for the main agent.
    #[serde(default)]
    pub open_points: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_worker_id_serialises_as_w_and_its_number() {
        assert_eq!(serde_json::to_value(WorkerId(3)).unwrap(), json!("w3"));
        assert_eq!(
            serde_json::from_value::<WorkerId>(json!("w12")).unwrap(),
            WorkerId(12)
        );
        for bad in ["12", "w", "wx", "w-1"] {
            assert!(
                serde_json::from_value::<WorkerId>(json!(bad)).is_err(),
                "{bad} must not parse"
            );
        }
    }

    #[test]
    fn report_status_is_snake_case() {
        assert_eq!(
            serde_json::to_value(ReportStatus::NeedsInput).unwrap(),
            json!("needs_input")
        );
    }
}
