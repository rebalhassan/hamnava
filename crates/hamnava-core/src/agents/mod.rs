//! Background workers: records, supervisor, approvals and reports.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use hamnava_agent::teamwork::{TaskItem, WorkerId, WorkerReport};
use hamnava_secrets::SecretStore;
use serde::{Deserialize, Serialize};

use crate::types::{ActionId, RiskLevel};
use crate::ConfirmDetails;

pub(crate) mod approvals;
pub(crate) mod reports;
pub(crate) mod store;
pub mod supervisor;
pub(crate) mod worker_run;

/// Opens a new connection to the database the agent ledger and worker
/// records live in, migrated to the latest schema. A seam so tests can use
/// a temporary database instead of the user's encrypted one.
pub type LedgerOpener = Arc<
    dyn Fn(
            Arc<dyn SecretStore>,
        )
            -> futures_util::future::BoxFuture<'static, Result<rusqlite::Connection, String>>
        + Send
        + Sync,
>;

/// One worker as the roster shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkerInfo {
    /// Its id, `w<N>`.
    pub id: WorkerId,
    /// The label on its tab.
    pub name: String,
    /// What it was asked to do.
    pub brief: String,
    /// Its current task list.
    pub tasks: Vec<TaskItem>,
    /// Where it is now.
    pub status: WorkerStatus,
    /// How its last run ended, for `list_agents`; the UI gets its own event.
    #[serde(skip)]
    pub finished: Option<Box<FinishedReport>>,
}

/// A worker's risky action, waiting for the user's decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerApproval {
    /// The id the decision must carry.
    pub action_id: ActionId,
    /// The worker asking.
    pub worker: WorkerId,
    /// The worker's name, shown on the card.
    pub name: String,
    /// What the action does, from the policy engine.
    pub summary: String,
    /// How risky the action is.
    pub risk: RiskLevel,
    /// The MCP server, tool and arguments, for an MCP call.
    pub details: Option<ConfirmDetails>,
}

/// How a worker's run ended, for the main agent and the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedReport {
    /// The worker.
    pub worker: WorkerId,
    /// Its name.
    pub name: String,
    /// Where it ended up.
    pub status: WorkerStatus,
    /// Its own report, if it made one.
    pub report: Option<WorkerReport>,
    /// Why it ended without one: a spent budget, a stop, a failure or a block.
    pub reason: Option<String>,
}

/// What the supervisor tells the session about its workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupervisorEvent {
    /// A worker started.
    Spawned(WorkerInfo),
    /// A worker's status changed.
    Status {
        /// The worker.
        id: WorkerId,
        /// Its new status.
        status: WorkerStatus,
    },
    /// A worker replaced its task list.
    Tasks {
        /// The worker.
        id: WorkerId,
        /// The whole new list.
        tasks: Vec<TaskItem>,
    },
    /// A worker waits for the user to approve an action.
    Approval(WorkerApproval),
    /// A worker's run ended.
    Ended(FinishedReport),
    /// The main agent read these workers' reports with `list_agents`.
    ReportsRead(Vec<WorkerId>),
}

/// Who asked for a spawn or a revival: the user's own turn, or a turn the
/// workers' reports started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnOrigin {
    /// A turn the user started.
    Attended,
    /// A turn started by workers' reports; spends the unattended budget.
    Unattended,
}

/// Why the supervisor refused a request. The texts are sentences the model
/// can act on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SupervisorError {
    /// Every worker slot is taken.
    #[error("Four workers are already running. Wait for one to finish or stop one.")]
    TooManyWorkers,
    /// Report turns started too many workers since the user last spoke.
    #[error(
        "No more workers can be started or revived until the user speaks again. Tell the user \
         what is waiting instead."
    )]
    UnattendedBudgetSpent,
    /// No such worker, or it was stopped and cannot be messaged.
    #[error(
        "There is no worker with that id that can take a message. Use list_agents to see them."
    )]
    UnknownWorker,
    /// The worker was revived as often as it may be.
    #[error("That worker was revived as often as it may be. Start a new worker instead.")]
    RevivalsSpent,
    /// The supervisor has shut down.
    #[error("Workers are not available right now.")]
    Closed,
    /// The worker's folders could not be given to it; the sentence says why.
    #[error("{0}")]
    Folders(String),
    /// Another agent of this session already wrote that path.
    #[error("{name} already wrote that file in this session. Ask it, or pick another name.")]
    WrittenByAnother {
        /// The worker that holds the path, or "The main agent".
        name: String,
    },
}

/// The guard a worker runs under: `base`, narrowed to `folders` when any
/// are named (relative ones are inside the first granted folder).
///
/// # Errors
/// The [`hamnava_tools::ToolsError`] of the first folder outside the
/// grant, denied, missing or not a folder.
pub(crate) fn worker_guard(
    base: &hamnava_tools::PathGuard,
    folders: &[String],
) -> Result<hamnava_tools::PathGuard, hamnava_tools::ToolsError> {
    let folders: Vec<std::path::PathBuf> = folders.iter().map(std::path::PathBuf::from).collect();
    base.narrowed(&folders)
}

/// Where a worker is in its life, as the UI and the database see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerStatus {
    /// Planning or running a step.
    Working,
    /// Waiting for the user to approve one of its actions.
    WaitingApproval,
    /// Reported that it needs input; a message revives it.
    Parked,
    /// Finished its job.
    Done,
    /// Could not go on (its own report, a spent budget, or credits).
    Blocked,
    /// Stopped by the user or the main agent.
    Stopped,
    /// Its task died without reporting.
    Failed,
}

impl WorkerStatus {
    /// The status as stored in the database and sent to the UI.
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::agents::WorkerStatus;
    /// assert_eq!(WorkerStatus::WaitingApproval.as_str(), "waiting_approval");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::WaitingApproval => "waiting_approval",
            Self::Parked => "parked",
            Self::Done => "done",
            Self::Blocked => "blocked",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
        }
    }

    /// Whether the worker is still running or waiting (it holds a slot).
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::agents::WorkerStatus;
    /// assert!(WorkerStatus::Working.is_live());
    /// assert!(!WorkerStatus::Parked.is_live());
    /// ```
    #[must_use]
    pub const fn is_live(self) -> bool {
        matches!(self, Self::Working | Self::WaitingApproval)
    }
}

impl fmt::Display for WorkerStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A stored status text that is not a [`WorkerStatus`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown worker status `{0}`")]
pub struct UnknownWorkerStatus(pub String);

impl FromStr for WorkerStatus {
    type Err = UnknownWorkerStatus;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(match text {
            "working" => Self::Working,
            "waiting_approval" => Self::WaitingApproval,
            "parked" => Self::Parked,
            "done" => Self::Done,
            "blocked" => Self::Blocked,
            "stopped" => Self::Stopped,
            "failed" => Self::Failed,
            other => return Err(UnknownWorkerStatus(other.to_owned())),
        })
    }
}

/// One worker as recorded in `agent_workers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkerRecord {
    /// The worker's own agent run id (its ledger rows use it).
    pub run_id: String,
    /// The main agent run that spawned it.
    pub parent_run_id: String,
    /// The label on its tab.
    pub name: String,
    /// What it was asked to do.
    pub brief: String,
    /// Where it is now.
    pub status: WorkerStatus,
    /// Its final report, once it made one.
    pub report: Option<WorkerReport>,
    /// Unix milliseconds when it was spawned.
    pub created_at: i64,
    /// Unix milliseconds when it last ended.
    pub ended_at: Option<i64>,
}

/// The most recent workers, newest first, for the History view: who they
/// were, what they were asked and what they reported. No transcripts.
///
/// # Errors
/// [`hamnava_agent::AgentError::Storage`] when the database read fails.
///
/// # Examples
///
/// ```ignore
/// // Needs the migrated memory database.
/// let past = hamnava_core::agents::worker_history(&conn, 50)?;
/// ```
pub fn worker_history(
    conn: &rusqlite::Connection,
    limit: u32,
) -> Result<Vec<WorkerRecord>, hamnava_agent::AgentError> {
    store::list_workers(conn, limit)
}
