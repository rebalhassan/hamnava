//! The supervisor: owns every background worker and its lifecycle.
//!
//! One task owns every worker: their join handles, inboxes and cancel
//! switches. The session talks to it through a [`SupervisorHandle`] and
//! hears from it on an event channel. Every status change is written to
//! `agent_workers` and emitted as one [`SupervisorEvent`].

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hamnava_agent::teamwork::{ReportStatus, TaskItem, WorkerId, WorkerReport, MAX_SUMMARY};
use hamnava_agent::{AgentLoopLimits, KnownUrls};
use hamnava_llm::Provider;
use hamnava_secrets::SecretStore;
use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

use super::worker_run::{
    drive_worker, Ending, WorkerEnd, WorkerInput, WorkerMsg, WorkerRun, WorkerSetup,
};
use super::{
    store, FinishedReport, LedgerOpener, SpawnOrigin, SupervisorError, SupervisorEvent,
    WorkerApproval, WorkerInfo, WorkerRecord, WorkerStatus,
};
use crate::config::AgentsConfig;
use crate::types::ActionId;

/// How long shutdown waits for workers to wind down before aborting them.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(1500);

/// What the supervisor needs; the same values the session actor holds.
pub struct SupervisorDeps {
    /// Opens a connection to the ledger database.
    pub ledger_opener: LedgerOpener,
    /// Secrets for MCP environments and the memory key.
    pub secrets: Arc<dyn SecretStore>,
    /// The MCP servers workers may use.
    pub mcp_config: crate::McpConfig,
    /// Where an "always allow" for an MCP tool is saved.
    pub config_persistence: Option<crate::agent_tools::mcp::ConfigPersistence>,
    /// Whether workers may read memory.
    pub memory_enabled: bool,
    /// Worker limits.
    pub config: AgentsConfig,
    /// Granted folders, used when there is no saved config to reread.
    pub files: crate::FilesConfig,
    /// What workers' file, document and web tools are built from.
    pub tools: crate::agent_tools::toolbox::ToolDeps,
    /// Whether credits were on at start, used when there is no saved
    /// config to reread.
    pub credits: bool,
}

type Reply<T> = oneshot::Sender<Result<T, SupervisorError>>;

enum Request {
    Spawn {
        parent_run_id: String,
        origin: SpawnOrigin,
        provider: Arc<dyn Provider>,
        name: String,
        brief: String,
        tasks: Vec<String>,
        folders: Vec<String>,
        known_urls: KnownUrls,
        reply: Reply<WorkerId>,
    },
    ClaimWrite {
        worker: Option<WorkerId>,
        path: PathBuf,
        reply: Reply<()>,
    },
    Message {
        id: WorkerId,
        origin: SpawnOrigin,
        provider: Arc<dyn Provider>,
        text: String,
        known_urls: KnownUrls,
        reply: Reply<()>,
    },
    Stop {
        id: WorkerId,
        reply: Reply<()>,
    },
    StopAll {
        reply: Reply<()>,
    },
    Dismiss {
        id: WorkerId,
        reply: Reply<()>,
    },
    Roster {
        reply: Reply<Vec<WorkerInfo>>,
    },
    Decide {
        action_id: ActionId,
        approved: bool,
        always_allow: bool,
        reply: Reply<()>,
    },
    BlockAll {
        reason: String,
        reply: Reply<()>,
    },
    NoteUserTurn {
        reply: Reply<()>,
    },
    Shutdown {
        reply: Reply<()>,
    },
}

/// The session's way to reach the supervisor. Cheap to clone.
#[derive(Clone)]
pub struct SupervisorHandle {
    requests: mpsc::Sender<Request>,
}

/// A way to reach the supervisor that never keeps it running: what a run's
/// file tools hold to claim the files they write.
#[derive(Clone)]
pub struct SupervisorLink {
    requests: mpsc::WeakSender<Request>,
}

impl SupervisorLink {
    /// [`SupervisorHandle::claim_write`], while the supervisor still runs.
    ///
    /// # Errors
    /// As [`SupervisorHandle::claim_write`]; [`SupervisorError::Closed`]
    /// once it has stopped.
    pub async fn claim_write(
        &self,
        worker: Option<WorkerId>,
        path: PathBuf,
    ) -> Result<(), SupervisorError> {
        let requests = self.requests.upgrade().ok_or(SupervisorError::Closed)?;
        SupervisorHandle { requests }
            .claim_write(worker, path)
            .await
    }
}

impl SupervisorHandle {
    /// A [`SupervisorLink`] to this supervisor.
    #[must_use]
    pub fn link(&self) -> SupervisorLink {
        SupervisorLink {
            requests: self.requests.downgrade(),
        }
    }

    async fn ask<T>(&self, make: impl FnOnce(Reply<T>) -> Request) -> Result<T, SupervisorError> {
        let (reply, answer) = oneshot::channel();
        self.requests
            .send(make(reply))
            .await
            .map_err(|_| SupervisorError::Closed)?;
        answer.await.map_err(|_| SupervisorError::Closed)?
    }

    /// Starts a worker on `brief` with `provider`, which it keeps for life.
    /// Its file tools are confined to `folders` inside the grant, or to the
    /// whole grant when `folders` is empty. It may open `known_urls` without
    /// asking; any other address in `brief` or `tasks` asks.
    ///
    /// # Errors
    /// [`SupervisorError::TooManyWorkers`] when every slot is taken,
    /// [`SupervisorError::UnattendedBudgetSpent`] for an unattended spawn
    /// past the budget, [`SupervisorError::Folders`] for a folder outside
    /// the grant, [`SupervisorError::Closed`] after shutdown.
    #[allow(clippy::too_many_arguments)] // One request's fields; a struct would only rename them.
    pub async fn spawn(
        &self,
        parent_run_id: String,
        origin: SpawnOrigin,
        provider: Arc<dyn Provider>,
        name: String,
        brief: String,
        tasks: Vec<String>,
        folders: Vec<String>,
        known_urls: KnownUrls,
    ) -> Result<WorkerId, SupervisorError> {
        self.ask(|reply| Request::Spawn {
            parent_run_id,
            origin,
            provider,
            name,
            brief,
            tasks,
            folders,
            known_urls,
            reply,
        })
        .await
    }

    /// Records that `worker` (`None` for the main agent) writes `path`, so
    /// no other agent of this session overwrites it. Claims are freed when
    /// the worker ends.
    ///
    /// # Errors
    /// [`SupervisorError::WrittenByAnother`] naming the holder when another
    /// agent claimed `path`, [`SupervisorError::Closed`] after shutdown.
    pub async fn claim_write(
        &self,
        worker: Option<WorkerId>,
        path: PathBuf,
    ) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::ClaimWrite {
            worker,
            path,
            reply,
        })
        .await
    }

    /// Sends a worker a message: queued for a running worker, a revival for
    /// a parked, done or blocked one. A revived worker goes on with
    /// `provider`, the model the session uses now. The worker may then open
    /// `known_urls` without asking; any other address in `text` asks.
    ///
    /// # Errors
    /// [`SupervisorError::UnknownWorker`] for a missing, stopped or failed
    /// worker, [`SupervisorError::RevivalsSpent`],
    /// [`SupervisorError::UnattendedBudgetSpent`] or
    /// [`SupervisorError::TooManyWorkers`] when it may not be revived,
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn message(
        &self,
        id: WorkerId,
        origin: SpawnOrigin,
        provider: Arc<dyn Provider>,
        text: String,
        known_urls: KnownUrls,
    ) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::Message {
            id,
            origin,
            provider,
            text,
            known_urls,
            reply,
        })
        .await
    }

    /// Stops one worker.
    ///
    /// # Errors
    /// [`SupervisorError::UnknownWorker`] for a missing worker,
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn stop(&self, id: WorkerId) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::Stop { id, reply }).await
    }

    /// Stops every running worker.
    ///
    /// # Errors
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn stop_all(&self) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::StopAll { reply }).await
    }

    /// Stops a worker if it runs and takes it off the roster.
    ///
    /// # Errors
    /// [`SupervisorError::UnknownWorker`] for a missing worker,
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn dismiss(&self, id: WorkerId) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::Dismiss { id, reply }).await
    }

    /// Every worker on the roster, oldest first, with finished ones' reports.
    /// Those reports count as read: the session starts no turn for them.
    ///
    /// # Errors
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn roster(&self) -> Result<Vec<WorkerInfo>, SupervisorError> {
        self.ask(|reply| Request::Roster { reply }).await
    }

    /// Passes the user's decision to the worker whose approval carries
    /// `action_id`; a decision for no such approval is ignored.
    ///
    /// # Errors
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn decide(
        &self,
        action_id: ActionId,
        approved: bool,
        always_allow: bool,
    ) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::Decide {
            action_id,
            approved,
            always_allow,
            reply,
        })
        .await
    }

    /// Lets every running worker finish its current step, then ends it as
    /// blocked with `reason`.
    ///
    /// # Errors
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn block_all(&self, reason: String) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::BlockAll { reason, reply }).await
    }

    /// The user started a turn: the unattended budget is full again.
    ///
    /// # Errors
    /// [`SupervisorError::Closed`] after shutdown.
    pub async fn note_user_turn(&self) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::NoteUserTurn { reply }).await
    }

    /// Stops every worker, completes their ledger rows and ends the
    /// supervisor task; await its join handle afterwards.
    ///
    /// # Errors
    /// [`SupervisorError::Closed`] if it already shut down.
    pub async fn shutdown(&self) -> Result<(), SupervisorError> {
        self.ask(|reply| Request::Shutdown { reply }).await
    }
}

/// Starts the supervisor task. Returns its handle, its event stream and its
/// join handle, which the caller keeps and awaits after
/// [`SupervisorHandle::shutdown`].
#[must_use]
pub fn start(
    deps: SupervisorDeps,
) -> (
    SupervisorHandle,
    mpsc::UnboundedReceiver<SupervisorEvent>,
    tokio::task::JoinHandle<()>,
) {
    let (requests_tx, requests) = mpsc::channel(32);
    let (events, events_rx) = mpsc::unbounded_channel();
    let (msgs_tx, msgs) = mpsc::channel(64);
    let supervisor = Supervisor {
        link: SupervisorLink {
            requests: requests_tx.downgrade(),
        },
        unattended_left: deps.config.unattended_spawn_budget,
        deps,
        requests,
        events,
        msgs_tx,
        msgs,
        tasks: JoinSet::new(),
        by_task: HashMap::new(),
        workers: BTreeMap::new(),
        next_id: 1,
        store: None,
        claims: HashMap::new(),
    };
    let join = tokio::spawn(supervisor.run());
    (
        SupervisorHandle {
            requests: requests_tx,
        },
        events_rx,
        join,
    )
}

struct Worker {
    info: WorkerInfo,
    run_id: String,
    revivals: u32,
    /// Set while its task runs.
    inbox: Option<mpsc::UnboundedSender<WorkerInput>>,
    cancel: Option<watch::Sender<bool>>,
    /// Kept after a parked, done or blocked end so a message can revive it.
    idle: Option<WorkerRun>,
    /// The approval it is waiting on.
    approval: Option<ActionId>,
    /// Taken off the roster; removed once its task ends.
    dismissed: bool,
}

struct Supervisor {
    /// Handed to workers' file tools for claims.
    link: SupervisorLink,
    deps: SupervisorDeps,
    requests: mpsc::Receiver<Request>,
    events: mpsc::UnboundedSender<SupervisorEvent>,
    msgs_tx: mpsc::Sender<(WorkerId, WorkerMsg)>,
    msgs: mpsc::Receiver<(WorkerId, WorkerMsg)>,
    tasks: JoinSet<WorkerEnd>,
    by_task: HashMap<tokio::task::Id, WorkerId>,
    workers: BTreeMap<WorkerId, Worker>,
    next_id: u32,
    unattended_left: u32,
    store: Option<Connection>,
    /// Who wrote each path this session: a worker, or `None` for the main
    /// agent. Keys go through [`claim_key`].
    claims: HashMap<PathBuf, Option<WorkerId>>,
}

/// What a spawn asks a worker to do.
struct Assignment {
    name: String,
    brief: String,
    tasks: Vec<String>,
    /// The addresses in it the main agent vouched for.
    known_urls: KnownUrls,
}

/// `path` as a claim key: Windows paths compare without case.
fn claim_key(path: PathBuf) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path
    }
}

fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

const fn status_for(report: ReportStatus) -> WorkerStatus {
    match report {
        ReportStatus::Done => WorkerStatus::Done,
        ReportStatus::Blocked => WorkerStatus::Blocked,
        ReportStatus::NeedsInput => WorkerStatus::Parked,
    }
}

impl Supervisor {
    async fn run(mut self) {
        loop {
            tokio::select! {
                request = self.requests.recv() => match request {
                    Some(Request::Shutdown { reply }) => {
                        self.shutdown().await;
                        let _ = reply.send(Ok(()));
                        break;
                    }
                    Some(request) => self.handle(request).await,
                    None => {
                        self.shutdown().await;
                        break;
                    }
                },
                Some((id, msg)) = self.msgs.recv() => self.on_msg(id, msg).await,
                Some(joined) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    self.on_end(joined).await;
                }
            }
        }
    }

    /// Sends an event. Unbounded so the supervisor never waits on the
    /// session, which may itself be waiting on the supervisor.
    fn emit(&self, event: SupervisorEvent) {
        // The session may be gone during shutdown; that is not an error.
        let _ = self.events.send(event);
    }

    /// The supervisor's own connection for worker records, opened on first use.
    async fn store(&mut self) -> Option<&Connection> {
        if self.store.is_none() {
            match (self.deps.ledger_opener)(Arc::clone(&self.deps.secrets)).await {
                Ok(conn) => self.store = Some(conn),
                Err(error) => {
                    tracing::warn!(%error, "worker records could not be opened");
                    return None;
                }
            }
        }
        self.store.as_ref()
    }

    async fn record_status(
        &mut self,
        run_id: &str,
        status: WorkerStatus,
        report: Option<&WorkerReport>,
        ended: bool,
    ) {
        let ended_at = ended.then(now_ms);
        if let Some(conn) = self.store().await {
            if let Err(error) = store::set_status(conn, run_id, status, report, ended_at) {
                tracing::warn!(%error, "worker status could not be recorded");
            }
        }
    }

    fn live_count(&self) -> usize {
        self.workers
            .values()
            .filter(|w| !w.dismissed && w.info.status.is_live())
            .count()
    }

    const fn limits(&self) -> AgentLoopLimits {
        AgentLoopLimits {
            max_steps: self.deps.config.worker_max_steps,
            max_wall_seconds: self.deps.config.worker_max_seconds,
            max_consecutive_failures: self.deps.config.worker_max_consecutive_failures,
            max_ask_user_calls: 0,
        }
    }

    fn start_task(&mut self, id: WorkerId, run: WorkerRun) {
        let (inbox_tx, inbox) = mpsc::unbounded_channel();
        let (cancel_tx, cancel) = watch::channel(false);
        let handle = self
            .tasks
            .spawn(drive_worker(run, self.msgs_tx.clone(), inbox, cancel));
        self.by_task.insert(handle.id(), id);
        if let Some(worker) = self.workers.get_mut(&id) {
            worker.inbox = Some(inbox_tx);
            worker.cancel = Some(cancel_tx);
            worker.info.status = WorkerStatus::Working;
        }
    }

    async fn handle(&mut self, request: Request) {
        match request {
            Request::Spawn {
                parent_run_id,
                origin,
                provider,
                name,
                brief,
                tasks,
                folders,
                known_urls,
                reply,
            } => {
                let result = self
                    .spawn(
                        parent_run_id,
                        origin,
                        provider,
                        Assignment {
                            name,
                            brief,
                            tasks,
                            known_urls,
                        },
                        &folders,
                    )
                    .await;
                let _ = reply.send(result);
            }
            Request::ClaimWrite {
                worker,
                path,
                reply,
            } => {
                let _ = reply.send(self.claim_write(worker, path));
            }
            Request::Message {
                id,
                origin,
                provider,
                text,
                known_urls,
                reply,
            } => {
                let result = self.message(id, origin, provider, text, known_urls).await;
                let _ = reply.send(result);
            }
            Request::Stop { id, reply } => {
                let result = self.stop(id).await;
                let _ = reply.send(result);
            }
            Request::StopAll { reply } => {
                self.stop_all().await;
                let _ = reply.send(Ok(()));
            }
            Request::Dismiss { id, reply } => {
                let result = self.dismiss(id);
                let _ = reply.send(result);
            }
            Request::Roster { reply } => self.hand_over_roster(reply),
            Request::Decide {
                action_id,
                approved,
                always_allow,
                reply,
            } => {
                let waiting = self
                    .workers
                    .values_mut()
                    .find(|w| w.approval == Some(action_id));
                if let Some(worker) = waiting {
                    worker.approval = None;
                    if let Some(inbox) = &worker.inbox {
                        let _ = inbox.send(WorkerInput::Decision {
                            action_id,
                            approved,
                            always_allow,
                        });
                    }
                }
                let _ = reply.send(Ok(()));
            }
            Request::BlockAll { reason, reply } => {
                for worker in self.workers.values() {
                    if let Some(inbox) = &worker.inbox {
                        let _ = inbox.send(WorkerInput::Block(reason.clone()));
                    }
                }
                let _ = reply.send(Ok(()));
            }
            Request::NoteUserTurn { reply } => {
                self.unattended_left = self.deps.config.unattended_spawn_budget;
                let _ = reply.send(Ok(()));
            }
            Request::Shutdown { reply } => {
                // Handled in `run`, which also ends the loop.
                let _ = reply.send(Ok(()));
            }
        }
    }

    /// Answers a roster request; the reports it carries now count as read.
    fn hand_over_roster(&self, reply: Reply<Vec<WorkerInfo>>) {
        let roster: Vec<WorkerInfo> = self
            .workers
            .values()
            .filter(|w| !w.dismissed)
            .map(|w| w.info.clone())
            .collect();
        let read: Vec<WorkerId> = roster
            .iter()
            .filter(|w| w.finished.is_some())
            .map(|w| w.id)
            .collect();
        if reply.send(Ok(roster)).is_ok() && !read.is_empty() {
            self.emit(SupervisorEvent::ReportsRead(read));
        }
    }

    fn spend_unattended(&mut self, origin: SpawnOrigin) -> Result<(), SupervisorError> {
        if origin == SpawnOrigin::Unattended {
            if self.unattended_left == 0 {
                return Err(SupervisorError::UnattendedBudgetSpent);
            }
            self.unattended_left -= 1;
        }
        Ok(())
    }

    async fn stop_all(&mut self) {
        let ids: Vec<WorkerId> = self.workers.keys().copied().collect();
        for id in ids {
            if self
                .workers
                .get(&id)
                .is_some_and(|w| w.info.status.is_live())
            {
                let _ = self.stop(id).await;
            }
        }
    }

    fn claim_write(
        &mut self,
        worker: Option<WorkerId>,
        path: PathBuf,
    ) -> Result<(), SupervisorError> {
        let holder = *self.claims.entry(claim_key(path)).or_insert(worker);
        if holder == worker {
            return Ok(());
        }
        let name = holder
            .and_then(|id| self.workers.get(&id))
            .map_or_else(|| "The main agent".to_owned(), |w| w.info.name.clone());
        Err(SupervisorError::WrittenByAnother { name })
    }

    async fn spawn(
        &mut self,
        parent_run_id: String,
        origin: SpawnOrigin,
        provider: Arc<dyn Provider>,
        Assignment {
            name,
            brief,
            tasks,
            known_urls,
        }: Assignment,
        folders: &[String],
    ) -> Result<WorkerId, SupervisorError> {
        let max = usize::try_from(self.deps.config.max_workers).unwrap_or(usize::MAX);
        if self.live_count() >= max {
            return Err(SupervisorError::TooManyWorkers);
        }
        if origin == SpawnOrigin::Unattended && self.unattended_left == 0 {
            return Err(SupervisorError::UnattendedBudgetSpent);
        }
        let settings = crate::agent_tools::toolbox::ToolSettings {
            files: self.deps.files.clone(),
            search: crate::SearchConfig::default(),
            credits: self.deps.credits,
        }
        .reread(self.deps.config_persistence.as_ref())
        .await;
        let guard = crate::config::effective_guard(&settings.files)
            .and_then(|base| super::worker_guard(&base, folders))
            .map_err(|error| SupervisorError::Folders(error.to_string()))?;
        self.spend_unattended(origin)?;
        let id = WorkerId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        let run_id = uuid::Uuid::new_v4().to_string();
        let mut goal = brief.clone();
        if !tasks.is_empty() {
            goal.push_str("\n\nTasks:");
            for task in &tasks {
                goal.push_str("\n- ");
                goal.push_str(task);
            }
        }
        let info = WorkerInfo {
            id,
            name: name.clone(),
            brief: brief.clone(),
            tasks: tasks
                .into_iter()
                .map(|text| TaskItem { text, done: false })
                .collect(),
            status: WorkerStatus::Working,
            finished: None,
        };
        let record = WorkerRecord {
            run_id: run_id.clone(),
            parent_run_id,
            name,
            brief,
            status: WorkerStatus::Working,
            report: None,
            created_at: now_ms(),
            ended_at: None,
        };
        if let Some(conn) = self.store().await {
            if let Err(error) = store::insert_worker(conn, &record) {
                tracing::warn!(%error, "worker record could not be stored");
            }
        }
        let setup = WorkerSetup {
            id,
            run_id: run_id.clone(),
            goal,
            known_urls,
            provider,
            ledger_opener: Arc::clone(&self.deps.ledger_opener),
            secrets: Arc::clone(&self.deps.secrets),
            mcp_config: self.deps.mcp_config.clone(),
            config_persistence: self.deps.config_persistence.clone(),
            memory_enabled: self.deps.memory_enabled,
            limits: self.limits(),
            tools: self
                .deps
                .tools
                .toolbox(&settings, guard, Some(self.link.clone()), Some(id))
                .await,
        };
        self.workers.insert(
            id,
            Worker {
                info: info.clone(),
                run_id,
                revivals: 0,
                inbox: None,
                cancel: None,
                idle: None,
                approval: None,
                dismissed: false,
            },
        );
        self.start_task(id, WorkerRun { setup, agent: None });
        self.emit(SupervisorEvent::Spawned(info));
        Ok(id)
    }

    async fn message(
        &mut self,
        id: WorkerId,
        origin: SpawnOrigin,
        provider: Arc<dyn Provider>,
        text: String,
        known_urls: KnownUrls,
    ) -> Result<(), SupervisorError> {
        let max_revivals = self.deps.config.max_revivals;
        let limits = self.limits();
        let budget_spent = origin == SpawnOrigin::Unattended && self.unattended_left == 0;
        let max = usize::try_from(self.deps.config.max_workers).unwrap_or(usize::MAX);
        let at_limit = self.live_count() >= max;
        let worker = self
            .workers
            .get_mut(&id)
            .filter(|w| !w.dismissed)
            .ok_or(SupervisorError::UnknownWorker)?;
        let run_id = worker.run_id.clone();
        match worker.info.status {
            WorkerStatus::Working | WorkerStatus::WaitingApproval => {
                if let Some(inbox) = &worker.inbox {
                    let _ = inbox.send(WorkerInput::Message {
                        text: text.clone(),
                        known_urls,
                    });
                }
            }
            WorkerStatus::Parked | WorkerStatus::Done | WorkerStatus::Blocked => {
                if worker.revivals >= max_revivals {
                    return Err(SupervisorError::RevivalsSpent);
                }
                if budget_spent {
                    return Err(SupervisorError::UnattendedBudgetSpent);
                }
                if at_limit {
                    return Err(SupervisorError::TooManyWorkers);
                }
                let mut run = worker.idle.take().ok_or(SupervisorError::UnknownWorker)?;
                // It goes on with the model the session uses now, never with
                // one the user has since switched away from.
                run.setup.provider = provider;
                worker.revivals += 1;
                worker.info.finished = None;
                if let Some(agent) = run.agent.as_mut() {
                    agent.revive(limits);
                    agent.known_urls().learn_all(&known_urls);
                    agent.push_message("main agent", &text);
                } else {
                    use std::fmt::Write as _;
                    run.setup.known_urls.learn_all(&known_urls);
                    let _ = write!(run.setup.goal, "\n\nMessage from the main agent: {text}");
                }
                self.spend_unattended(origin)?;
                self.start_task(id, run);
                self.record_status(&run_id, WorkerStatus::Working, None, false)
                    .await;
                self.emit(SupervisorEvent::Status {
                    id,
                    status: WorkerStatus::Working,
                });
            }
            WorkerStatus::Stopped | WorkerStatus::Failed => {
                return Err(SupervisorError::UnknownWorker)
            }
        }
        if let Some(conn) = self.store().await {
            if let Err(error) = store::append_message(conn, &run_id, &text, now_ms()) {
                tracing::warn!(%error, "worker message could not be stored");
            }
        }
        Ok(())
    }

    async fn stop(&mut self, id: WorkerId) -> Result<(), SupervisorError> {
        let worker = self
            .workers
            .get_mut(&id)
            .ok_or(SupervisorError::UnknownWorker)?;
        if let Some(cancel) = &worker.cancel {
            // Its end arrives through the join set and is recorded there.
            let _ = cancel.send(true);
            return Ok(());
        }
        if matches!(
            worker.info.status,
            WorkerStatus::Parked | WorkerStatus::Done | WorkerStatus::Blocked
        ) {
            worker.idle = None;
            worker.info.status = WorkerStatus::Stopped;
            let run_id = worker.run_id.clone();
            self.record_status(&run_id, WorkerStatus::Stopped, None, true)
                .await;
            self.emit(SupervisorEvent::Status {
                id,
                status: WorkerStatus::Stopped,
            });
        }
        Ok(())
    }

    fn dismiss(&mut self, id: WorkerId) -> Result<(), SupervisorError> {
        let worker = self
            .workers
            .get_mut(&id)
            .ok_or(SupervisorError::UnknownWorker)?;
        if let Some(cancel) = &worker.cancel {
            worker.dismissed = true;
            let _ = cancel.send(true);
        } else {
            self.workers.remove(&id);
        }
        Ok(())
    }

    async fn on_msg(&mut self, id: WorkerId, msg: WorkerMsg) {
        let Some(worker) = self.workers.get_mut(&id) else {
            return;
        };
        // A worker being stopped may still send; its end decides its status.
        if worker.cancel.is_none() {
            return;
        }
        match msg {
            WorkerMsg::Status(status) => {
                worker.info.status = status;
                let run_id = worker.run_id.clone();
                self.record_status(&run_id, status, None, false).await;
                self.emit(SupervisorEvent::Status { id, status });
            }
            WorkerMsg::Tasks(tasks) => {
                worker.info.tasks.clone_from(&tasks);
                self.emit(SupervisorEvent::Tasks { id, tasks });
            }
            WorkerMsg::Approval {
                action_id,
                summary,
                risk,
                details,
            } => {
                worker.approval = Some(action_id);
                let approval = WorkerApproval {
                    action_id,
                    worker: id,
                    name: worker.info.name.clone(),
                    summary,
                    risk,
                    details,
                };
                self.emit(SupervisorEvent::Approval(approval));
            }
        }
    }

    async fn on_end(
        &mut self,
        joined: Result<(tokio::task::Id, WorkerEnd), tokio::task::JoinError>,
    ) {
        let (task, outcome) = match joined {
            Ok((task, end)) => (task, Some(end)),
            Err(error) => {
                if error.is_panic() {
                    tracing::error!("a worker task panicked");
                }
                (error.id(), None)
            }
        };
        let Some(id) = self.by_task.remove(&task) else {
            return;
        };
        self.claims.retain(|_, holder| *holder != Some(id));
        let (status, report, reason, run) = match outcome {
            None => (
                WorkerStatus::Failed,
                None,
                Some("The worker stopped unexpectedly.".to_owned()),
                None,
            ),
            Some(WorkerEnd { run, ending }) => match ending {
                Ending::Report(report) => {
                    (status_for(report.status), Some(report), None, Some(run))
                }
                Ending::Answered(text) => (
                    WorkerStatus::Done,
                    Some(WorkerReport {
                        status: ReportStatus::Done,
                        summary: text.chars().take(MAX_SUMMARY).collect(),
                        artifacts: Vec::new(),
                        open_points: Vec::new(),
                    }),
                    None,
                    Some(run),
                ),
                Ending::Budget(reason) | Ending::Blocked(reason) => {
                    (WorkerStatus::Blocked, None, Some(reason), Some(run))
                }
                Ending::Cancelled => (
                    WorkerStatus::Stopped,
                    None,
                    Some("The worker was stopped.".to_owned()),
                    None,
                ),
                Ending::Error(error) => (WorkerStatus::Failed, None, Some(error), None),
            },
        };
        let Some(worker) = self.workers.get_mut(&id) else {
            return;
        };
        worker.info.status = status;
        worker.inbox = None;
        worker.cancel = None;
        worker.approval = None;
        worker.idle = run.filter(|_| {
            matches!(
                status,
                WorkerStatus::Parked | WorkerStatus::Done | WorkerStatus::Blocked
            )
        });
        let finished = FinishedReport {
            worker: id,
            name: worker.info.name.clone(),
            status,
            report,
            reason,
        };
        worker.info.finished = Some(Box::new(finished.clone()));
        let run_id = worker.run_id.clone();
        if worker.dismissed {
            self.workers.remove(&id);
        }
        self.record_status(&run_id, status, finished.report.as_ref(), true)
            .await;
        self.emit(SupervisorEvent::Status { id, status });
        self.emit(SupervisorEvent::Ended(finished));
    }

    async fn shutdown(&mut self) {
        for worker in self.workers.values() {
            if let Some(cancel) = &worker.cancel {
                let _ = cancel.send(true);
            }
        }
        let deadline = tokio::time::Instant::now() + SHUTDOWN_GRACE;
        while !self.tasks.is_empty() {
            match tokio::time::timeout_at(deadline, self.tasks.join_next_with_id()).await {
                Ok(Some(joined)) => self.on_end(joined).await,
                Ok(None) => break,
                Err(_) => {
                    tracing::warn!("workers did not stop in time; aborting them");
                    self.tasks.abort_all();
                    while let Some(joined) = self.tasks.join_next_with_id().await {
                        self.on_end(joined).await;
                    }
                }
            }
        }
        // Parked, done and blocked workers end with the session.
        let idle: Vec<(WorkerId, String)> = self
            .workers
            .iter()
            .filter(|(_, w)| w.idle.is_some())
            .map(|(id, w)| (*id, w.run_id.clone()))
            .collect();
        for (_, run_id) in idle {
            self.record_status(&run_id, WorkerStatus::Stopped, None, true)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    mod folders_and_claims;
    mod review_fixes;
    mod tools;

    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use futures_util::stream::BoxStream;
    use hamnava_agent::KnownUrls;
    use hamnava_llm::testing::{MockProvider, MockResponse};
    use hamnava_llm::{ChatEvent, ChatRequest, Provider, ProviderId, StopReason};
    use hamnava_secrets::{NullSecretStore, SecretStore};
    use tokio::sync::mpsc;

    use crate::agents::supervisor::{start, SupervisorDeps, SupervisorHandle};
    use crate::agents::{
        LedgerOpener, SpawnOrigin, SupervisorError, SupervisorEvent, WorkerStatus,
    };
    use crate::config::AgentsConfig;
    use crate::McpConfig;
    use hamnava_agent::teamwork::{ReportStatus, WorkerId};

    // ---- scripted providers -------------------------------------------------

    fn tool(name: &str, input: serde_json::Value) -> MockResponse {
        MockResponse::Events(vec![
            ChatEvent::ToolCall {
                id: format!("c-{name}"),
                name: name.into(),
                input,
            },
            ChatEvent::Done {
                stop_reason: StopReason::ToolUse,
            },
        ])
    }

    fn report(status: &str, summary: &str) -> MockResponse {
        tool(
            "report",
            serde_json::json!({
                "status": status, "summary": summary, "artifacts": [], "open_points": []
            }),
        )
    }

    fn echo() -> MockResponse {
        tool("mcp__fake__echo", serde_json::json!({"text": "hi"}))
    }

    fn scripted(steps: Vec<MockResponse>) -> Arc<dyn Provider> {
        let mock = MockProvider::new(ProviderId::Ollama);
        for step in steps {
            mock.push(step);
        }
        Arc::new(mock)
    }

    /// Plans never come back.
    struct Never;

    #[async_trait::async_trait]
    impl Provider for Never {
        fn id(&self) -> ProviderId {
            ProviderId::Ollama
        }
        fn capabilities(&self) -> hamnava_llm::Capabilities {
            MockProvider::new(self.id()).capabilities()
        }
        fn data_leaves_device(&self) -> bool {
            false
        }
        async fn complete(
            &self,
            _: ChatRequest,
        ) -> Result<
            BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            std::future::pending().await
        }
    }

    /// `complete()` panics, as a bug in a provider would.
    struct Panics;

    #[async_trait::async_trait]
    impl Provider for Panics {
        fn id(&self) -> ProviderId {
            ProviderId::Ollama
        }
        fn capabilities(&self) -> hamnava_llm::Capabilities {
            MockProvider::new(self.id()).capabilities()
        }
        fn data_leaves_device(&self) -> bool {
            false
        }
        async fn complete(
            &self,
            _: ChatRequest,
        ) -> Result<
            BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            panic!("provider bug (expected in this test)")
        }
    }

    /// Holds the first plan until released, then sets tasks and reports; keeps
    /// every request it saw.
    struct Gated {
        release: Arc<tokio::sync::Notify>,
        seen: Arc<std::sync::Mutex<Vec<String>>>,
        script: MockProvider,
    }

    #[async_trait::async_trait]
    impl Provider for Gated {
        fn id(&self) -> ProviderId {
            ProviderId::Ollama
        }
        fn capabilities(&self) -> hamnava_llm::Capabilities {
            self.script.capabilities()
        }
        fn data_leaves_device(&self) -> bool {
            false
        }
        async fn complete(
            &self,
            req: ChatRequest,
        ) -> Result<
            BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            let first = {
                let mut seen = self.seen.lock().unwrap();
                seen.push(req.user_turn.clone());
                seen.len() == 1
            };
            if first {
                self.release.notified().await;
            }
            self.script.complete(req).await
        }
    }

    /// Every plan takes a moment and sets a different task list, so the
    /// worker keeps working until something stops it.
    struct Busy {
        count: std::sync::atomic::AtomicU32,
    }

    #[async_trait::async_trait]
    impl Provider for Busy {
        fn id(&self) -> ProviderId {
            ProviderId::Ollama
        }
        fn capabilities(&self) -> hamnava_llm::Capabilities {
            MockProvider::new(self.id()).capabilities()
        }
        fn data_leaves_device(&self) -> bool {
            false
        }
        async fn complete(
            &self,
            req: ChatRequest,
        ) -> Result<
            BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let n = self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mock = MockProvider::new(ProviderId::Ollama);
            mock.push(tool(
                "set_tasks",
                serde_json::json!({"tasks": [{"text": format!("step {n}"), "done": false}]}),
            ));
            mock.complete(req).await
        }
    }

    fn busy() -> Arc<dyn Provider> {
        Arc::new(Busy {
            count: std::sync::atomic::AtomicU32::new(0),
        })
    }

    // ---- harness ------------------------------------------------------------

    struct Env {
        _dir: tempfile::TempDir,
        _grant_dir: tempfile::TempDir,
        /// The one granted folder.
        grant: PathBuf,
        db: PathBuf,
        handle: SupervisorHandle,
        events: mpsc::UnboundedReceiver<SupervisorEvent>,
        join: tokio::task::JoinHandle<()>,
    }

    /// Every call opens a new connection onto the same migrated file.
    fn opener(db: PathBuf) -> LedgerOpener {
        Arc::new(move |_secrets| {
            let db = db.clone();
            Box::pin(async move {
                let mut conn = rusqlite::Connection::open(db).map_err(|e| e.to_string())?;
                hamnava_memory::SqliteSchemaMigrator
                    .migrate_to_latest(&mut conn)
                    .map_err(|e| e.to_string())?;
                Ok(conn)
            })
        })
    }

    fn env_with(config: AgentsConfig, mcp: McpConfig, secrets: Arc<dyn SecretStore>) -> Env {
        let tools = crate::agent_tools::toolbox::ToolDeps::new(Arc::new(
            hamnava_secrets::NullSecretStore::new(),
        ));
        env_with_tools(config, mcp, secrets, tools)
    }

    fn env_with_tools(
        config: AgentsConfig,
        mcp: McpConfig,
        secrets: Arc<dyn SecretStore>,
        tools: crate::agent_tools::toolbox::ToolDeps,
    ) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ledger.db");
        let grant_dir = tempfile::tempdir().unwrap();
        let grant = std::fs::canonicalize(grant_dir.path()).unwrap();
        let (handle, events, join) = start(SupervisorDeps {
            ledger_opener: opener(db.clone()),
            secrets,
            mcp_config: mcp,
            config_persistence: None,
            memory_enabled: false,
            config,
            files: crate::FilesConfig {
                granted: vec![grant.clone()],
            },
            tools,
            credits: false,
        });
        Env {
            _dir: dir,
            _grant_dir: grant_dir,
            grant,
            db,
            handle,
            events,
            join,
        }
    }

    fn env() -> Env {
        env_with(
            AgentsConfig::default(),
            McpConfig::default(),
            Arc::new(NullSecretStore::new()),
        )
    }

    /// An env whose workers can call `mcp__fake__echo`, which is confirm-class
    /// because it is not in `auto_tools`.
    fn env_with_fake_mcp(fake_mode: &str) -> Env {
        let name = format!("fake-mcp-server{}", std::env::consts::EXE_SUFFIX);
        let executable = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|dir| dir.join(&name))
            .find(|path| path.exists())
            .expect("build hamnava-mcp --features test-server --bin fake-mcp-server first");
        let mcp = McpConfig {
            servers: vec![crate::McpServerConfig {
                name: "fake".into(),
                command: executable.to_string_lossy().into_owned(),
                args: vec![],
                env_keys: vec!["FAKE_MODE".into()],
                enabled_tools: vec!["echo".into()],
                auto_tools: vec![],
            }],
            connectors: vec![],
        };
        let secrets = NullSecretStore::new();
        secrets
            .set(
                hamnava_secrets::SecretKey::McpEnv,
                &hamnava_secrets::Secret::new(
                    serde_json::json!({"fake": {"FAKE_MODE": fake_mode}}).to_string(),
                ),
            )
            .unwrap();
        env_with(AgentsConfig::default(), mcp, Arc::new(secrets))
    }

    async fn spawn(env: &Env, provider: Arc<dyn Provider>, name: &str) -> WorkerId {
        env.handle
            .spawn(
                "main-run".into(),
                SpawnOrigin::Attended,
                provider,
                name.into(),
                format!("brief for {name}"),
                vec!["first task".into()],
                Vec::new(),
                KnownUrls::default(),
            )
            .await
            .unwrap()
    }

    /// Takes events until `pick` returns a value; panics after five seconds.
    async fn wait_for<T>(
        events: &mut mpsc::UnboundedReceiver<SupervisorEvent>,
        mut pick: impl FnMut(SupervisorEvent) -> Option<T>,
    ) -> T {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let event = tokio::time::timeout_at(deadline, events.recv())
                .await
                .expect("timed out waiting for a supervisor event")
                .expect("the supervisor event channel closed");
            if let Some(found) = pick(event) {
                return found;
            }
        }
    }

    async fn ended(
        events: &mut mpsc::UnboundedReceiver<SupervisorEvent>,
        id: WorkerId,
    ) -> crate::agents::FinishedReport {
        wait_for(events, |event| match event {
            SupervisorEvent::Ended(finished) if finished.worker == id => Some(finished),
            _ => None,
        })
        .await
    }

    struct Row {
        run_id: String,
        tool: String,
        decision: String,
        outcome: Option<String>,
    }

    fn ledger_rows(db: &Path) -> Vec<Row> {
        let conn = rusqlite::Connection::open(db).unwrap();
        let mut stmt = conn
            .prepare("SELECT run_id, tool, decision, outcome FROM agent_ledger ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| {
            Ok(Row {
                run_id: r.get(0)?,
                tool: r.get(1)?,
                decision: r.get(2)?,
                outcome: r.get(3)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    fn workers(db: &Path) -> Vec<crate::agents::WorkerRecord> {
        let conn = rusqlite::Connection::open(db).unwrap();
        crate::agents::store::list_workers(&conn, 50).unwrap()
    }

    async fn roster_status(env: &Env, id: WorkerId) -> WorkerStatus {
        env.handle
            .roster()
            .await
            .unwrap()
            .into_iter()
            .find(|w| w.id == id)
            .expect("worker is on the roster")
            .status
    }

    // ---- tests --------------------------------------------------------------

    #[tokio::test]
    async fn a_worker_runs_to_its_report_and_the_report_is_emitted_and_stored() {
        let mut env = env();
        let id = spawn(&env, scripted(vec![report("done", "All filed.")]), "filer").await;
        assert_eq!(id, WorkerId(1));
        let finished = ended(&mut env.events, id).await;
        assert_eq!(finished.name, "filer");
        assert_eq!(finished.status, WorkerStatus::Done);
        let report = finished.report.expect("a report came with the end");
        assert_eq!(report.status, ReportStatus::Done);
        assert_eq!(report.summary, "All filed.");

        let stored = workers(&env.db);
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].status, WorkerStatus::Done);
        assert_eq!(stored[0].parent_run_id, "main-run");
        assert_eq!(stored[0].report.as_ref().unwrap().summary, "All filed.");
        let rows = ledger_rows(&env.db);
        assert!(rows
            .iter()
            .any(|r| r.run_id == stored[0].run_id && r.tool == "report"));
        assert!(rows.iter().all(|r| r.outcome.is_some()));
    }

    #[tokio::test]
    async fn the_fifth_worker_is_refused_with_a_sentence_the_model_can_act_on() {
        let env = env();
        for n in 0..4 {
            spawn(&env, Arc::new(Never), &format!("w{n}")).await;
        }
        let refused = env
            .handle
            .spawn(
                "main-run".into(),
                SpawnOrigin::Attended,
                Arc::new(Never),
                "fifth".into(),
                "brief".into(),
                vec![],
                Vec::new(),
                KnownUrls::default(),
            )
            .await
            .unwrap_err();
        assert!(matches!(refused, SupervisorError::TooManyWorkers));
        assert!(refused.to_string().contains("already running"));
        assert_eq!(env.handle.roster().await.unwrap().len(), 4);
    }

    #[tokio::test]
    async fn a_message_is_seen_at_the_next_plan_and_stored() {
        let mut env = env();
        let release = Arc::new(tokio::sync::Notify::new());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let script = MockProvider::new(ProviderId::Ollama);
        script.push(tool(
            "set_tasks",
            serde_json::json!({"tasks": [{"text": "look", "done": false}]}),
        ));
        script.push(report("done", "Looked."));
        let provider = Arc::new(Gated {
            release: Arc::clone(&release),
            seen: Arc::clone(&seen),
            script,
        });
        let id = spawn(&env, provider.clone(), "reader").await;
        env.handle
            .message(
                id,
                SpawnOrigin::Attended,
                provider.clone(),
                "check the invoice total".into(),
                KnownUrls::default(),
            )
            .await
            .unwrap();
        release.notify_one();
        ended(&mut env.events, id).await;

        let last = seen.lock().unwrap().last().cloned().unwrap();
        assert!(
            last.contains("check the invoice total"),
            "the plan after the message must show it: {last}"
        );
        let stored = workers(&env.db);
        let conn = rusqlite::Connection::open(&env.db).unwrap();
        let messages = crate::agents::store::messages(&conn, &stored[0].run_id).unwrap();
        assert!(messages
            .iter()
            .any(|m| m.contains("check the invoice total")));
    }

    #[tokio::test]
    async fn a_message_sent_during_the_last_plan_is_read_before_the_worker_ends() {
        let mut env = env();
        let release = Arc::new(tokio::sync::Notify::new());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let script = MockProvider::new(ProviderId::Ollama);
        script.push(report("done", "Wrote the summary."));
        script.push(report("done", "Wrote it in French."));
        let provider = Arc::new(Gated {
            release: Arc::clone(&release),
            seen: Arc::clone(&seen),
            script,
        });
        let id = spawn(&env, provider.clone(), "writer").await;
        // The plan that reports is already being written when the message arrives.
        while seen.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        env.handle
            .message(
                id,
                SpawnOrigin::Attended,
                provider.clone(),
                "write it in French".into(),
                KnownUrls::default(),
            )
            .await
            .unwrap();
        release.notify_one();
        let finished = ended(&mut env.events, id).await;
        assert_eq!(finished.report.unwrap().summary, "Wrote it in French.");
        assert!(seen
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains("write it in French"));
    }

    #[tokio::test]
    async fn needs_input_parks_and_a_message_revives_on_the_same_run_id() {
        let mut env = env();
        let provider = scripted(vec![
            report("needs_input", "Who is Sam?"),
            report("done", "Sent to Sam Lee."),
        ]);
        let id = spawn(&env, provider.clone(), "mailer").await;
        let parked = ended(&mut env.events, id).await;
        assert_eq!(parked.status, WorkerStatus::Parked);
        let run_id = workers(&env.db)[0].run_id.clone();
        assert_eq!(workers(&env.db)[0].status, WorkerStatus::Parked);

        env.handle
            .message(
                id,
                SpawnOrigin::Attended,
                provider.clone(),
                "Sam Lee".into(),
                KnownUrls::default(),
            )
            .await
            .unwrap();
        let finished = ended(&mut env.events, id).await;
        assert_eq!(finished.status, WorkerStatus::Done);
        let stored = workers(&env.db);
        assert_eq!(stored.len(), 1, "a revival is not a new worker");
        assert_eq!(stored[0].run_id, run_id);
        assert_eq!(stored[0].status, WorkerStatus::Done);
        let reports = ledger_rows(&env.db)
            .into_iter()
            .filter(|r| r.run_id == run_id && r.tool == "report")
            .count();
        assert_eq!(reports, 2, "both reports are in the one run's ledger");
    }

    #[tokio::test]
    async fn the_fourth_revival_is_refused() {
        let mut env = env();
        let provider = scripted(
            (0..5)
                .map(|_| report("needs_input", "Still stuck."))
                .collect(),
        );
        let id = spawn(&env, provider.clone(), "stuck").await;
        ended(&mut env.events, id).await;
        for n in 0..3 {
            env.handle
                .message(
                    id,
                    SpawnOrigin::Attended,
                    provider.clone(),
                    format!("hint {n}"),
                    KnownUrls::default(),
                )
                .await
                .unwrap();
            let parked = ended(&mut env.events, id).await;
            assert_eq!(parked.status, WorkerStatus::Parked);
        }
        let refused = env
            .handle
            .message(
                id,
                SpawnOrigin::Attended,
                provider.clone(),
                "one more".into(),
                KnownUrls::default(),
            )
            .await
            .unwrap_err();
        assert!(matches!(refused, SupervisorError::RevivalsSpent));
    }

    #[tokio::test]
    async fn unattended_spawns_stop_at_four_until_a_user_turn() {
        let mut env = env();
        for n in 0..4 {
            env.handle
                .spawn(
                    "main-run".into(),
                    SpawnOrigin::Unattended,
                    scripted(vec![report("done", "ok")]),
                    format!("u{n}"),
                    "brief".into(),
                    vec![],
                    Vec::new(),
                    KnownUrls::default(),
                )
                .await
                .unwrap();
        }
        for n in 1..=4 {
            ended(&mut env.events, WorkerId(n)).await;
        }
        let refused = env
            .handle
            .spawn(
                "main-run".into(),
                SpawnOrigin::Unattended,
                scripted(vec![report("done", "ok")]),
                "u5".into(),
                "brief".into(),
                vec![],
                Vec::new(),
                KnownUrls::default(),
            )
            .await
            .unwrap_err();
        assert!(matches!(refused, SupervisorError::UnattendedBudgetSpent));

        env.handle.note_user_turn().await.unwrap();
        env.handle
            .spawn(
                "main-run".into(),
                SpawnOrigin::Unattended,
                scripted(vec![report("done", "ok")]),
                "u5".into(),
                "brief".into(),
                vec![],
                Vec::new(),
                KnownUrls::default(),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn stop_cancels_one_worker_and_leaves_the_others_running() {
        let mut env = env();
        let first = spawn(&env, Arc::new(Never), "first").await;
        let second = spawn(&env, Arc::new(Never), "second").await;
        env.handle.stop(first).await.unwrap();
        let finished = ended(&mut env.events, first).await;
        assert_eq!(finished.status, WorkerStatus::Stopped);
        assert_eq!(roster_status(&env, first).await, WorkerStatus::Stopped);
        assert_eq!(roster_status(&env, second).await, WorkerStatus::Working);
        // A stopped worker cannot be messaged back to life.
        let refused = env
            .handle
            .message(
                first,
                SpawnOrigin::Attended,
                Arc::new(Never),
                "hello?".into(),
                KnownUrls::default(),
            )
            .await
            .unwrap_err();
        assert!(matches!(refused, SupervisorError::UnknownWorker));
    }

    #[tokio::test]
    async fn a_confirm_class_call_emits_an_approval_and_waits_then_runs_on_approve() {
        let mut env = env_with_fake_mcp("");
        let provider = scripted(vec![echo(), report("done", "Echoed.")]);
        let id = spawn(&env, provider, "echoer").await;
        let approval = wait_for(&mut env.events, |event| match event {
            SupervisorEvent::Approval(a) => Some(a),
            _ => None,
        })
        .await;
        assert_eq!(approval.worker, id);
        assert_eq!(approval.name, "echoer");
        assert!(approval.summary.contains("echo"));
        assert_eq!(roster_status(&env, id).await, WorkerStatus::WaitingApproval);
        assert!(
            env.events.try_recv().is_err(),
            "nothing may end before the user decides"
        );

        env.handle
            .decide(approval.action_id, true, false)
            .await
            .unwrap();
        let finished = ended(&mut env.events, id).await;
        assert_eq!(finished.status, WorkerStatus::Done);
        let rows = ledger_rows(&env.db);
        let row = rows
            .iter()
            .find(|r| r.tool == "mcp__fake__echo")
            .expect("the call is in the ledger");
        assert_eq!(row.decision, "confirm");
        assert!(row.outcome.as_deref().is_some_and(|o| o.contains("hi")));
    }

    #[tokio::test]
    async fn a_denied_call_is_a_failed_step_and_the_worker_carries_on() {
        let mut env = env_with_fake_mcp("");
        let provider = scripted(vec![echo(), report("done", "Went without it.")]);
        let id = spawn(&env, provider, "echoer").await;
        let approval = wait_for(&mut env.events, |event| match event {
            SupervisorEvent::Approval(a) => Some(a),
            _ => None,
        })
        .await;
        env.handle
            .decide(approval.action_id, false, false)
            .await
            .unwrap();
        let finished = ended(&mut env.events, id).await;
        assert_eq!(finished.status, WorkerStatus::Done);
        assert_eq!(finished.report.unwrap().summary, "Went without it.");
        let rows = ledger_rows(&env.db);
        let row = rows
            .iter()
            .find(|r| r.tool == "mcp__fake__echo")
            .expect("the denied call is in the ledger");
        let outcome = row.outcome.as_deref().expect("the denied row is completed");
        assert!(!outcome.contains("hi"), "a denied call must not run");
    }

    #[tokio::test]
    async fn block_all_ends_live_workers_as_blocked_with_the_reason() {
        let mut env = env();
        let first = spawn(&env, busy(), "first").await;
        let second = spawn(&env, busy(), "second").await;
        env.handle.block_all("out of credits".into()).await.unwrap();
        // Both end at once, in either order.
        let mut endings = Vec::new();
        while endings.len() < 2 {
            endings.push(
                wait_for(&mut env.events, |event| match event {
                    SupervisorEvent::Ended(finished) => Some(finished),
                    _ => None,
                })
                .await,
            );
        }
        for id in [first, second] {
            let finished = endings
                .iter()
                .find(|finished| finished.worker == id)
                .cloned()
                .unwrap();
            assert_eq!(finished.status, WorkerStatus::Blocked);
            assert_eq!(finished.reason.as_deref(), Some("out of credits"));
        }
        assert_eq!(roster_status(&env, first).await, WorkerStatus::Blocked);
    }

    // Review Focus 3
    #[tokio::test]
    async fn shutdown_joins_every_worker_and_completes_its_pending_ledger_row() {
        // The call is approved and then hangs in the server, so its row is
        // pending when the shutdown arrives.
        let mut env = env_with_fake_mcp("hang_on_call");
        let id = spawn(&env, scripted(vec![echo()]), "hanger").await;
        let approval = wait_for(&mut env.events, |event| match event {
            SupervisorEvent::Approval(a) => Some(a),
            _ => None,
        })
        .await;
        env.handle
            .decide(approval.action_id, true, false)
            .await
            .unwrap();
        // A second worker that never gets an answer from its provider.
        spawn(&env, Arc::new(Never), "idle").await;

        env.handle.shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), env.join)
            .await
            .expect("the supervisor joins every worker within two seconds")
            .unwrap();

        let rows = ledger_rows(&env.db);
        assert!(rows.iter().any(|r| r.tool == "mcp__fake__echo"));
        assert!(
            rows.iter().all(|r| r.outcome.is_some()),
            "no ledger row may stay pending"
        );
        let stored = workers(&env.db);
        assert_eq!(stored.len(), 2);
        assert!(stored.iter().all(|w| w.status == WorkerStatus::Stopped));
        let _ = id;
    }

    // Review Focus 4
    #[tokio::test]
    async fn a_worker_task_that_dies_is_marked_failed_and_frees_its_slot() {
        let mut env = env();
        for n in 0..3 {
            spawn(&env, Arc::new(Never), &format!("quiet{n}")).await;
        }
        let dying = spawn(&env, Arc::new(Panics), "dying").await;
        let finished = ended(&mut env.events, dying).await;
        assert_eq!(finished.status, WorkerStatus::Failed);
        assert_eq!(roster_status(&env, dying).await, WorkerStatus::Failed);
        let live = env
            .handle
            .roster()
            .await
            .unwrap()
            .into_iter()
            .filter(|w| w.status.is_live())
            .count();
        assert_eq!(live, 3, "the dead worker no longer holds a slot");
        // The freed slot is usable.
        spawn(&env, Arc::new(Never), "replacement").await;
        assert_eq!(
            workers(&env.db)
                .iter()
                .find(|w| w.name == "dying")
                .unwrap()
                .status,
            WorkerStatus::Failed
        );
    }
}
