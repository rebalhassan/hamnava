//! The single-owner `SessionActor`. Nothing else mutates `SessionState`.
//! See `DESIGN_Core.md` §5.1 and §5.4.
use std::sync::Arc;

use tokio::sync::{broadcast, mpsc, watch};

use crate::{CompletedReply, ReplyLifecycle, ReplySegment};

use hamnava_llm::{Provider, ProviderRegistry};
use hamnava_net::{NetClient, NetPolicy};
use hamnava_platform::PlatformBackend;
use hamnava_secrets::SecretStore;

use crate::agent_run::{drive, ActiveInjector, AgentRun, RunEnd, RunMsg, RunSummary};
use crate::command::CoreCommand;
use crate::config::{AgentConfig, MemoryConfig, PromptConfig, ProviderConfig};
use crate::error::{classify_provider_error, curated_user_message};
use crate::event::CoreEvent;
use crate::fsm::{transition, AgentState, SessionState, TransitionEvent};
use crate::provider_map;
use crate::snip::SnipSlot;
use crate::types::{ActionId, ConfirmDecision, CorrelationId, MessageId, ProviderId, Usage};

use crate::agents::supervisor::{SupervisorDeps, SupervisorHandle};
use crate::agents::{LedgerOpener, SupervisorEvent};

/// No grant: workers get `Documents/Hamnava`, created on first spawn.
#[cfg(not(test))]
fn initial_files_config() -> crate::FilesConfig {
    crate::FilesConfig::default()
}

/// Unit tests grant the temp folder so no run creates `Documents/Hamnava`.
#[cfg(test)]
fn initial_files_config() -> crate::FilesConfig {
    crate::FilesConfig {
        granted: vec![std::env::temp_dir()],
    }
}

fn default_ledger_opener() -> LedgerOpener {
    Arc::new(|secrets| {
        Box::pin(async move {
            crate::memory_extraction::open_ledger_connection(&secrets)
                .await
                .map_err(|e| e.to_string())
        })
    })
}

/// Polls the current agent run's messages; pends forever between runs so
/// the `select!` arm is simply idle.
async fn next_agent_msg(rx: &mut Option<mpsc::Receiver<RunMsg>>) -> Option<RunMsg> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// How long shutdown waits for the worker supervisor, which itself gives
/// workers 1.5 s to stop before aborting them.
const WORKER_SHUTDOWN_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);

/// Budget for the key-up on abort: SEC-34 allows 100 ms in all, so a stuck
/// injector must not be allowed to eat it.
const ABORT_RELEASE_BUDGET: std::time::Duration = std::time::Duration::from_millis(80);

/// Channel handles for talking to a running `SessionActor`.
#[derive(Clone)]
pub struct SessionHandle {
    /// Sends `CoreCommand`s to the actor's select loop.
    pub commands: mpsc::Sender<CoreCommand>,
    /// Signals an abort, polled ahead of every queued command.
    pub abort: mpsc::Sender<()>,
    /// Broadcasts `CoreEvent`s to every subscriber.
    pub events: broadcast::Sender<CoreEvent>,
    /// The pending snip, shared with the actor, which takes it when a
    /// prompt is submitted with `attach_snip`.
    pub snip: SnipSlot,
    /// Native-only authoritative reply lifecycle, not a serialized core event.
    pub replies: watch::Receiver<ReplyLifecycle>,
    /// Native-only speakable reply segments; subscribe before submitting.
    pub segments: broadcast::Sender<ReplySegment>,
    /// The worker roster as of the last supervisor event.
    roster: watch::Receiver<Vec<crate::agents::WorkerInfo>>,
}

impl SessionHandle {
    /// The session's workers in spawn order, live and finished, as of the
    /// last supervisor event; empty before the first worker.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(handle: hamnava_core::SessionHandle) {
    /// let workers = handle.workers().await;
    /// println!("{} workers", workers.len());
    /// # }
    /// ```
    pub fn workers(&self) -> std::future::Ready<Vec<crate::agents::WorkerInfo>> {
        // A future so a later version may ask the actor without changing callers.
        std::future::ready(self.roster.borrow().clone())
    }
}

/// Signals a spawned streaming task (`handle_submit_prompt`) finishing,
/// success or failure alike — actor-private, never exposed on
/// `SessionHandle`.
enum StreamOutcome {
    /// The stream ended, one way or another; the caller already emitted
    /// whatever `CoreEvent` (`ResponseComplete` or `Failed`) applies.
    /// `extraction_input` is `Some` only when the response completed
    /// successfully — nothing to extract from a failed/aborted response.
    Finished {
        /// What the post-response memory extraction pass needs, if it's
        /// going to run at all (gated separately on
        /// `SessionActor::memory_config.enabled`).
        extraction_input: Option<ExtractionInput>,
        message_id: MessageId,
        completion: Option<CompletedReply>,
    },
}

/// What the post-response memory extraction pass needs: the provider
/// that answered (reused for the low-cost extraction call too, since
/// `hamnava-llm` has no per-call model override — see
/// `memory_extraction`'s module docs), and the exchange to extract from.
struct ExtractionInput {
    provider: Arc<dyn Provider>,
    user_turn: String,
    response_text: String,
}

/// Owns all session state. Consumes `CoreCommand` from an `mpsc` channel,
/// publishes `CoreEvent` on a `broadcast` channel, and is the only thing
/// that calls `transition`.
pub struct SessionActor {
    commands: mpsc::Receiver<CoreCommand>,
    abort: mpsc::Receiver<()>,
    events: broadcast::Sender<CoreEvent>,
    state: SessionState,
    registry: ProviderRegistry,
    provider_config: ProviderConfig,
    secrets: Arc<dyn SecretStore>,
    /// The platform backend `attach_screen` captures through. Injected
    /// so `hamnava-core` never selects Wayland/X11/Windows/macOS itself
    /// (`apps/hamnava-desktop`'s `backend_select` owns that decision) --
    /// mirrors how `secrets` is already injected rather than constructed
    /// here.
    platform: Arc<dyn PlatformBackend>,
    stream_done_tx: mpsc::Sender<StreamOutcome>,
    stream_done_rx: mpsc::Receiver<StreamOutcome>,
    replies: watch::Sender<ReplyLifecycle>,
    /// The worker roster for [`SessionHandle::workers`], sent after every change.
    roster_tx: watch::Sender<Vec<crate::agents::WorkerInfo>>,
    segments: broadcast::Sender<ReplySegment>,
    current_turn: Option<MessageId>,
    /// Set by `handle_submit_prompt` while a response is streaming;
    /// polled by `Abort` handling to cancel it. `None` when idle.
    inflight: Option<tokio::task::JoinHandle<()>>,
    /// The injector of the agent run in progress, kept so `Abort` can
    /// release any modifier it holds (SEC-34). `None` outside an agent run.
    active_injector: Option<ActiveInjector>,
    /// Messages from the agent run in progress; replaced per run, so a
    /// run that was aborted can never deliver a stale one.
    agent_rx: Option<mpsc::Receiver<RunMsg>>,
    /// Carries the user's answer to the pending confirm card.
    agent_decisions: Option<mpsc::Sender<(bool, bool)>>,
    agent_answers: Option<mpsc::Sender<String>>,
    pending_question: Option<ActionId>,
    /// The confirm card currently on screen, if any.
    pending_action: Option<ActionId>,
    agent_terminal_sent: bool,
    agent_config: AgentConfig,
    prompt_config: PromptConfig,
    mcp_config: crate::McpConfig,
    /// Computer-use permission granted once per app session, never persisted.
    computer_use: Arc<std::sync::atomic::AtomicBool>,
    config_persistence: Option<(std::path::PathBuf, Arc<tokio::sync::Mutex<()>>)>,
    ledger_opener: LedgerOpener,
    /// Whether/how the post-response memory extraction pass runs. Not
    /// part of `ProviderConfig` — threaded separately since the actor
    /// otherwise has no use for `Config`'s `memory` section either.
    memory_config: MemoryConfig,
    /// `JoinHandle`s for extraction passes spawned by
    /// `spawn_extraction_pass`, kept per this crate's concurrency rule
    /// (spawned tasks keep their `JoinHandle` rather than leaking) and
    /// pruned opportunistically each time a new one starts. A `Vec`,
    /// not a single slot, because extraction is detached from
    /// `inflight`'s one-response-at-a-time tracking — a second prompt
    /// can be submitted (and its own extraction pass spawned) before an
    /// earlier one finishes.
    extraction_tasks: Vec<tokio::task::JoinHandle<()>>,
    /// Preparation for the turn the user is speaking now; see
    /// [`crate::head_start`]. `None` once a run has claimed it.
    head_start: Option<crate::head_start::HeadStart>,
    /// The latest ten user/assistant messages, retained for this app session.
    conversation_history: crate::conversation::ConversationHistory,
    /// The pending snip; the same slot as `SessionHandle::snip`.
    snip: SnipSlot,
    /// Background worker limits from `config.agents`.
    agents_config: crate::config::AgentsConfig,
    /// Granted folders, used by workers when there is no saved config.
    files_config: crate::FilesConfig,
    /// What every run's file, document and web tools are built from.
    tool_deps: crate::agent_tools::toolbox::ToolDeps,
    /// The session's workers; started with the first agent run.
    workers: Option<Workers>,
    /// Who started the agent run in flight, if one is.
    turn_kind: TurnKind,
    /// The user is dictating or reviewing a prompt: no report turn starts.
    composing: bool,
    /// When to look again at starting a report turn.
    report_due: Option<tokio::time::Instant>,
    /// Why every live worker must stop, set by a synchronous handler and
    /// carried out by the run loop right after it.
    worker_block: Option<&'static str>,
}

/// Why workers stop when starter credits end.
const CREDITS_BLOCK: &str = "Hamnava credits ran out or the account signed out";
/// Why workers stop when the user picks another model provider.
const PROVIDER_BLOCK: &str = "the model provider changed";

/// Who started an agent run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnKind {
    /// The user's prompt.
    User,
    /// Workers' reports, while the session was idle.
    Report,
}

/// How long after the newest report a report turn waits, so reports that
/// land together are handled in one turn.
const REPORT_BATCH_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

/// Resolves at `due`, or never when nothing is due.
async fn report_timer(due: Option<tokio::time::Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

/// The running supervisor and what the session keeps of its output.
struct Workers {
    handle: SupervisorHandle,
    events: mpsc::UnboundedReceiver<SupervisorEvent>,
    join: tokio::task::JoinHandle<()>,
    /// Worker approvals, shown one at a time while the session is idle.
    approvals: crate::agents::approvals::ApprovalQueue,
    /// Finished workers' reports the main agent has not seen yet.
    reports: crate::agents::reports::ReportQueue,
    /// Reports a report turn in flight took; dropped when it completes,
    /// queued again at the front when it fails or is cancelled.
    held: Vec<crate::agents::FinishedReport>,
    /// Reports the main agent already saw, kept while their workers are
    /// listed so later turns can still use the work.
    delivered: crate::agents::reports::DeliveredReports,
    /// When the batching window last restarted: a report arrived, or a
    /// worker card was answered (that worker goes on, and often reports
    /// moments later).
    window_from: Option<tokio::time::Instant>,
    /// The report turn in flight failed.
    report_failed: bool,
    /// A report turn failed or was stopped: wait for a new report or a
    /// user turn rather than retrying the same reports in a loop.
    retry_blocked: bool,
    /// The roster as the supervisor's events left it, for the team context
    /// a turn starts with; kept here so starting a turn never waits.
    roster:
        std::collections::BTreeMap<hamnava_agent::teamwork::WorkerId, crate::agents::WorkerInfo>,
}

impl Workers {
    /// The roster and unread reports for the next main-agent turn; the
    /// reports are handed over and leave the queue.
    fn take_team_context(&mut self) -> String {
        let roster: Vec<_> = self.roster.values().cloned().collect();
        let unread = self.reports.take_all();
        self.retry_blocked = false;
        let block =
            crate::agents::reports::context_block(&roster, &unread, &self.delivered.to_vec());
        self.delivered.remember(unread);
        block
    }

    /// A report turn's context (the roster) and goal (the reports, which
    /// are held until the turn ends).
    fn take_report_turn(&mut self) -> (String, String) {
        let roster: Vec<_> = self.roster.values().cloned().collect();
        self.held = self.reports.take_all();
        self.report_failed = false;
        // The goal carries the held reports; do not repeat their workers.
        let earlier: Vec<_> = self
            .delivered
            .to_vec()
            .into_iter()
            .filter(|old| self.held.iter().all(|new| new.worker != old.worker))
            .collect();
        (
            crate::agents::reports::context_block(&roster, &[], &earlier),
            crate::agents::reports::report_goal(&self.held),
        )
    }
}

/// The next supervisor event, or never when no supervisor runs.
async fn next_worker_event(workers: &mut Option<Workers>) -> Option<SupervisorEvent> {
    match workers {
        Some(workers) => workers.events.recv().await,
        None => std::future::pending().await,
    }
}

/// The main agent's role for a turn: a report turn runs unattended.
const fn role_for(kind: TurnKind) -> hamnava_agent::role::AgentRole {
    match kind {
        TurnKind::User => hamnava_agent::role::AgentRole::Main,
        TurnKind::Report => hamnava_agent::role::AgentRole::MainUnattended,
    }
}

impl SessionActor {
    /// Builds a new actor, its handle, and the `ProviderRegistry`
    /// backing `SubmitPrompt`/`SetProvider`. `provider_config` is
    /// deliberately just the `provider` section of `Config`, not the
    /// whole thing — the actor has no use for `panel`/`agent`/`memory`
    /// settings.
    ///
    /// A misconfigured `openai_compat.base_url` (invalid URL, not HTTPS,
    /// a private/link-local address — `hamnava_net`'s validation rules,
    /// §8.1) does not fail construction: it's logged and that one
    /// provider's `AllowedHost::parse` calls will fail at request time
    /// instead, per this codebase's established "a missing capability is
    /// a value, not an error" convention (`hotkey::install`, M2, follows
    /// the same shape).
    ///
    /// # Panics
    /// Panics if the compiled-in rustls TLS backend fails to initialize,
    /// or if the no-argument default `NetPolicy` is somehow invalid —
    /// both build-time invariants, not runtime conditions this
    /// constructor's caller can act on.
    ///
    /// # Examples
    /// ```
    /// use std::sync::Arc;
    /// use hamnava_core::{Config, SessionActor};
    /// use hamnava_platform::NullBackend;
    /// use hamnava_secrets::NullSecretStore;
    ///
    /// let config = Config::default();
    /// let secrets = Arc::new(NullSecretStore::new());
    /// let platform = Arc::new(NullBackend::new("doctest: no platform backend"));
    /// let (_actor, handle) =
    ///     SessionActor::new(256, secrets, &config.provider, config.memory, platform);
    /// drop(handle);
    /// ```
    #[must_use]
    pub fn new(
        event_capacity: usize,
        secrets: Arc<dyn SecretStore>,
        provider_config: &ProviderConfig,
        memory_config: MemoryConfig,
        platform: Arc<dyn PlatformBackend>,
    ) -> (Self, SessionHandle) {
        let (command_tx, command_rx) = mpsc::channel(32);
        let (abort_tx, abort_rx) = mpsc::channel(1);
        let (event_tx, _initial_receiver) = broadcast::channel(event_capacity);
        let (stream_done_tx, stream_done_rx) = mpsc::channel(1);
        let (replies, reply_rx) = watch::channel(ReplyLifecycle::Idle);
        let (roster_tx, roster_rx) = watch::channel(Vec::new());
        let (segments, _) = broadcast::channel::<ReplySegment>(64);

        let policy = Arc::new(
            NetPolicy::new(Some(&provider_config.openai_compat.base_url)).unwrap_or_else(|err| {
                tracing::warn!(%err, "configured openai_compat base URL rejected by net policy");
                NetPolicy::new(None).expect("the no-argument default policy is always valid")
            }),
        );
        let net = NetClient::shared().expect(
            "NetClient::shared only fails if the compiled-in rustls backend is broken, a \
             build-time invariant, not a runtime condition",
        );
        let registry = ProviderRegistry::new(
            provider_map::to_provider_settings(provider_config),
            provider_map::to_llm_provider_id(provider_config.effective_active()),
            net,
            policy,
            Arc::clone(&secrets),
        );

        let handle = SessionHandle {
            commands: command_tx,
            abort: abort_tx,
            events: event_tx.clone(),
            snip: SnipSlot::new(),
            replies: reply_rx,
            roster: roster_rx,
            segments: segments.clone(),
        };
        let secrets_for_tools = Arc::clone(&secrets);
        let actor = Self {
            commands: command_rx,
            abort: abort_rx,
            events: event_tx,
            state: SessionState::Idle,
            registry,
            secrets,
            platform,
            stream_done_tx,
            stream_done_rx,
            inflight: None,
            active_injector: None,
            agent_rx: None,
            agent_decisions: None,
            agent_answers: None,
            pending_question: None,
            pending_action: None,
            agent_config: AgentConfig::default(),
            prompt_config: PromptConfig::default(),
            ledger_opener: default_ledger_opener(),
            memory_config,
            replies,
            roster_tx,
            segments,
            current_turn: None,
            mcp_config: crate::McpConfig::default(),
            computer_use: Arc::default(),
            config_persistence: None,
            provider_config: provider_config.clone(),
            agent_terminal_sent: false,
            extraction_tasks: Vec::new(),
            head_start: None,
            conversation_history: crate::conversation::ConversationHistory::default(),
            snip: handle.snip.clone(),
            agents_config: crate::config::AgentsConfig::default(),
            files_config: initial_files_config(),
            tool_deps: crate::agent_tools::toolbox::ToolDeps::new(Arc::clone(&secrets_for_tools)),
            workers: None,
            turn_kind: TurnKind::User,
            composing: false,
            report_due: None,
            worker_block: None,
        };
        (actor, handle)
    }

    /// Test-only constructor: builds an actor around a pre-built
    /// `ProviderRegistry` (typically one carrying a `MockProvider`
    /// override, see `hamnava_llm::ProviderRegistry::with_override`)
    /// instead of constructing real network-backed providers. Defaults
    /// the platform backend to a `NullBackend` (no screen capture) --
    /// tests that need to exercise `attach_screen` use
    /// [`Self::with_registry_and_platform`] instead.
    #[cfg(test)]
    #[must_use]
    fn with_registry(
        event_capacity: usize,
        secrets: Arc<dyn SecretStore>,
        registry: ProviderRegistry,
    ) -> (Self, SessionHandle) {
        Self::with_registry_and_platform(
            event_capacity,
            secrets,
            registry,
            Arc::new(hamnava_platform::NullBackend::new(
                "test: no platform backend configured",
            )),
        )
    }

    /// Test-only constructor: like [`Self::with_registry`], but also
    /// takes an explicit platform backend, so tests can control what
    /// `attach_screen` sees (a working capturer, `None`, ...). Memory
    /// extraction defaults to *disabled* here — existing tests built
    /// against this constructor predate the extraction pass and script
    /// exactly one `MockProvider` response per `SubmitPrompt`; enabling
    /// extraction by default would make those tests panic on
    /// `MockProvider`'s "called with an empty script" guard the moment
    /// a second, unscripted `complete()` call fired in the background.
    /// Tests that specifically exercise memory wiring use
    /// [`Self::with_registry_platform_and_memory`] instead.
    #[cfg(test)]
    #[must_use]
    fn with_registry_and_platform(
        event_capacity: usize,
        secrets: Arc<dyn SecretStore>,
        registry: ProviderRegistry,
        platform: Arc<dyn PlatformBackend>,
    ) -> (Self, SessionHandle) {
        Self::with_registry_platform_and_memory(
            event_capacity,
            secrets,
            registry,
            platform,
            MemoryConfig {
                enabled: false,
                ..MemoryConfig::default()
            },
        )
    }

    /// Test-only constructor: like [`Self::with_registry_and_platform`],
    /// but also takes an explicit `MemoryConfig`, for tests that
    /// exercise the post-response extraction-pass wiring itself.
    #[cfg(test)]
    #[must_use]
    fn with_registry_platform_and_memory(
        event_capacity: usize,
        secrets: Arc<dyn SecretStore>,
        registry: ProviderRegistry,
        platform: Arc<dyn PlatformBackend>,
        memory_config: MemoryConfig,
    ) -> (Self, SessionHandle) {
        let (command_tx, command_rx) = mpsc::channel(32);
        let (abort_tx, abort_rx) = mpsc::channel(1);
        let (event_tx, _initial_receiver) = broadcast::channel(event_capacity);
        let (stream_done_tx, stream_done_rx) = mpsc::channel(1);
        let (replies, reply_rx) = watch::channel(ReplyLifecycle::Idle);
        let (roster_tx, roster_rx) = watch::channel(Vec::new());
        let (segments, _) = broadcast::channel::<ReplySegment>(64);

        let handle = SessionHandle {
            commands: command_tx,
            abort: abort_tx,
            events: event_tx.clone(),
            snip: SnipSlot::new(),
            replies: reply_rx,
            roster: roster_rx,
            segments: segments.clone(),
        };
        let secrets_for_tools = Arc::clone(&secrets);
        let actor = Self {
            commands: command_rx,
            abort: abort_rx,
            events: event_tx,
            state: SessionState::Idle,
            registry,
            secrets,
            platform,
            stream_done_tx,
            stream_done_rx,
            inflight: None,
            active_injector: None,
            agent_rx: None,
            agent_decisions: None,
            agent_answers: None,
            pending_question: None,
            pending_action: None,
            agent_config: AgentConfig::default(),
            prompt_config: PromptConfig::default(),
            ledger_opener: default_ledger_opener(),
            memory_config,
            replies,
            roster_tx,
            segments,
            current_turn: None,
            mcp_config: crate::McpConfig::default(),
            computer_use: Arc::default(),
            config_persistence: None,
            provider_config: ProviderConfig::default(),
            agent_terminal_sent: false,
            extraction_tasks: Vec::new(),
            head_start: None,
            conversation_history: crate::conversation::ConversationHistory::default(),
            snip: handle.snip.clone(),
            agents_config: crate::config::AgentsConfig::default(),
            files_config: initial_files_config(),
            tool_deps: crate::agent_tools::toolbox::ToolDeps::new(Arc::clone(&secrets_for_tools)),
            workers: None,
            turn_kind: TurnKind::User,
            composing: false,
            report_due: None,
            worker_block: None,
        };
        (actor, handle)
    }

    /// Runs the actor's select loop until `CoreCommand::Shutdown` is
    /// received or the command channel closes. The abort channel is polled
    /// first on every iteration (`select!`'s `biased;`), so an `Abort`
    /// never waits behind a queued command — see `DESIGN_Core.md` §5.2 and
    /// SEC-34's 100 ms abort budget.
    pub async fn run(mut self) {
        loop {
            tokio::select! {
                biased;

                Some(()) = self.abort.recv() => {
                    self.cancel_turn().await;
                }
                command = self.commands.recv() => {
                    match command {
                        None | Some(CoreCommand::Shutdown) => break,
                        Some(CoreCommand::Abort) => self.cancel_turn().await,
                        Some(
                            command @ (CoreCommand::StopWorker { .. }
                            | CoreCommand::StopAllWorkers
                            | CoreCommand::DismissWorker { .. }),
                        ) => self.handle_worker_command(&command).await,
                        Some(CoreCommand::ConfirmAction {
                            action_id,
                            decision,
                            always_allow,
                        }) if self.is_worker_card(action_id) => {
                            self.decide_worker_card(action_id, decision, always_allow)
                                .await;
                        }
                        Some(
                            command @ (CoreCommand::SubmitPrompt { .. }
                            | CoreCommand::SubmitReviewedPrompt { .. }),
                        ) => {
                            // A prompt is never refused as Busy because of a
                            // report turn: that turn gives way, and its
                            // reports ride along with the prompt.
                            self.give_way_to_the_user().await;
                            self.handle_command(&command);
                            self.after_user_prompt().await;
                        }
                        Some(command) => {
                            self.handle_command(&command);
                            // A provider or config change may have to stop
                            // the workers; that needs the supervisor's reply.
                            self.flush_worker_block().await;
                        }
                    }
                }
                Some(outcome) = self.stream_done_rx.recv() => {
                    self.finish_stream(outcome).await;
                }
                msg = next_agent_msg(&mut self.agent_rx) => {
                    self.handle_agent_msg(msg).await;
                }
                event = next_worker_event(&mut self.workers) => {
                    self.handle_worker_event(event);
                }
                () = report_timer(self.report_due) => {
                    self.report_due = None;
                    self.maybe_start_report_turn();
                }
            }
        }
        if self.inflight.is_some() {
            self.cancel_turn().await;
        } else {
            self.current_turn = None;
            self.replies.send_replace(ReplyLifecycle::Idle);
        }
        if let Some(head_start) = self.head_start.take() {
            head_start.cancel().await;
        }
        self.shut_down_workers().await;
        for task in self.extraction_tasks.drain(..) {
            task.abort();
            let _ = task.await;
        }
    }

    /// Sets the background worker limits from `config.agents`.
    #[must_use]
    pub const fn with_agents_config(mut self, agents_config: crate::config::AgentsConfig) -> Self {
        self.agents_config = agents_config;
        self
    }

    /// Lets web search go through the Hamnava proxy while credits are on.
    #[must_use]
    pub fn with_search_proxy(mut self, proxy: crate::SearchProxy) -> Self {
        self.tool_deps.search_proxy = Some(proxy);
        self
    }

    /// Sets the granted folders from `config.files`. With a saved config
    /// (see [`Self::with_config_persistence`]) the saved folders are reread
    /// at every spawn instead.
    #[must_use]
    pub fn with_files_config(mut self, files_config: crate::FilesConfig) -> Self {
        self.files_config = files_config;
        self
    }

    /// The supervisor's handle, starting it on first use with the current
    /// ledger, secrets, MCP and memory settings.
    fn worker_handle(&mut self) -> SupervisorHandle {
        if let Some(workers) = &self.workers {
            return workers.handle.clone();
        }
        let (handle, events, join) = crate::agents::supervisor::start(SupervisorDeps {
            ledger_opener: Arc::clone(&self.ledger_opener),
            secrets: Arc::clone(&self.secrets),
            mcp_config: self.mcp_config.clone(),
            config_persistence: self.config_persistence.clone(),
            memory_enabled: self.memory_config.enabled,
            config: self.agents_config,
            files: self.files_config.clone(),
            tools: self.tool_deps.clone(),
            credits: self.provider_config.credits_enabled,
        });
        self.workers = Some(Workers {
            handle: handle.clone(),
            events,
            join,
            approvals: crate::agents::approvals::ApprovalQueue::default(),
            reports: crate::agents::reports::ReportQueue::default(),
            held: Vec::new(),
            delivered: crate::agents::reports::DeliveredReports::default(),
            window_from: None,
            report_failed: false,
            retry_blocked: false,
            roster: std::collections::BTreeMap::new(),
        });
        handle
    }

    /// The supervisor for a main-agent turn, and the roster, unread reports
    /// and (for a user turn with `circled_workers`) circled workers the
    /// turn starts with.
    /// The supervisor, the team context and, for a report turn, the goal
    /// that replaces the (empty) prompt.
    fn team_for_turn(
        &mut self,
        kind: TurnKind,
        circled_workers: bool,
    ) -> (SupervisorHandle, String, Option<String>) {
        let supervisor = self.worker_handle();
        let circled = self.circled_context(circled_workers && kind == TurnKind::User);
        let Some(workers) = self.workers.as_mut() else {
            return (supervisor, circled, None);
        };
        match kind {
            TurnKind::User => {
                let team = workers.take_team_context();
                let context = crate::agents::reports::join_blocks(&[&team, &circled]);
                (supervisor, context, None)
            }
            TurnKind::Report => {
                let (context, goal) = workers.take_report_turn();
                (supervisor, context, Some(goal))
            }
        }
    }

    /// Sends the roster mirror to [`SessionHandle::workers`] readers.
    fn publish_roster(&self) {
        let roster = self
            .workers
            .as_ref()
            .map(|workers| workers.roster.values().cloned().collect())
            .unwrap_or_default();
        self.roster_tx.send_replace(roster);
    }

    async fn handle_worker_command(&mut self, command: &CoreCommand) {
        // With no supervisor there are no workers to stop.
        let Some(workers) = self.workers.as_mut() else {
            return;
        };
        let result = match command {
            CoreCommand::StopWorker { id } => workers.handle.stop(*id).await,
            CoreCommand::StopAllWorkers => workers.handle.stop_all().await,
            CoreCommand::DismissWorker { id } => {
                workers.roster.remove(id);
                workers.delivered.forget(*id);
                workers.handle.dismiss(*id).await
            }
            _ => Ok(()),
        };
        self.publish_roster();
        if let Err(error) = result {
            tracing::debug!(%error, "worker command refused");
        }
    }

    fn handle_worker_event(&mut self, event: Option<SupervisorEvent>) {
        let Some(workers) = self.workers.as_mut() else {
            return;
        };
        let Some(event) = event else {
            // The supervisor ended; forget it so the arm stops polling.
            tracing::warn!("the worker supervisor stopped");
            self.workers = None;
            self.publish_roster();
            return;
        };
        let core = match event {
            SupervisorEvent::Spawned(worker) => {
                workers.roster.insert(worker.id, worker.clone());
                CoreEvent::WorkerSpawned { worker }
            }
            SupervisorEvent::Status { id, status } => {
                if let Some(entry) = workers.roster.get_mut(&id) {
                    entry.status = status;
                }
                CoreEvent::WorkerStatusChanged { id, status }
            }
            SupervisorEvent::Tasks { id, tasks } => {
                if let Some(entry) = workers.roster.get_mut(&id) {
                    entry.tasks.clone_from(&tasks);
                }
                CoreEvent::WorkerTasksChanged { id, tasks }
            }
            SupervisorEvent::Approval(approval) => {
                workers.approvals.push(approval);
                self.offer_worker_card();
                return;
            }
            SupervisorEvent::ReportsRead(ids) => {
                let read = workers.reports.take_read(&ids);
                workers.delivered.remember(read);
                return;
            }
            SupervisorEvent::Ended(finished) => {
                workers.approvals.remove_worker(finished.worker);
                workers.window_from = Some(tokio::time::Instant::now());
                workers.retry_blocked = false;
                let summary = finished
                    .report
                    .as_ref()
                    .map(|r| r.summary.clone())
                    .or_else(|| finished.reason.clone())
                    .unwrap_or_default();
                let event = CoreEvent::WorkerEnded {
                    id: finished.worker,
                    name: finished.name.clone(),
                    status: finished.status,
                    summary,
                };
                workers.reports.push(finished);
                event
            }
        };
        let ended = matches!(core, CoreEvent::WorkerEnded { .. });
        // Published before the event so a window that hears the event and
        // then asks for the roster sees it.
        self.publish_roster();
        let _ = self.events.send(core);
        if ended {
            // The ended worker's card may have been the one showing.
            self.offer_worker_card();
            self.arm_report_turn();
        }
    }

    /// Looks again at starting a report turn once the batching window after
    /// the newest report has passed. Only arms a timer: the turn itself
    /// starts from the select loop, never in the middle of another step.
    fn arm_report_turn(&mut self) {
        let Some(workers) = &self.workers else { return };
        if workers.reports.is_empty() || workers.retry_blocked {
            return;
        }
        let now = tokio::time::Instant::now();
        let due = workers
            .window_from
            .map_or(now, |at| at + REPORT_BATCH_WINDOW)
            .max(now);
        self.report_due = Some(due);
    }

    /// Starts a report turn if reports wait and nothing has a better claim
    /// on the session: no turn of the user's, no card, no prompt being
    /// composed. Whatever is in the way re-arms the timer when it clears.
    fn maybe_start_report_turn(&mut self) {
        let Some(workers) = &self.workers else { return };
        let window_open = workers
            .window_from
            .is_some_and(|at| tokio::time::Instant::now() < at + REPORT_BATCH_WINDOW);
        if window_open {
            self.arm_report_turn();
            return;
        }
        if workers.reports.is_empty()
            || workers.retry_blocked
            || !workers.approvals.is_empty()
            || self.composing
            || self.state != SessionState::Idle
            || self.inflight.is_some()
            || self.pending_action.is_some()
            || self.pending_question.is_some()
        {
            return;
        }
        if let Err(error) = self.start_agent_run("", false, false, TurnKind::Report) {
            tracing::warn!(%error, "report turn could not start");
            if let Some(workers) = self.workers.as_mut() {
                workers.retry_blocked = true;
            }
        }
    }

    /// Cancels a report turn in flight so the user's prompt can start; its
    /// reports go back to the front of the queue and ride along with it.
    async fn give_way_to_the_user(&mut self) {
        if self.turn_kind != TurnKind::Report || self.inflight.is_none() {
            return;
        }
        // Giving way is not a failure the user needs to hear about.
        self.agent_terminal_sent = true;
        self.cancel_turn().await;
        if let Some(workers) = self.workers.as_mut() {
            workers.retry_blocked = false;
        }
    }

    /// After a prompt was handled. Refused before its turn started, the
    /// worker card it withdrew comes back. Accepted, in chat or agent mode,
    /// the user has spoken, so report turns may start workers again.
    async fn after_user_prompt(&mut self) {
        if self.inflight.is_none() {
            self.offer_worker_card();
            return;
        }
        if let Some(workers) = &self.workers {
            if let Err(error) = workers.handle.note_user_turn().await {
                tracing::debug!(%error, "worker supervisor unavailable");
            }
        }
    }

    /// The user turn of a chat-mode prompt, with the roster, any unread
    /// reports and any circled workers ahead of it as data. No supervisor,
    /// no context.
    fn chat_user_turn(&mut self, text: &str, circled_workers: bool) -> String {
        let turn = self.conversation_history.prompt_with(text);
        let team = self
            .workers
            .as_mut()
            .map(Workers::take_team_context)
            .unwrap_or_default();
        let circled = self.circled_context(circled_workers);
        let context = crate::agents::reports::join_blocks(&[&team, &circled]);
        if context.is_empty() {
            turn
        } else {
            format!("{context}\n\n{turn}")
        }
    }

    /// Takes the workers the user circled, when `take`, and names them for
    /// the main agent against the roster mirror. Empty when none.
    fn circled_context(&self, take: bool) -> String {
        if !take {
            return String::new();
        }
        let circled = self.snip.take_circled();
        let roster: Vec<_> = self
            .workers
            .as_ref()
            .map(|workers| workers.roster.values().cloned().collect())
            .unwrap_or_default();
        crate::agents::reports::circled_block(&roster, &circled)
    }

    /// Settles a report turn that ended: its reports are dropped when it
    /// completed, or queued again at the front when it did not.
    fn end_report_turn(&mut self, completed: bool) {
        if self.turn_kind != TurnKind::Report {
            return;
        }
        self.turn_kind = TurnKind::User;
        let Some(workers) = self.workers.as_mut() else {
            return;
        };
        let held = std::mem::take(&mut workers.held);
        if completed && !workers.report_failed {
            workers.delivered.remember(held);
            return;
        }
        workers.reports.requeue_front(held);
        workers.retry_blocked = true;
    }

    /// Shows the oldest waiting worker approval, but only while the session
    /// is idle with no card or question of its own: the foreground turn
    /// always comes first.
    fn offer_worker_card(&mut self) {
        if self.state != SessionState::Idle
            || self.pending_action.is_some()
            || self.pending_question.is_some()
        {
            return;
        }
        let Some(approval) = self.workers.as_mut().and_then(|w| w.approvals.show_next()) else {
            return;
        };
        let event = CoreEvent::ConfirmRequested {
            action_id: approval.action_id,
            summary: approval.summary.clone(),
            risk: approval.risk,
            details: approval.details.clone(),
            computer_use: false,
            worker: Some(crate::event::WorkerLabel {
                id: approval.worker,
                name: approval.name.clone(),
            }),
            steps: Box::default(),
        };
        let _ = self.events.send(event);
    }

    /// Makes room for the user's prompt, or refuses it as `Busy` while a
    /// turn runs. The user comes first: a worker card on screen goes back
    /// in line and returns when the session is idle again; the state
    /// changes the prompt makes clear it from the screen.
    /// Starts preparing the turn the user has begun to speak, unless a turn
    /// is running or a preparation is already waiting.
    fn begin_head_start(&mut self) {
        if self.inflight.is_some() {
            return;
        }
        if self
            .head_start
            .as_ref()
            .is_some_and(|head_start| !head_start.is_over())
        {
            return;
        }
        self.head_start = Some(crate::head_start::HeadStart::begin(
            crate::head_start::Sources {
                ledger_opener: Arc::clone(&self.ledger_opener),
                secrets: Arc::clone(&self.secrets),
                mcp_config: self.mcp_config.clone(),
                config_persistence: self.config_persistence.clone(),
                chat: self.head_start_chat(),
            },
        ));
    }

    /// The region the user circled for this turn, with its spot on the
    /// monitor whether or not pointing is supported.
    fn snip_for_turn(
        &self,
        attach_snip: bool,
        kind: TurnKind,
    ) -> (
        Option<hamnava_llm::ImagePayload>,
        Option<crate::ImagePlacement>,
    ) {
        if !attach_snip || kind != TurnKind::User {
            return (None, None);
        }
        match self.snip.take_placed() {
            Some((image, placement)) => (Some(image), placement),
            None => (None, None),
        }
    }

    /// What the first model request of a user's turn is opened from, when
    /// a provider is available.
    fn head_start_chat(&self) -> Option<crate::head_start::ChatSource> {
        // An early request on starter credits holds a reservation from the
        // moment it opens, and nothing yet expires one that leaks. Two open
        // reservations block chat, so a leak could lock the user out. Not
        // opened early on that route until stale reservations are swept.
        if self.provider_config.credits_enabled {
            return None;
        }
        let provider = self.registry.active_provider().ok()?;
        let builtin_never =
            crate::agent_run::hidden_builtin_tools(self.platform.as_ref(), Vec::new());
        let system_prompt = crate::prompt::agent_system_prompt_for(
            role_for(TurnKind::User),
            &self.prompt_config,
            &builtin_never,
        );
        Some(crate::head_start::ChatSource {
            provider,
            system_prompt,
            builtin_never,
        })
    }

    /// Takes the preparation made for this turn, if one is still waiting.
    /// Only a user's turn is prepared for; a report turn has another role.
    fn claim_head_start(&mut self, kind: TurnKind) -> Option<crate::head_start::Claimed> {
        if kind != TurnKind::User {
            return None;
        }
        self.head_start.take()?.claim()
    }

    fn claim_turn(&mut self) -> Result<(), crate::PromptSubmissionError> {
        if self.inflight.is_some() {
            return Err(crate::PromptSubmissionError::Busy);
        }
        if let Some(workers) = self.workers.as_mut() {
            workers.approvals.withdraw();
        }
        Ok(())
    }

    /// Whether `action_id` is the worker card on screen.
    fn is_worker_card(&self, action_id: ActionId) -> bool {
        self.workers
            .as_ref()
            .is_some_and(|w| w.approvals.showing() == Some(action_id))
    }

    /// Passes the user's decision on the worker card to its worker, then
    /// shows the next waiting card, if any.
    async fn decide_worker_card(
        &mut self,
        action_id: ActionId,
        decision: ConfirmDecision,
        always_allow: bool,
    ) {
        let Some(workers) = self.workers.as_mut() else {
            return;
        };
        if workers.approvals.resolve(action_id).is_none() {
            return;
        }
        let approved = matches!(decision, ConfirmDecision::Approve);
        workers.window_from = Some(tokio::time::Instant::now());
        if let Err(error) = workers
            .handle
            .decide(action_id, approved, always_allow && approved)
            .await
        {
            tracing::debug!(%error, "worker decision not delivered");
        }
        self.offer_worker_card();
        self.arm_report_turn();
    }

    /// Stops every worker and waits for the supervisor, so no worker task
    /// outlives the session and no ledger row is left pending.
    async fn shut_down_workers(&mut self) {
        let Some(workers) = self.workers.take() else {
            return;
        };
        if let Err(error) = workers.handle.shutdown().await {
            tracing::debug!(%error, "worker supervisor already stopped");
        }
        let mut join = workers.join;
        if tokio::time::timeout(WORKER_SHUTDOWN_BUDGET, &mut join)
            .await
            .is_err()
        {
            tracing::warn!("worker supervisor did not stop in time; aborting it");
            join.abort();
            let _ = join.await;
        }
    }

    /// Sets the agent limits and availability from `config.agent`.
    #[must_use]
    pub const fn with_agent_config(mut self, agent_config: AgentConfig) -> Self {
        self.agent_config = agent_config;
        self
    }

    /// Sets the user-editable prompt parts from `config.prompt`.
    #[must_use]
    pub fn with_prompt_config(mut self, prompt_config: PromptConfig) -> Self {
        self.prompt_config = prompt_config;
        self
    }

    /// Configures the local servers used only in agent runs.
    #[must_use]
    pub fn with_mcp_config(mut self, config: crate::McpConfig) -> Self {
        self.mcp_config = config;
        self
    }

    /// Shares the settings writer gate for explicit MCP permission persistence.
    #[must_use]
    pub fn with_config_persistence(
        mut self,
        path: std::path::PathBuf,
        gate: Arc<tokio::sync::Mutex<()>>,
    ) -> Self {
        self.config_persistence = Some((path, gate));
        self
    }

    /// Registers the injector the agent run now starting will drive, so
    /// `Abort` can release whatever it holds. Replaces any earlier one.
    pub fn attach_agent_injector(&mut self, injector: ActiveInjector) {
        self.active_injector = Some(injector);
    }

    async fn cancel_turn(&mut self) {
        let report_agent_abort = self.agent_rx.is_some() && !self.agent_terminal_sent;
        // Stop the producer before cleanup so a cancelled chord cannot re-press keys.
        if let Some(handle) = self.inflight.take() {
            handle.abort();
            let _ = handle.await;
        }
        // Key-ups go first: a modifier left held outlives the agent and
        // hijacks the user's next keystroke.
        if let Some(injector) = self.active_injector.take() {
            match tokio::time::timeout(ABORT_RELEASE_BUDGET, async {
                let release = injector.release_held_modifiers().await;
                let close = injector.shutdown().await;
                release.and(close)
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "failed to release held modifiers during abort");
                }
                Err(_) => tracing::warn!("releasing held modifiers during abort timed out"),
            }
        }
        if report_agent_abort {
            let _ = self
                .events
                .send(agent_failure("Agent run was stopped.".into()));
        }
        self.reset_agent_run();
        // A stopped report turn's reports are queued again, not lost.
        self.end_report_turn(false);
        self.current_turn = None;
        self.replies.send_replace(ReplyLifecycle::Idle);
        self.apply(TransitionEvent::Abort);
        if let Some(handle) = self.inflight.take() {
            handle.abort();
            let _ = handle.await;
        }
        self.reconcile_credits_session().await;
    }

    /// Forgets the agent run's channels. Dropping the receiver is what
    /// guarantees an aborted run delivers nothing further.
    fn reset_agent_run(&mut self) {
        self.agent_rx = None;
        self.agent_decisions = None;
        self.agent_answers = None;
        self.pending_question = None;
        self.pending_action = None;
        self.agent_terminal_sent = false;
        self.active_injector = None;
    }

    async fn handle_agent_msg(&mut self, msg: Option<RunMsg>) {
        match msg {
            Some(RunMsg::Transition(ev)) => self.apply(ev),
            Some(RunMsg::Event(event)) => {
                if matches!(
                    event,
                    CoreEvent::ResponseComplete { .. } | CoreEvent::Failed { .. }
                ) {
                    self.agent_terminal_sent = true;
                }
                if matches!(event, CoreEvent::Failed { .. }) && self.turn_kind == TurnKind::Report {
                    if let Some(workers) = self.workers.as_mut() {
                        workers.report_failed = true;
                    }
                }
                if let CoreEvent::ConfirmRequested { action_id, .. } = &event {
                    self.pending_action = Some(*action_id);
                }
                if let CoreEvent::QuestionAsked { action_id, .. } = &event {
                    self.pending_question = Some(*action_id);
                }
                let _ = self.events.send(event);
            }
            // `None`: the run's task died without saying so; treat it the
            // same, so the session can never be left stuck mid-run.
            Some(RunMsg::Finished) | None => {
                if !self.agent_terminal_sent {
                    tracing::error!("agent task exited without a terminal result");
                    let _ = self.events.send(agent_failure(
                        "The agent run ended unexpectedly. Please try again.".into(),
                    ));
                    self.agent_terminal_sent = true;
                }
                if msg.is_none() {
                    // A panic/drop can bypass the producer's cleanup. Close owned
                    // input here as on Abort, without emitting another terminal event.
                    self.cancel_turn().await;
                    return;
                }
                if let Some(handle) = self.inflight.take() {
                    let _ = handle.await;
                }
                self.reset_agent_run();
                self.end_report_turn(true);
                self.arm_report_turn();
                self.reconcile_credits_session().await;
                let ev = if self.state == SessionState::Agent(AgentState::Done) {
                    TransitionEvent::ResponseFinished
                } else {
                    TransitionEvent::Abort
                };
                if self.state != SessionState::Idle {
                    self.apply(ev);
                }
            }
        }
    }

    fn handle_confirm_action(
        &mut self,
        action_id: ActionId,
        decision: ConfirmDecision,
        always_allow: bool,
    ) {
        if self.pending_action != Some(action_id) {
            tracing::warn!("ignoring a confirm for an action that is not pending");
            return;
        }
        self.pending_action = None;
        if let Some(decisions) = &self.agent_decisions {
            let _ = decisions.try_send((
                matches!(decision, ConfirmDecision::Approve),
                always_allow && matches!(decision, ConfirmDecision::Approve),
            ));
        }
    }

    /// The input session a turn drives, attached so `Abort` can release it.
    /// A report turn has no hands on the desktop and no screen to see.
    fn injector_for_turn(&mut self, kind: TurnKind) -> Option<ActiveInjector> {
        let injector = (kind == TurnKind::User)
            .then(|| self.platform.injector())
            .flatten()
            .map(|inner| Arc::new(hamnava_agent::TaggedInjector::new(inner)));
        if let Some(injector) = &injector {
            self.attach_agent_injector(Arc::clone(injector));
        }
        injector
    }

    /// What a run's file, document and web tools start from.
    fn run_tools(
        &self,
    ) -> (
        crate::agent_tools::toolbox::ToolDeps,
        crate::agent_tools::toolbox::ToolSettings,
    ) {
        let settings = crate::agent_tools::toolbox::ToolSettings {
            files: self.files_config.clone(),
            search: crate::SearchConfig::default(),
            credits: self.provider_config.credits_enabled,
        };
        (self.tool_deps.clone(), settings)
    }

    /// Starts an agent run for `goal`. The actor stays free to hear
    /// `Abort`: the run is a task, and only its messages come back here.
    fn start_agent_run(
        &mut self,
        goal: &str,
        attach_snip: bool,
        circled_workers: bool,
        kind: TurnKind,
    ) -> Result<(), crate::PromptSubmissionError> {
        use crate::PromptSubmissionError;
        let provider = self
            .registry
            .active_provider()
            .map_err(|_| PromptSubmissionError::ProviderUnavailable)?;
        let find_provider = crate::agent_tools::find::configured_provider(
            &self.provider_config,
            provider_map::to_core_provider_id(provider.id()),
            Arc::clone(&self.secrets),
        )
        .map_err(|err| {
            self.emit_failed(&err);
            PromptSubmissionError::ProviderUnavailable
        })?;

        self.apply(TransitionEvent::PromptSubmitted);
        self.apply(TransitionEvent::PreparationComplete);
        self.apply(TransitionEvent::InferenceStreaming);
        self.apply(TransitionEvent::AgentModeEntered);

        self.turn_kind = kind;
        let injector = self.injector_for_turn(kind);
        let (tx, rx) = mpsc::channel(32);
        let (decide_tx, decide_rx) = mpsc::channel(1);
        self.agent_rx = Some(rx);
        self.agent_decisions = Some(decide_tx);
        let (answer_tx, answer_rx) = mpsc::channel(1);
        self.agent_answers = Some(answer_tx);

        let opener = Arc::clone(&self.ledger_opener);
        let secrets = Arc::clone(&self.secrets);
        let platform = Arc::clone(&self.platform);
        let limits = self.agent_config;
        let memory_enabled = self.memory_config.enabled;
        let mcp_config = self.mcp_config.clone();
        let config_persistence = self.config_persistence.clone();
        let prompt = self.prompt_config.clone();
        let computer_use = Arc::clone(&self.computer_use);
        let (supervisor, team_context, report_goal) = self.team_for_turn(kind, circled_workers);
        let (tools, tool_settings) = self.run_tools();
        let head_start = self.claim_head_start(kind);
        let goal = report_goal.unwrap_or_else(|| goal.to_string());
        let role = role_for(kind);
        let (snip, snip_region) = self.snip_for_turn(attach_snip, kind);
        self.inflight = Some(tokio::spawn(async move {
            let cleanup = injector.clone();
            // The user spoke: report turns may start workers again.
            if kind == TurnKind::User {
                if let Err(error) = supervisor.note_user_turn().await {
                    tracing::debug!(%error, "worker supervisor unavailable");
                }
            }
            let (conn, ahead) = crate::head_start::resources(head_start, &opener, &secrets).await;
            match conn {
                Ok(conn) => {
                    let run = AgentRun {
                        provider,
                        find_provider,
                        injector,
                        platform,
                        secrets,
                        conn,
                        goal,
                        limits,
                        memory_enabled,
                        mcp_config,
                        config_persistence,
                        prompt,
                        computer_use,
                        snip,
                        snip_region,
                        role,
                        supervisor: Some(supervisor),
                        team_context,
                        tools,
                        tool_settings,
                        ahead,
                    };
                    report_agent_end(&tx, drive(run, tx.clone(), decide_rx, answer_rx).await).await;
                }
                Err(err) => {
                    let correlation_id = CorrelationId::new();
                    tracing::error!(?correlation_id, %err, "agent ledger could not be opened");
                    let _ = tx
                        .send(RunMsg::Event(CoreEvent::Failed {
                            correlation_id,
                            kind: crate::types::ErrorKind::Refused,
                            user_message: "Agent mode could not open its audit log, so it did \
                                           not start."
                                .to_string(),
                        }))
                        .await;
                }
            }
            if let Some(injector) = cleanup {
                if let Err(error) = injector.shutdown().await {
                    tracing::warn!(%error, "input session cleanup failed");
                }
            }
            let _ = tx.send(RunMsg::Finished).await;
        }));
        Ok(())
    }

    /// Reconciles a provider-path sign-out without waiting for Settings.
    async fn reconcile_credits_session(&mut self) {
        use hamnava_secrets::SecretKey;
        if !self.provider_config.credits_enabled {
            return;
        }
        let secrets = self.secrets.clone();
        let stored =
            tokio::task::spawn_blocking(move || secrets.get(SecretKey::AccountSession)).await;
        if !matches!(stored, Ok(Ok(None))) {
            return;
        }

        let mut next = crate::config::Config {
            provider: self.provider_config.clone(),
            agent: self.agent_config,
            memory: self.memory_config,
            prompt: self.prompt_config.clone(),
            mcp: self.mcp_config.clone(),
            ..crate::config::Config::default()
        };
        next.provider.credits_enabled = false;
        if let Some((path, gate)) = self.config_persistence.clone() {
            let _writer = gate.lock().await;
            let secrets = self.secrets.clone();
            // Recheck under the writer gate so a newly signed-in session wins.
            let saved =
                tokio::task::spawn_blocking(move || -> Result<_, crate::error::ConfigError> {
                    if !matches!(secrets.get(SecretKey::AccountSession), Ok(None)) {
                        return Ok(None);
                    }
                    let mut config = crate::load_config(&path)?;
                    config.provider.credits_enabled = false;
                    crate::save_config(&path, &config)?;
                    Ok(Some(config))
                })
                .await;
            match saved {
                Ok(Ok(Some(config))) => next = config,
                Ok(Ok(None)) => return,
                _ => tracing::warn!("could not persist disabled starter credits"),
            }
        }
        // Rebuild even if the selected fallback is unavailable: never leave
        // the live registry pointed at a signed-out Credits provider.
        self.apply_config(&next);
        // Credits ending outranks the provider change it also causes.
        self.worker_block = Some(CREDITS_BLOCK);
        self.flush_worker_block().await;
        let _ = self.events.send(CoreEvent::CreditsDisabled);
    }

    async fn finish_stream(&mut self, outcome: StreamOutcome) {
        let StreamOutcome::Finished {
            message_id,
            completion,
            extraction_input,
        } = outcome;
        if self.current_turn != Some(message_id) {
            return;
        }
        self.current_turn = None;
        if let Some(handle) = self.inflight.take() {
            let _ = handle.await;
        }
        self.apply(TransitionEvent::ResponseFinished);
        self.replies
            .send_replace(completion.map_or(ReplyLifecycle::Idle, ReplyLifecycle::Completed));
        self.reconcile_credits_session().await;
        if let Some(input) = extraction_input {
            self.conversation_history
                .push_exchange(input.user_turn.clone(), input.response_text.clone());
            if self.memory_config.enabled {
                self.spawn_extraction_pass(input);
            }
        }
    }

    /// Spawns the post-response memory extraction pass in the
    /// background — never awaited inline here, so a slow (or, per the
    /// current sandbox's environment, network-blocked) extraction call
    /// never delays the actor's own responsiveness. A failed extraction
    /// pass is logged at `warn` and otherwise dropped: it must never
    /// fail the conversation that triggered it (`DESIGN_Core.md`'s
    /// memory section treats extraction as strictly best-effort).
    fn spawn_extraction_pass(&mut self, input: ExtractionInput) {
        // Keep the JoinHandle per this crate's concurrency rule, rather
        // than a bare `tokio::spawn(...)` whose handle is immediately
        // dropped. A `Vec`, pruned opportunistically, because a second
        // prompt (and its own extraction pass) can start before an
        // earlier extraction pass finishes — see the field's doc
        // comment on why this isn't a single `Option` slot like
        // `inflight`.
        self.extraction_tasks.retain(|h| !h.is_finished());

        let secrets = Arc::clone(&self.secrets);
        let events = self.events.clone();
        let handle = tokio::spawn(async move {
            let transcript = format!(
                "User: {}\nAssistant: {}",
                input.user_turn, input.response_text
            );
            match crate::memory_extraction::run_memory_extraction(
                input.provider.as_ref(),
                &secrets,
                &transcript,
            )
            .await
            {
                Ok(outcome) => {
                    let _ = events.send(CoreEvent::MemoryWritten {
                        nodes: outcome.nodes_written,
                        tentative: outcome.tentative,
                    });
                }
                Err(err) => {
                    tracing::warn!(%err, "memory extraction pass failed");
                }
            }
        });
        self.extraction_tasks.push(handle);
    }

    fn handle_command(&mut self, command: &CoreCommand) {
        // OpenPanel/ClosePanel/ConfirmAction do not drive an FSM
        // transition yet — they are wired to the panel UI and the
        // policy engine in later milestones. SubmitPrompt drives its
        // own multi-step transition (see `handle_submit_prompt`); Abort,
        // SetProvider, and ReloadConfig are the other commands handled
        // here.
        match command {
            CoreCommand::SubmitPrompt {
                text,
                attach_screen,
                attach_snip,
                circled_workers,
                agent_mode,
            } => {
                // Legacy commands have no reviewed identity: they are local-only.
                // All cloud callers must use SubmitReviewedPrompt with a receipt.
                let result = self
                    .validate_reviewed_provider(ProviderId::Ollama)
                    .and_then(|()| {
                        self.handle_submit_prompt(
                            text,
                            *attach_screen,
                            *attach_snip,
                            *circled_workers,
                            *agent_mode,
                        )
                    });
                if let Err(error) = result {
                    self.emit_failed(&hamnava_llm::ProviderError::Refused(error.to_string()));
                }
            }
            CoreCommand::SubmitReviewedPrompt {
                text,
                attach_screen,
                attach_snip,
                circled_workers,
                agent_mode,
                expected_provider,
                expected_endpoint,
                receipt,
            } => {
                let result = self
                    .validate_reviewed_provider(*expected_provider)
                    .and_then(|()| {
                        if *expected_provider == ProviderId::CustomApi
                            && expected_endpoint.as_deref()
                                != Some(self.provider_config.custom_api.endpoint.as_str())
                        {
                            return Err(crate::PromptSubmissionError::ProviderChanged);
                        }
                        self.handle_submit_prompt(
                            text,
                            *attach_screen,
                            *attach_snip,
                            *circled_workers,
                            *agent_mode,
                        )
                    });
                receipt.complete(result);
            }
            CoreCommand::Abort => {
                self.reset_agent_run();
                self.current_turn = None;
                self.replies.send_replace(ReplyLifecycle::Idle);
                if let Some(handle) = &self.inflight {
                    handle.abort();
                }
                self.apply(TransitionEvent::Abort);
            }
            CoreCommand::SetProvider { id } => self.handle_set_provider(*id),
            CoreCommand::ReloadConfig => self.handle_reload_config(),
            CoreCommand::ConfirmAction {
                action_id,
                decision,
                always_allow,
            } => self.handle_confirm_action(*action_id, *decision, *always_allow),
            CoreCommand::AnswerQuestion { action_id, answer } => {
                if self.pending_question == Some(*action_id) {
                    if let Some(answers) = &self.agent_answers {
                        if answers
                            .try_send(answer.chars().take(1000).collect())
                            .is_ok()
                        {
                            self.pending_question = None;
                        }
                    }
                }
            }
            // Shutdown and the worker commands are handled in `run`.
            CoreCommand::TurnComing => {
                tracing::info!(stage = "turn_coming", "voice progress");
                self.begin_head_start();
            }
            CoreCommand::OpenPanel { .. }
            | CoreCommand::ClosePanel
            | CoreCommand::Shutdown
            | CoreCommand::StopWorker { .. }
            | CoreCommand::StopAllWorkers
            | CoreCommand::DismissWorker { .. } => {}
            CoreCommand::SetUserComposing { composing } => {
                self.composing = *composing;
                if !composing {
                    self.arm_report_turn();
                }
            }
        }
    }

    fn handle_set_provider(&mut self, id: ProviderId) {
        // Prepared for the old settings; it closes what it started.
        self.head_start = None;
        let id = if self.provider_config.credits_enabled {
            ProviderId::Credits
        } else {
            id
        };
        let before = self.active_provider_id();
        if let Err(err) = self
            .registry
            .set_active(provider_map::to_llm_provider_id(id))
        {
            self.emit_failed(&err);
        }
        self.note_provider_change(before);
    }

    /// The provider new turns use now, if it is usable.
    fn active_provider_id(&self) -> Option<hamnava_llm::ProviderId> {
        self.registry.active_provider().ok().map(|p| p.id())
    }

    /// Workers keep the provider they were spawned with, so nothing may
    /// move them silently: once the active provider differs from
    /// `before`, every live worker is stopped.
    fn note_provider_change(&mut self, before: Option<hamnava_llm::ProviderId>) {
        if self.active_provider_id() != before && self.worker_block.is_none() {
            self.worker_block = Some(PROVIDER_BLOCK);
        }
    }

    /// Carries out a pending [`Self::worker_block`]. With no supervisor
    /// there is no worker to stop, so none is started for it.
    async fn flush_worker_block(&mut self) {
        let Some(reason) = self.worker_block.take() else {
            return;
        };
        let Some(workers) = &self.workers else { return };
        if let Err(error) = workers.handle.block_all(reason.to_string()).await {
            tracing::debug!(%error, "workers could not be blocked");
        }
    }

    fn handle_reload_config(&mut self) {
        // Prepared for the old settings; it closes what it started.
        self.head_start = None;
        let path = crate::config::config_path();
        match crate::config::load_config(&path) {
            Ok(config) => self.apply_config(&config),
            Err(err) => {
                tracing::warn!(
                    %err,
                    "ReloadConfig: failed to load config from disk, keeping previous provider registry"
                );
            }
        }
    }

    /// Swaps every live setting `ReloadConfig` is responsible for —
    /// provider registry, agent, memory, MCP and prompt — to `config`.
    fn apply_config(&mut self, config: &crate::config::Config) {
        let policy = Arc::new(
            NetPolicy::new(Some(&config.provider.openai_compat.base_url)).unwrap_or_else(|err| {
                tracing::warn!(
                    %err,
                    "configured openai_compat base URL rejected by net policy on reload"
                );
                NetPolicy::new(None).expect("the no-argument default policy is always valid")
            }),
        );
        let net = NetClient::shared().expect(
            "NetClient::shared only fails if the compiled-in rustls backend is broken, a \
             build-time invariant, not a runtime condition",
        );
        self.provider_config = config.provider.clone();
        self.agent_config = config.agent;
        self.memory_config = config.memory;
        self.mcp_config.clone_from(&config.mcp);
        self.prompt_config = config.prompt.clone();
        let before = self.active_provider_id();
        self.registry = ProviderRegistry::new(
            provider_map::to_provider_settings(&config.provider),
            provider_map::to_llm_provider_id(config.provider.effective_active()),
            net,
            policy,
            Arc::clone(&self.secrets),
        );
        self.note_provider_change(before);
    }

    /// Shared by `handle_set_provider` and `handle_submit_prompt`'s error
    /// path: turns a `ProviderError` into the curated `CoreEvent::Failed`
    /// the frontend already renders, per `DESIGN_Core.md` §10.
    fn emit_failed(&self, err: &hamnava_llm::ProviderError) {
        let correlation_id = CorrelationId::new();
        // The full error chain goes to tracing at `error`, correlated by
        // the same id the UI shows the user, per §10.
        tracing::error!(?correlation_id, %err, "provider error");
        let _ = self.events.send(CoreEvent::Failed {
            correlation_id,
            kind: classify_provider_error(err),
            user_message: curated_user_message(err),
        });
    }

    /// Drives the FSM through `Preparing` → `Inferring` → `Responding`,
    /// then spawns the streaming completion. The spawned task cannot call
    /// `self.apply(...)` — it doesn't own `&mut self` — so it signals
    /// completion back through `stream_done_tx`, a small actor-private
    /// channel `run()`'s `select!` loop polls, rather than through
    /// `CoreCommand`/`CoreEvent` (neither is the right shape for an
    /// actor-internal bookkeeping signal, and both are locked public
    /// protocol surfaces that shouldn't grow just for this).
    ///
    /// `attach_screen` capture (M4) happens inside the spawned task,
    /// after `InferenceStreaming`, rather than synchronously here before
    /// spawn: capture is `async` (portal negotiation, downscale, JPEG
    /// encode), and this method itself is not `async` -- it runs inline
    /// in `run()`'s `select!` loop. Running it there would block the
    /// actor from observing `Abort` for the whole capture, which the FSM
    /// comment above (and SEC-34's 100ms abort budget) treats as a hard
    /// requirement for anything that can take real wall-clock time.
    /// Moving it into the already-spawned task keeps `Abort` responsive
    /// exactly the way it already is for the LLM stream itself: aborting
    /// `self.inflight` cancels capture-in-progress the same way it
    /// cancels streaming-in-progress, via the same `JoinHandle::abort()`.
    fn validate_reviewed_provider(
        &self,
        expected: ProviderId,
    ) -> Result<(), crate::PromptSubmissionError> {
        use crate::PromptSubmissionError;
        if self.inflight.is_some() {
            return Err(PromptSubmissionError::Busy);
        }
        let provider = self
            .registry
            .active_provider()
            .map_err(|_| PromptSubmissionError::ProviderUnavailable)?;
        let actual = provider_map::to_core_provider_id(provider.id());
        if actual != expected {
            return Err(PromptSubmissionError::ProviderChanged);
        }
        let disclosed = match actual {
            ProviderId::Ollama => true,
            ProviderId::Anthropic => self.provider_config.anthropic.disclosure_acknowledged,
            ProviderId::OpenAiCompat => self.provider_config.openai_compat.disclosure_acknowledged,
            ProviderId::CustomApi => self.provider_config.custom_api.is_disclosed(),
            ProviderId::Credits => self.provider_config.credits_enabled,
        };
        if !disclosed {
            return Err(PromptSubmissionError::DisclosureRequired);
        }
        Ok(())
    }

    /// The pending snip, and where it sits when the reply can point into it.
    fn take_snip(
        &self,
        attach_snip: bool,
    ) -> (
        Option<hamnava_llm::ImagePayload>,
        Option<crate::ImagePlacement>,
    ) {
        let Some((image, placement)) = attach_snip.then(|| self.snip.take_placed()).flatten()
        else {
            return (None, None);
        };
        // Pointing needs an overlay and a known spot on screen to point into.
        (
            Some(image),
            placement.filter(|_| self.platform.draw_supported()),
        )
    }

    // The flags mirror `SubmitPrompt`'s wire fields one to one.
    #[allow(clippy::fn_params_excessive_bools)]
    fn handle_submit_prompt(
        &mut self,
        text: &str,
        attach_screen: bool,
        attach_snip: bool,
        circled_workers: bool,
        agent_mode: bool,
    ) -> Result<(), crate::PromptSubmissionError> {
        self.claim_turn()?;
        if agent_mode {
            return self.start_agent_run(text, attach_snip, circled_workers, TurnKind::User);
        }

        self.apply(TransitionEvent::PromptSubmitted);
        self.apply(TransitionEvent::PreparationComplete);

        let provider = match self.registry.active_provider() {
            Ok(provider) => provider,
            Err(err) => {
                self.emit_failed(&err);
                self.apply(TransitionEvent::ResponseFinished);
                return Err(crate::PromptSubmissionError::ProviderUnavailable);
            }
        };

        // Taken only once a provider is ready, so a failed submit keeps
        // the snip for the next try.
        let (snip, placement) = self.take_snip(attach_snip);
        let snipped = snip.is_some();
        let cloud = provider.data_leaves_device();
        let provider_id = provider.id();
        let events = self.events.clone();
        let segments = self.segments.clone();
        let stream_done = self.stream_done_tx.clone();
        let text = text.to_string();
        let prompt_config = self.prompt_config.clone();
        let platform = Arc::clone(&self.platform);
        let secrets = Arc::clone(&self.secrets);
        let memory_config = self.memory_config;
        let user_turn = self.chat_user_turn(&text, circled_workers);

        let message_id = MessageId::new();
        self.current_turn = Some(message_id);
        self.replies.send_replace(ReplyLifecycle::Started {
            message_id,
            started_at: std::time::Instant::now(),
        });
        self.apply(TransitionEvent::InferenceStreaming);
        self.inflight = Some(tokio::spawn(async move {
            let (image, placement) = match snip {
                Some(snip) => (Some(snip), placement),
                None => {
                    capture_screen_image(
                        attach_screen && !attach_snip,
                        platform.as_ref(),
                        &secrets,
                        &events,
                    )
                    .await
                }
            };
            let memory_context =
                retrieve_memory_context_for_turn(memory_config, &secrets, &text).await;

            let request = hamnava_llm::ChatRequest {
                system_prompt: crate::prompt::system_prompt(
                    match (&image, snipped) {
                        (None, _) => crate::prompt::Screen::None,
                        (Some(_), true) => crate::prompt::Screen::Snip {
                            pointing: placement.is_some(),
                        },
                        (Some(_), false) => crate::prompt::Screen::Full {
                            pointing: placement.is_some(),
                        },
                    },
                    &prompt_config,
                ),
                memory_context,
                user_turn: user_turn.clone(),
                image,
                // Agent mode (M6) supplies tool schemas; nothing does yet.
                tool_schema: None,
                max_tokens: 2048,
            };

            let result = run_stream(
                Arc::clone(&provider),
                provider_id,
                cloud,
                request,
                events.clone(),
                ReplyOut::new(events, segments, message_id, placement, platform.windows()),
            )
            .await;
            let completion =
                result
                    .as_ref()
                    .filter(|result| result.speech_eligible)
                    .map(|result| CompletedReply {
                        message_id: result.message_id,
                        text: result.text.clone(),
                    });
            // `send` can only fail if `run()`'s loop already exited (the
            // channel closed) — nothing to do about that here.
            let _ = stream_done
                .send(StreamOutcome::Finished {
                    message_id,
                    completion,
                    extraction_input: result.map(|result| ExtractionInput {
                        provider,
                        user_turn: text,
                        response_text: result.text,
                    }),
                })
                .await;
        }));
        Ok(())
    }

    fn apply(&mut self, ev: TransitionEvent) {
        match transition(self.state.clone(), &ev) {
            Ok(next) => {
                let from = std::mem::replace(&mut self.state, next.clone());
                // A `SendError` here only means there are currently no
                // subscribers; that's not a bug, so it's dropped rather
                // than propagated.
                let _ = self.events.send(CoreEvent::StateChanged { from, to: next });
                // Back to idle: a waiting worker card may show now, and
                // waiting reports may get their turn.
                self.offer_worker_card();
                if self.state == SessionState::Idle {
                    self.arm_report_turn();
                }
            }
            Err(err) => {
                tracing::warn!(?err, "ignored illegal FSM transition");
            }
        }
    }
}

/// Drives one `Provider::complete` call to completion, translating
/// `ChatEvent`s as they arrive into `CoreEvent`s. A free function, not a
/// method — it owns nothing from `&self`, deliberately, since it runs
/// detached from the actor in a spawned task.
///
/// Retains existing rendering/history behavior independently of normal speech eligibility.
struct StreamResult {
    message_id: MessageId,
    text: String,
    speech_eligible: bool,
}

/// A streamed reply on its way out: pointing markers cut out, the rest
/// shown, kept and cut into speakable segments that carry their cues.
struct ReplyOut {
    events: broadcast::Sender<CoreEvent>,
    segments: broadcast::Sender<ReplySegment>,
    message_id: MessageId,
    placement: Option<crate::ImagePlacement>,
    marks: crate::MarkFilter,
    segmenter: crate::ReplySegmenter,
    next_index: u32,
    cue: Option<crate::PointCue>,
    text: String,
    /// Fits cues to the real control under them, where the platform can.
    windows: Option<Box<dyn hamnava_platform::WindowManager>>,
}

impl ReplyOut {
    fn new(
        events: broadcast::Sender<CoreEvent>,
        segments: broadcast::Sender<ReplySegment>,
        message_id: MessageId,
        placement: Option<crate::ImagePlacement>,
        windows: Option<Box<dyn hamnava_platform::WindowManager>>,
    ) -> Self {
        Self {
            events,
            segments,
            message_id,
            placement,
            marks: crate::MarkFilter::default(),
            segmenter: crate::ReplySegmenter::new(),
            next_index: 0,
            cue: None,
            text: String::new(),
            windows,
        }
    }

    async fn delta(&mut self, delta: &str) {
        let pieces = self.marks.push(delta);
        self.pieces(pieces).await;
    }

    /// Snaps `shape` onto the control under it; a slow or failed lookup
    /// leaves the shape exactly where the model put it.
    async fn snap(&self, shape: &mut crate::DrawShape, monitor: hamnava_platform::MonitorBounds) {
        let (Some(windows), Some((x, y))) =
            (&self.windows, crate::reply_marks::probe(shape, monitor))
        else {
            return;
        };
        let lookup = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            windows.element_at(x, y),
        );
        if let Ok(Ok(Some(element))) = lookup.await {
            crate::reply_marks::snap(shape, monitor, element);
        }
    }

    async fn pieces(&mut self, pieces: Vec<crate::Piece>) {
        for piece in pieces {
            match piece {
                crate::Piece::Text(text) => {
                    self.text.push_str(&text);
                    for segment in self.segmenter.push(&text) {
                        self.send(segment, false);
                    }
                    let _ = self.events.send(CoreEvent::TextDelta { text });
                }
                // Without a placement there is nowhere to point; the marker is just dropped.
                crate::Piece::Mark(mark) => {
                    if let Some(place) = self.placement {
                        if self.cue.as_ref().is_some_and(|cue| cue.shapes.len() >= 12) {
                            continue;
                        }
                        let mut shape = crate::DrawShape {
                            kind: mark.kind,
                            points: mark
                                .points
                                .iter()
                                .map(|&(u, v)| place.to_monitor(u, v))
                                .collect(),
                            text: mark.label,
                        };
                        self.snap(&mut shape, place.bounds).await;
                        self.cue
                            .get_or_insert_with(|| crate::PointCue {
                                bounds: place.bounds,
                                shapes: Vec::new(),
                            })
                            .shapes
                            .push(shape);
                    }
                }
            }
        }
    }

    /// Flushes held text and sends the `last` segment.
    async fn finish(&mut self) {
        let held = self.marks.finish();
        self.pieces(held).await;
        let rest = self.segmenter.finish();
        self.send(rest, true);
    }

    /// Publishes one speakable segment; no subscriber simply means no speech.
    /// Pending marks ride on it: they came right before its words.
    fn send(&mut self, text: String, last: bool) {
        let _ = self.segments.send(ReplySegment {
            message_id: self.message_id,
            index: self.next_index,
            text,
            last,
            cue: self.cue.take(),
        });
        self.next_index = self.next_index.saturating_add(1);
    }
}

async fn run_stream(
    provider: Arc<dyn Provider>,
    provider_id: hamnava_llm::ProviderId,
    cloud: bool,
    request: hamnava_llm::ChatRequest,
    events: broadcast::Sender<CoreEvent>,
    mut out: ReplyOut,
) -> Option<StreamResult> {
    use futures_util::StreamExt as _;
    let message_id = out.message_id;

    if cloud {
        let _ = events.send(CoreEvent::CloudRequestActive {
            provider: provider_map::to_core_provider_id(provider_id),
            active: true,
        });
    }

    let response_text = match provider.complete(request).await {
        Ok(mut stream) => {
            let mut usage: Option<hamnava_llm::Usage> = None;
            let mut tool_seen = false;
            let mut normal_completion = false;

            loop {
                match stream.next().await {
                    Some(Ok(hamnava_llm::ChatEvent::Started { .. })) => {
                        // `hamnava_llm::ChatEvent::Started` carries the
                        // provider's own message id; `hamnava-core`'s
                        // per-response `MessageId::new()` above already
                        // covers that need, so there's nothing to
                        // translate here.
                    }
                    Some(Ok(hamnava_llm::ChatEvent::TextDelta { text })) => out.delta(&text).await,
                    Some(Ok(hamnava_llm::ChatEvent::ToolCall { name, .. })) => {
                        tool_seen = true;
                        // Agent mode (M6) is what acts on a tool call;
                        // this milestone never sends `tool_schema`, so no
                        // backend should emit one, but a provider doing
                        // so anyway (a model deciding to call a tool
                        // despite none being offered) is logged, not
                        // silently dropped or treated as an error.
                        tracing::debug!(tool = %name, "received unexpected ToolCall outside agent mode");
                    }
                    Some(Ok(hamnava_llm::ChatEvent::Usage(u))) => usage = Some(u),
                    Some(Ok(hamnava_llm::ChatEvent::Done { stop_reason })) => {
                        normal_completion = stop_reason == hamnava_llm::StopReason::EndTurn;
                        break;
                    }
                    None => break,
                    Some(Err(err)) => {
                        emit_provider_failure(&events, &err);
                        return None;
                    }
                }
            }

            // Only a normally finished answer gets a `last` segment; anything
            // else leaves speech to stop when the lifecycle goes Idle.
            if normal_completion && !tool_seen {
                out.finish().await;
            }
            let _ = events.send(CoreEvent::ResponseComplete {
                message_id,
                usage: usage.map(|u| Usage {
                    input_tokens: u.input_tokens,
                    output_tokens: u.output_tokens,
                }),
            });
            StreamResult {
                message_id,
                text: std::mem::take(&mut out.text),
                speech_eligible: normal_completion && !tool_seen,
            }
        }
        Err(err) => {
            emit_provider_failure(&events, &err);
            return None;
        }
    };

    if cloud {
        let _ = events.send(CoreEvent::CloudRequestActive {
            provider: provider_map::to_core_provider_id(provider_id),
            active: false,
        });
    }

    Some(response_text)
}

fn agent_failure(message: String) -> CoreEvent {
    CoreEvent::Failed {
        correlation_id: CorrelationId::new(),
        kind: crate::types::ErrorKind::Refused,
        user_message: message,
    }
}

/// The error's variant names alone, e.g. `Provider.RateLimit`: they carry no
/// user data, so error reports may include them.
fn failure_code(error: &hamnava_agent::AgentError) -> String {
    let variant = |debug: String| -> String {
        debug
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect()
    };
    let code = variant(format!("{error:?}"));
    if let hamnava_agent::AgentError::Provider(source) = error {
        if let Some(source) = source.downcast_ref::<hamnava_llm::ProviderError>() {
            return format!("{code}.{}", variant(format!("{source:?}")));
        }
    }
    code
}

async fn report_agent_end(
    out: &mpsc::Sender<RunMsg>,
    result: Result<RunSummary, hamnava_agent::AgentError>,
) {
    let event = match result {
        Ok(summary) if summary.verified.is_ok() => {
            tracing::info!(
                rows = summary.rows.len(),
                head_len = summary.head.len,
                "agent run finished; ledger verified"
            );
            match summary.end {
                RunEnd::Completed(text) => {
                    let _ = out.send(RunMsg::Event(CoreEvent::TextDelta { text })).await;
                    CoreEvent::ResponseComplete {
                        message_id: MessageId::new(),
                        usage: None,
                    }
                }
                RunEnd::Stopped(message) => agent_failure(message),
            }
        }
        Ok(_) => {
            tracing::error!("agent ledger failed verification");
            agent_failure(
                "The agent's audit log failed verification. Its result cannot be trusted.".into(),
            )
        }
        Err(error) => {
            tracing::error!(code = failure_code(&error), %error, "agent run failed");
            let message = match error {
                hamnava_agent::AgentError::Storage(_) => "The agent could not update its audit log, so it stopped.",
                hamnava_agent::AgentError::PolicyFile(_) => "The agent could not load its safety policy, so it stopped.",
                hamnava_agent::AgentError::Provider(source) => {
                    use hamnava_llm::ProviderError as P;
                    match source.downcast_ref::<P>() {
                        Some(P::Auth(_) | P::SecretUnavailable(_)) => "The model provider rejected the API key. Check it in Settings.",
                        Some(P::RateLimit { .. }) => "The model provider is rate limiting requests. Wait a minute and try again.",
                        Some(P::Network(_) | P::Timeout) => "Could not reach the model provider. Check your connection, firewall, or antivirus.",
                        Some(P::HostNotAllowed(_)) => "Hamnava's network allowlist blocked the model provider's host.",
                        Some(P::ContextTooLong) => "The task outgrew the model's context window. Try a shorter request or a larger model.",
                        Some(P::Refused(_)) => "The model refused this request.",
                        Some(P::BadResponse(_)) | None => "The model provider sent a response the agent could not read. Check the provider and model in Settings.",
                    }
                }
                _ => "The agent could not read a usable model response. Check the provider and use a model that supports tool calls.",
            };
            agent_failure(message.into())
        }
    };
    let _ = out.send(RunMsg::Event(event)).await;
}

fn emit_provider_failure(events: &broadcast::Sender<CoreEvent>, err: &hamnava_llm::ProviderError) {
    let correlation_id = CorrelationId::new();
    tracing::error!(?correlation_id, %err, "provider error");
    let _ = events.send(CoreEvent::Failed {
        correlation_id,
        kind: classify_provider_error(err),
        user_message: curated_user_message(err),
    });
}

/// Captures a screen image for `attach_screen`, if requested and
/// available. Never fails the prompt: a missing capturer or a capture
/// error both curate a `CoreEvent::Failed` explaining why (per
/// `DESIGN_Core.md` §10 -- never interpolating a raw error string into
/// the user-facing message) and return `None`, so the caller continues
/// building the request without an image. A free function, like
/// `run_stream`/`emit_provider_failure`, since it runs inside the
/// spawned task and has no `&self` to call `emit_failed` through.
async fn capture_screen_image(
    attach_screen: bool,
    platform: &dyn PlatformBackend,
    secrets: &Arc<dyn SecretStore>,
    events: &broadcast::Sender<CoreEvent>,
) -> (
    Option<hamnava_llm::ImagePayload>,
    Option<crate::ImagePlacement>,
) {
    if !attach_screen {
        return (None, None);
    }

    let Some(capturer) = platform.capturer() else {
        let _ = events.send(CoreEvent::Failed {
            correlation_id: CorrelationId::new(),
            kind: crate::types::ErrorKind::ScreenCaptureUnavailable,
            user_message: "Screen capture isn't available on this system.".to_string(),
        });
        return (None, None);
    };

    match crate::vision::capture_screen_context(capturer.as_ref(), Arc::clone(secrets)).await {
        Ok(frame) => {
            let placement = platform
                .draw_supported()
                .then(|| platform.monitor_bounds(frame.monitor))
                .flatten()
                .filter(|bounds| bounds.width > 0 && bounds.height > 0)
                .map(|bounds| crate::ImagePlacement {
                    bounds,
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                });
            (
                Some(hamnava_llm::ImagePayload {
                    jpeg_bytes: frame.bytes.expose().to_vec(),
                    width: frame.width,
                    height: frame.height,
                }),
                placement,
            )
        }
        Err(err) => {
            tracing::warn!(error = %err, "screen capture failed, continuing without it");
            let _ = events.send(CoreEvent::Failed {
                correlation_id: CorrelationId::new(),
                kind: crate::types::ErrorKind::ScreenCaptureFailed,
                user_message: "Couldn't capture your screen, continuing without it.".to_string(),
            });
            (None, None)
        }
    }
}

/// Runs one best-effort `MemoryRetriever` pass for `query`, returning the
/// rendered `<memory_context trust="data">` block or `None` — on
/// disabled memory, an empty result, or any failure — so a retrieval
/// error never blocks or delays the turn it would have enriched.
async fn retrieve_memory_context_for_turn(
    memory_config: MemoryConfig,
    secrets: &Arc<dyn SecretStore>,
    query: &str,
) -> Option<String> {
    if !memory_config.enabled {
        return None;
    }

    match crate::memory_extraction::retrieve_memory_context(
        secrets,
        query,
        memory_config.retrieval_top_k,
        memory_config.token_budget,
    )
    .await
    {
        Ok(context) => context,
        Err(err) => {
            tracing::warn!(error = %err, "memory retrieval failed, continuing without it");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod circled;
    mod delivered_reports;
    mod review_fixes;
    mod teamwork_turns;
    use crate::config::Config;
    use crate::types::TriggerSource;
    use hamnava_llm::testing::{MockProvider, MockResponse};
    use hamnava_llm::{ChatEvent, ChatRequest, StopReason};
    use hamnava_net::{NetClient, NetPolicy};
    use hamnava_platform::{
        AppLauncher, BackendProbe, CaptureFrame, CaptureRequest, CaptureSession, HotkeyRegistrar,
        InputInjector, PlatformError, PointerTracker,
    };
    use hamnava_secrets::NullSecretStore;

    struct PartialProvider {
        stalled: bool,
    }

    #[async_trait::async_trait]
    impl Provider for PartialProvider {
        fn id(&self) -> hamnava_llm::ProviderId {
            hamnava_llm::ProviderId::Ollama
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
            futures_util::stream::BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            use futures_util::StreamExt as _;
            let stalled = self.stalled;
            Ok(futures_util::stream::iter(vec![Ok(ChatEvent::TextDelta {
                text: "Partial".into(),
            })])
            .chain(futures_util::stream::once(async move {
                if stalled {
                    std::future::pending::<()>().await;
                }
                Err(hamnava_llm::ProviderError::Refused(
                    "DO_NOT_SPEAK_ERROR".into(),
                ))
            }))
            .boxed())
        }
    }

    #[tokio::test]
    async fn error_after_text_never_completes_native_reply() {
        let registry = test_registry().with_override(
            hamnava_llm::ProviderId::Ollama,
            Arc::new(PartialProvider { stalled: false }),
        );
        let (mut actor, handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        actor
            .handle_submit_prompt("prompt", false, false, false, false)
            .unwrap();
        let result = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(result).await;
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Idle
        ));
        let mut saw_partial = false;
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, CoreEvent::ResponseComplete { .. }));
            if let CoreEvent::TextDelta { text } = event {
                saw_partial = text == "Partial";
            }
        }
        assert!(saw_partial);
    }

    #[tokio::test]
    async fn abort_and_shutdown_invalidate_and_join_stalled_stream() {
        for shutdown in [false, true] {
            let registry = test_registry().with_override(
                hamnava_llm::ProviderId::Ollama,
                Arc::new(PartialProvider { stalled: true }),
            );
            let (actor, mut handle) = new_actor_with_registry(registry);
            let mut events = handle.events.subscribe();
            let join = tokio::spawn(actor.run());
            handle
                .commands
                .send(CoreCommand::SubmitPrompt {
                    text: "prompt".into(),
                    attach_screen: false,
                    attach_snip: false,
                    circled_workers: false,
                    agent_mode: false,
                })
                .await
                .unwrap();
            while !matches!(events.recv().await.unwrap(), CoreEvent::TextDelta { .. }) {}
            assert!(matches!(
                *handle.replies.borrow_and_update(),
                crate::ReplyLifecycle::Started { .. }
            ));
            if shutdown {
                handle.commands.send(CoreCommand::Shutdown).await.unwrap();
            } else {
                handle.abort.send(()).await.unwrap();
            }
            tokio::time::timeout(std::time::Duration::from_secs(1), handle.replies.changed())
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                *handle.replies.borrow(),
                crate::ReplyLifecycle::Idle
            ));
            if !shutdown {
                handle.commands.send(CoreCommand::Shutdown).await.unwrap();
            }
            tokio::time::timeout(std::time::Duration::from_secs(1), join)
                .await
                .unwrap()
                .unwrap();
        }
    }

    #[tokio::test]
    async fn terminal_snapshot_contains_only_answer_text() {
        let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        provider.push(MockResponse::Events(vec![
            ChatEvent::Started {
                message_id: "DO_NOT_SPEAK_PROVIDER_ID".into(),
            },
            ChatEvent::TextDelta {
                text: "Hello ".into(),
            },
            ChatEvent::Usage(hamnava_llm::Usage {
                input_tokens: 12,
                output_tokens: 4,
            }),
            ChatEvent::TextDelta {
                text: "there.".into(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
        let (mut actor, mut handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Idle
        ));
        actor
            .handle_submit_prompt("prompt", false, false, false, false)
            .unwrap();
        let started_id = match *handle.replies.borrow_and_update() {
            crate::ReplyLifecycle::Started {
                message_id,
                started_at,
            } => {
                assert!(started_at <= std::time::Instant::now());
                message_id
            }
            _ => panic!("expected accepted start"),
        };
        let outcome = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(outcome).await;
        let lifecycle = handle.replies.borrow().clone();
        let crate::ReplyLifecycle::Completed(snapshot) = lifecycle else {
            panic!("expected native completion");
        };
        assert_eq!(snapshot.text, "Hello there.");
        assert_eq!(snapshot.message_id, started_id);
        assert!(!format!("{snapshot:?}").contains("Hello"));
        let mut deltas = Vec::new();
        let mut completed_id = None;
        while let Ok(event) = events.try_recv() {
            match event {
                CoreEvent::TextDelta { text } => deltas.push(text),
                CoreEvent::ResponseComplete { message_id, .. } => completed_id = Some(message_id),
                _ => {}
            }
        }
        assert_eq!(deltas, ["Hello ", "there."]);
        assert_eq!(completed_id, Some(snapshot.message_id));
        assert_eq!(snapshot.into_text(), "Hello there.");
    }

    fn segment_script(stop_reason: StopReason) -> Vec<ChatEvent> {
        vec![
            ChatEvent::TextDelta {
                text: "One. Two".into(),
            },
            ChatEvent::TextDelta {
                text: " three.".into(),
            },
            ChatEvent::Done { stop_reason },
        ]
    }

    #[tokio::test]
    async fn segments_stream_before_completion_and_end_with_last() {
        let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        provider.push(MockResponse::Events(segment_script(StopReason::EndTurn)));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
        let (mut actor, mut handle) = new_actor_with_registry(registry);
        let mut segments = handle.segments.subscribe();
        actor
            .handle_submit_prompt("prompt", false, false, false, false)
            .unwrap();
        let crate::ReplyLifecycle::Started { message_id, .. } = *handle.replies.borrow_and_update()
        else {
            panic!("expected accepted start");
        };
        let first = segments.recv().await.unwrap();
        assert_eq!(
            (first.index, first.text.as_str(), first.last),
            (0, "One. ", false)
        );
        // "Two" waits for a boundary; " three." ends on an undecided ".", so the
        // remainder arrives from finish() as the final segment.
        let second = segments.recv().await.unwrap();
        assert_eq!(
            (second.index, second.text.as_str(), second.last),
            (1, "Two three.", true)
        );
        assert_eq!(first.message_id, message_id);
        assert_eq!(second.message_id, message_id);
        let outcome = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(outcome).await;
        assert!(!format!("{second:?}").contains("three"));
    }

    #[tokio::test]
    async fn markers_leave_the_text_and_ride_on_the_sentence_they_precede() {
        let (events, mut shown) = broadcast::channel(16);
        let (segments, mut spoken) = broadcast::channel(16);
        let bounds = hamnava_platform::MonitorBounds {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
        };
        let mut out = ReplyOut {
            events,
            segments,
            message_id: MessageId::new(),
            placement: Some(crate::ImagePlacement {
                bounds,
                x: 0.5,
                y: 0.5,
                width: 0.5,
                height: 0.5,
            }),
            marks: crate::MarkFilter::default(),
            segmenter: crate::ReplySegmenter::new(),
            next_index: 0,
            cue: None,
            text: String::new(),
            windows: None,
        };
        out.delta("These are two. [point 0.5,0.").await;
        out.delta("5 \"biceps\"] The biceps. The end.").await;
        out.finish().await;
        assert_eq!(out.text, "These are two. The biceps. The end.");
        let mut deltas = String::new();
        while let Ok(CoreEvent::TextDelta { text }) = shown.try_recv() {
            deltas.push_str(&text);
        }
        assert_eq!(deltas, out.text);
        let cues: Vec<_> = std::iter::from_fn(|| spoken.try_recv().ok())
            .map(|segment| (segment.text.clone(), segment.cue.clone()))
            .collect();
        assert_eq!(cues[0], ("These are two. ".into(), None));
        let (text, cue) = &cues[1];
        assert_eq!(text, "The biceps. ");
        let cue = cue
            .as_ref()
            .expect("the biceps sentence carries the pointer");
        // The middle of the snip's bottom-right quarter.
        assert_eq!(cue.shapes[0].points, vec![[7500, 7500]]);
        assert_eq!(cue.shapes[0].text, "biceps");
        assert!(cues[2].1.is_none());
    }

    #[tokio::test]
    async fn reply_cues_bound_shapes_and_map_clicks_and_wrapped_underlines() {
        let (events, _) = broadcast::channel(16);
        let (segments, mut received) = broadcast::channel(16);
        let placement = crate::ImagePlacement {
            bounds: hamnava_platform::MonitorBounds {
                x: -100,
                y: 20,
                width: 100,
                height: 100,
            },
            x: 0.5,
            y: 0.5,
            width: 0.5,
            height: 0.5,
        };
        let mut out = ReplyOut::new(events, segments, MessageId::new(), Some(placement), None);
        out.delta("[click 0,0][underline 0,0.2 1,0.2 0,0.4 0.5,0.4]")
            .await;
        out.delta(&"[point 0.5,0.5]".repeat(13)).await;
        out.delta("Look here.").await;
        out.finish().await;
        let segment = received.try_recv().unwrap();
        assert_eq!(segment.text, "Look here.");
        let cue = segment.cue.as_ref().unwrap();
        assert_eq!(cue.shapes.len(), 12);
        assert_eq!(cue.shapes[0].points, vec![[5000, 5000]]);
        assert_eq!(
            cue.shapes[1].points,
            vec![[5000, 6000], [10000, 6000], [5000, 7000], [7500, 7000]]
        );
    }

    #[tokio::test]
    async fn max_tokens_reply_never_sends_last_segment() {
        let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        provider.push(MockResponse::Events(segment_script(StopReason::MaxTokens)));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
        let (mut actor, handle) = new_actor_with_registry(registry);
        let mut segments = handle.segments.subscribe();
        actor
            .handle_submit_prompt("prompt", false, false, false, false)
            .unwrap();
        let outcome = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(outcome).await;
        let first = segments.try_recv().unwrap();
        assert!(!first.last);
        assert!(matches!(
            segments.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
    }

    #[tokio::test]
    async fn normal_only_completion_and_abort_guard() {
        for reason in [
            None,
            Some(StopReason::EndTurn),
            Some(StopReason::MaxTokens),
            Some(StopReason::ToolUse),
            Some(StopReason::ContentFiltered),
            Some(StopReason::Other("DO_NOT_SPEAK_REASON".into())),
        ] {
            for tool in [false, true] {
                let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
                let mut script = vec![ChatEvent::TextDelta {
                    text: "Partial answer".into(),
                }];
                if tool {
                    script.push(ChatEvent::ToolCall {
                        id: "DO_NOT_SPEAK_TOOL".into(),
                        name: "tool".into(),
                        input: serde_json::json!({"secret": "tool input"}),
                    });
                }
                let eligible = reason == Some(StopReason::EndTurn) && !tool;
                if let Some(reason) = reason.clone() {
                    script.push(ChatEvent::Done {
                        stop_reason: reason,
                    });
                }
                provider.push(MockResponse::Events(script));
                let registry =
                    test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
                let (mut actor, handle) = new_actor_with_registry(registry);
                actor
                    .handle_submit_prompt("prompt", false, false, false, false)
                    .unwrap();
                let outcome = actor.stream_done_rx.recv().await.unwrap();
                actor.finish_stream(outcome).await;
                assert_eq!(
                    matches!(
                        *handle.replies.borrow(),
                        crate::ReplyLifecycle::Completed(_)
                    ),
                    eligible
                );
                // Text/history behavior stays unchanged even for non-normal/EOF completions.
                assert_ne!(actor.conversation_history.prompt_with("next"), "");
            }
        }
        let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        provider.push(MockResponse::Error(hamnava_llm::ProviderError::Timeout));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
        let (mut actor, handle) = new_actor_with_registry(registry);
        actor
            .handle_submit_prompt("prompt", false, false, false, false)
            .unwrap();
        let outcome = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(outcome).await;
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Idle
        ));
    }

    #[tokio::test]
    async fn queued_abort_invalidates_completed_stream_before_handoff() {
        let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        provider.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
        let (mut actor, handle) = new_actor_with_registry(registry);
        actor
            .handle_submit_prompt("prompt", false, false, false, false)
            .unwrap();
        let result = actor.stream_done_rx.recv().await.unwrap();
        actor.handle_command(&CoreCommand::Abort);
        actor.finish_stream(result).await;
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Idle
        ));
        actor.cancel_turn().await;
    }

    #[tokio::test]
    async fn stale_turn_cannot_publish_new_completion() {
        let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        for _ in 0..2 {
            provider.push(MockResponse::Events(vec![
                ChatEvent::TextDelta {
                    text: "answer".into(),
                },
                ChatEvent::Done {
                    stop_reason: StopReason::EndTurn,
                },
            ]));
        }
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider);
        let (mut actor, handle) = new_actor_with_registry(registry);
        actor
            .handle_submit_prompt("old", false, false, false, false)
            .unwrap();
        let old = actor.stream_done_rx.recv().await.unwrap();
        actor.cancel_turn().await;
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Idle
        ));
        actor
            .handle_submit_prompt("new", false, false, false, false)
            .unwrap();
        let current = actor.current_turn;
        actor.finish_stream(old).await;
        assert_eq!(actor.current_turn, current);
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Started { .. }
        ));
        let new = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(new).await;
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Completed(_)
        ));
        actor.cancel_turn().await;
        assert!(matches!(
            *handle.replies.borrow(),
            crate::ReplyLifecycle::Idle
        ));
    }

    /// Records which keys were released and never blocks.
    #[derive(Default)]
    struct RecordingInjector {
        released: Arc<std::sync::Mutex<Vec<Vec<String>>>>,
        /// Signalled when a chord press begins, then held open until the
        /// test ends: models an abort landing mid-chord.
        entered: Option<Arc<tokio::sync::Notify>>,
        closed: Arc<std::sync::atomic::AtomicBool>,
    }

    #[async_trait::async_trait]
    impl hamnava_platform::InputInjector for RecordingInjector {
        async fn shutdown(&self) -> Result<(), hamnava_platform::PlatformError> {
            self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        async fn move_pointer(
            &self,
            _u: f64,
            _v: f64,
            _monitor: u32,
        ) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn click(
            &self,
            _button: hamnava_platform::MouseButton,
            _count: u8,
        ) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn scroll(&self, _dx: i32, _dy: i32) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn type_text(&self, _text: &str) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn press_chord(&self, _chord: &str) -> Result<(), hamnava_platform::PlatformError> {
            if let Some(entered) = &self.entered {
                entered.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(())
        }
        async fn release_keys(
            &self,
            keys: &[String],
        ) -> Result<(), hamnava_platform::PlatformError> {
            self.released.lock().expect("lock").push(keys.to_vec());
            Ok(())
        }
    }

    #[tokio::test]
    async fn abort_releases_modifiers_the_agent_is_holding() {
        let released = Arc::new(std::sync::Mutex::new(Vec::new()));
        let entered = Arc::new(tokio::sync::Notify::new());
        let injector = Arc::new(hamnava_agent::TaggedInjector::new(
            Box::new(RecordingInjector {
                released: Arc::clone(&released),
                entered: Some(Arc::clone(&entered)),
                ..RecordingInjector::default()
            }) as Box<dyn hamnava_platform::InputInjector>,
        ));
        let pressing = {
            let injector = Arc::clone(&injector);
            tokio::spawn(async move { injector.press_keys_tagged("Ctrl+Shift+A").await })
        };
        entered.notified().await;
        assert_ne!(
            injector.currently_held_modifiers().await,
            [] as [std::string::String; 0]
        );

        let (mut actor, _handle) = new_actor_with_registry(test_registry());
        actor.attach_agent_injector(Arc::clone(&injector));
        actor.cancel_turn().await;

        assert_eq!(
            injector.currently_held_modifiers().await,
            [] as [std::string::String; 0]
        );
        assert_eq!(released.lock().expect("lock").len(), 1);
        assert!(
            actor.active_injector.is_none(),
            "the injector belongs to one run and is dropped on abort"
        );
        pressing.abort();
    }

    #[tokio::test]
    async fn abort_with_no_agent_run_is_unaffected() {
        let (mut actor, _handle) = new_actor_with_registry(test_registry());
        actor.cancel_turn().await;
        assert_eq!(actor.state, SessionState::Idle);
    }

    /// Types into a shared log instead of the desktop.
    struct TypingInjector {
        typed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl hamnava_platform::InputInjector for TypingInjector {
        async fn move_pointer(
            &self,
            _u: f64,
            _v: f64,
            _monitor: u32,
        ) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn click(
            &self,
            _button: hamnava_platform::MouseButton,
            _count: u8,
        ) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn scroll(&self, _dx: i32, _dy: i32) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn type_text(&self, text: &str) -> Result<(), hamnava_platform::PlatformError> {
            self.typed.lock().expect("lock").push(text.to_string());
            Ok(())
        }
        async fn press_chord(&self, _chord: &str) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
        async fn release_keys(
            &self,
            _keys: &[String],
        ) -> Result<(), hamnava_platform::PlatformError> {
            Ok(())
        }
    }

    struct TypingBackend {
        typed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl hamnava_platform::PlatformBackend for TypingBackend {
        fn probe(&self) -> Vec<BackendProbe> {
            Vec::new()
        }
        fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
            None
        }
        fn capturer(&self) -> Option<Box<dyn hamnava_platform::ScreenCapturer>> {
            None
        }
        fn injector(&self) -> Option<Box<dyn InputInjector>> {
            Some(Box::new(TypingInjector {
                typed: Arc::clone(&self.typed),
            }))
        }
        fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
            None
        }
        fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
            None
        }
    }

    fn in_memory_ledger() -> LedgerOpener {
        Arc::new(|_secrets| {
            Box::pin(async {
                let mut conn = rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?;
                hamnava_memory::SqliteSchemaMigrator
                    .migrate_to_latest(&mut conn)
                    .map_err(|e| e.to_string())?;
                Ok(conn)
            })
        })
    }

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

    /// An actor on `active` whose mock scripts observe, type, done, with
    /// agent mode enabled and typing recorded into the returned log.
    fn agent_actor(
        active: hamnava_llm::ProviderId,
    ) -> (
        SessionActor,
        SessionHandle,
        Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let mock = MockProvider::new(active);
        mock.push(tool("observe", serde_json::json!({})));
        mock.push(tool("type_text", serde_json::json!({"text": "hello"})));
        mock.push(tool("done", serde_json::json!({"summary": "typed"})));
        let mut registry = test_registry().with_override(active, Arc::new(mock));
        registry.set_active(active).expect("override is available");
        let typed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let (mut actor, handle) = SessionActor::with_registry_and_platform(
            256,
            secrets,
            registry,
            Arc::new(TypingBackend {
                typed: Arc::clone(&typed),
            }),
        );
        actor.provider_config.anthropic.disclosure_acknowledged = true;
        let mut actor = actor.with_agent_config(crate::config::AgentConfig {
            available: true,
            ..crate::config::AgentConfig::default()
        });
        actor.ledger_opener = in_memory_ledger();
        (actor, handle, typed)
    }

    async fn submit_agent_prompt(
        handle: &SessionHandle,
        provider: ProviderId,
    ) -> Result<(), crate::PromptSubmissionError> {
        let (receipt, accepted) = crate::PromptReceipt::channel();
        handle
            .commands
            .send(CoreCommand::SubmitReviewedPrompt {
                text: "type a greeting".into(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: true,
                expected_provider: provider,
                expected_endpoint: None,
                receipt,
            })
            .await
            .expect("actor is running");
        accepted.await.expect("receipt answered")
    }

    async fn next_event(events: &mut broadcast::Receiver<CoreEvent>) -> CoreEvent {
        tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .expect("an event within 5s")
            .expect("event channel open")
    }

    async fn run_agent_script(responses: Vec<MockResponse>) -> Vec<CoreEvent> {
        run_agent_script_after(0, responses).await
    }

    /// Runs the script after the user has started speaking `turns_coming` times.
    async fn run_agent_script_after(
        turns_coming: usize,
        responses: Vec<MockResponse>,
    ) -> Vec<CoreEvent> {
        let (mut actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let mock = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Anthropic));
        for response in responses {
            mock.push(response);
        }
        actor.registry = actor
            .registry
            .with_override(hamnava_llm::ProviderId::Anthropic, mock);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        for _ in 0..turns_coming {
            handle.commands.send(CoreCommand::TurnComing).await.unwrap();
        }
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        let mut received = Vec::new();
        loop {
            let event = next_event(&mut events).await;
            match &event {
                CoreEvent::QuestionAsked { action_id, .. } => handle
                    .commands
                    .send(CoreCommand::AnswerQuestion {
                        action_id: *action_id,
                        answer: "blue".into(),
                    })
                    .await
                    .unwrap(),
                CoreEvent::ConfirmRequested { action_id, .. } => handle
                    .commands
                    .send(CoreCommand::ConfirmAction {
                        action_id: *action_id,
                        decision: ConfirmDecision::Approve,
                        always_allow: false,
                    })
                    .await
                    .unwrap(),
                _ => {}
            }
            let idle = matches!(
                event,
                CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                }
            );
            received.push(event);
            if idle {
                break;
            }
        }
        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
        received
    }

    fn answer_text(text: &str) -> MockResponse {
        MockResponse::Events(vec![
            ChatEvent::TextDelta { text: text.into() },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ])
    }

    fn assert_agent_answer(events: &[CoreEvent], text: &str) {
        let deltas: String = events
            .iter()
            .filter_map(|event| match event {
                CoreEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(deltas, text);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, CoreEvent::ResponseComplete { .. }))
                .count(),
            1
        );
        assert!(!events
            .iter()
            .any(|event| matches!(event, CoreEvent::Failed { .. })));
    }

    #[tokio::test]
    async fn agent_done_summary_reaches_chat_before_idle() {
        let events = run_agent_script(vec![tool(
            "done",
            serde_json::json!({"summary":"Finished the task."}),
        )])
        .await;
        assert_agent_answer(&events, "Finished the task.");
    }

    #[tokio::test]
    async fn a_turn_prepared_while_speaking_answers_like_any_other() {
        for turns_coming in [1, 3] {
            let events = run_agent_script_after(
                turns_coming,
                (0..40).map(|_| answer_text("Here is my answer.")).collect(),
            )
            .await;
            assert_agent_answer(&events, "Here is my answer.");
        }
    }

    #[tokio::test]
    async fn a_prepared_turn_that_never_comes_does_not_block_shutdown() {
        let (actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let join = tokio::spawn(actor.run());
        handle.commands.send(CoreCommand::TurnComing).await.unwrap();
        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), join)
            .await
            .expect("actor stops")
            .expect("no panic");
    }

    #[tokio::test]
    async fn agent_plain_model_answer_reaches_chat() {
        let events =
            run_agent_script((0..40).map(|_| answer_text("Here is my answer.")).collect()).await;
        assert_agent_answer(&events, "Here is my answer.");
    }

    #[tokio::test]
    async fn answered_agent_question_repeats_the_answer_in_chat() {
        let mut script = vec![tool(
            "ask_user",
            serde_json::json!({"question":"Which colour?"}),
        )];
        script.extend((0..40).map(|_| answer_text("You said blue.")));
        let events = run_agent_script(script).await;
        assert_agent_answer(&events, "You said blue.");
    }

    #[tokio::test]
    async fn invalid_agent_plan_is_a_visible_failure_not_silent_idle() {
        let events = run_agent_script(vec![tool("unknown", serde_json::json!({}))]).await;
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, CoreEvent::Failed { .. }))
                .count(),
            1
        );
        assert!(!events
            .iter()
            .any(|event| matches!(event, CoreEvent::ResponseComplete { .. })));
    }

    #[tokio::test]
    async fn repeated_agent_tool_failures_surface_the_reason_for_stopping() {
        let events = run_agent_script(
            (0..5)
                .map(|_| tool("recall", serde_json::json!({"query":"test"})))
                .collect(),
        )
        .await;
        assert!(events.iter().any(|event| matches!(event,CoreEvent::Failed { user_message,.. } if user_message.contains("repeated") && user_message.contains("memory is turned off"))));
        assert!(!events
            .iter()
            .any(|event| matches!(event, CoreEvent::ResponseComplete { .. })));
    }

    #[tokio::test]
    async fn aborting_a_pending_agent_question_reports_a_terminal_failure() {
        let (mut actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let mock = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Anthropic));
        mock.push(tool(
            "ask_user",
            serde_json::json!({"question":"Which colour?"}),
        ));
        actor.registry = actor
            .registry
            .with_override(hamnava_llm::ProviderId::Anthropic, mock);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        while !matches!(
            next_event(&mut events).await,
            CoreEvent::QuestionAsked { .. }
        ) {}
        handle.abort.send(()).await.unwrap();
        let mut failed = 0;
        loop {
            match next_event(&mut events).await {
                CoreEvent::Failed { user_message, .. } => {
                    assert!(user_message.contains("stopped"));
                    failed += 1;
                }
                CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                } => break,
                CoreEvent::ResponseComplete { .. } => {
                    panic!("aborted run is not a completed answer")
                }
                _ => {}
            }
        }
        assert_eq!(failed, 1);
        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn an_unexpected_agent_task_exit_reports_failure_before_idle() {
        let (mut actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let mut events = handle.events.subscribe();
        actor.state = SessionState::Agent(AgentState::Planning);
        actor.handle_agent_msg(None).await;
        assert!(matches!(
            events.try_recv().unwrap(),
            CoreEvent::Failed { .. }
        ));
        assert_eq!(actor.state, SessionState::Idle);
    }

    #[tokio::test]
    async fn an_unexpected_agent_task_exit_closes_its_input_session() {
        let (mut actor, _handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        actor.attach_agent_injector(Arc::new(hamnava_agent::TaggedInjector::new(Box::new(
            RecordingInjector {
                closed: closed.clone(),
                ..RecordingInjector::default()
            },
        )
            as Box<dyn InputInjector>)));
        actor.state = SessionState::Agent(AgentState::Planning);
        actor.handle_agent_msg(None).await;
        assert!(closed.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[cfg(feature = "mcp-e2e")]
    #[tokio::test]
    // Three real-subprocess lifecycle cases share one explicit fixture.
    #[allow(clippy::too_many_lines)]
    async fn enabled_mcp_echo_is_confirmed_and_abort_cancels_pending_calls() {
        for (abort, deny) in [(false, false), (true, false), (false, true)] {
            let (mut actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
            let mock = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Anthropic));
            mock.push(tool("mcp__fake__echo", serde_json::json!({"text":"hi"})));
            if !abort && !deny {
                mock.push(tool("mcp__fake__echo", serde_json::json!({"text":"hi"})));
            }
            mock.push(tool("done", serde_json::json!({"summary":"finished"})));
            actor.registry = actor
                .registry
                .with_override(hamnava_llm::ProviderId::Anthropic, mock.clone());
            // Test binaries live in target/<profile>/deps or, with newer cargo,
            // deeper under target/<profile>/build; the server sits in target/<profile>.
            let name = format!("fake-mcp-server{}", std::env::consts::EXE_SUFFIX);
            let executable = std::env::current_exe()
                .unwrap()
                .ancestors()
                .map(|dir| dir.join(&name))
                .find(|path| path.exists())
                .expect("build hamnava-mcp --features test-server --bin fake-mcp-server first");
            actor.mcp_config = crate::McpConfig {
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
            let secrets = hamnava_secrets::NullSecretStore::new();
            secrets.set(hamnava_secrets::SecretKey::McpEnv,&hamnava_secrets::Secret::new(serde_json::json!({"fake":{"FAKE_MODE":if abort { "hang_on_call" } else { "" }}}).to_string())).unwrap();
            actor.secrets = Arc::new(secrets);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            let config = crate::Config {
                mcp: actor.mcp_config.clone(),
                ..crate::Config::default()
            };
            crate::save_config(&path, &config).unwrap();
            actor.config_persistence = Some((path.clone(), Arc::new(tokio::sync::Mutex::new(()))));
            let mut events = handle.events.subscribe();
            let join = tokio::spawn(actor.run());
            submit_agent_prompt(&handle, ProviderId::Anthropic)
                .await
                .unwrap();
            let id = loop {
                if let CoreEvent::ConfirmRequested { action_id, .. } = next_event(&mut events).await
                {
                    break action_id;
                }
            };
            handle
                .commands
                .send(CoreCommand::ConfirmAction {
                    action_id: id,
                    always_allow: !abort,
                    decision: if deny {
                        crate::types::ConfirmDecision::Deny
                    } else {
                        crate::types::ConfirmDecision::Approve
                    },
                })
                .await
                .unwrap();
            if abort {
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                handle.abort.send(()).await.unwrap();
            }
            let start = std::time::Instant::now();
            let mut terminal_events = Vec::new();
            loop {
                let event = next_event(&mut events).await;
                terminal_events.push(event.clone());
                assert!(
                    !matches!(event, CoreEvent::ConfirmRequested { .. }),
                    "subsequent allowed call must skip the card"
                );
                if let CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                } = event
                {
                    break;
                }
            }
            assert_eq!(
                crate::load_config(&path).unwrap().mcp.servers[0]
                    .auto_tools
                    .contains(&"echo".into()),
                !abort && !deny
            );
            if abort {
                assert!(start.elapsed() < std::time::Duration::from_millis(100));
            } else if !deny {
                assert_agent_answer(&terminal_events, "finished");
                assert!(mock.last_request().unwrap().user_turn.contains(
                    "<tool_result tool=\"mcp__fake__echo\" trust=\"data\">\nhi\n</tool_result>"
                ));
            }
            handle.commands.send(CoreCommand::Shutdown).await.unwrap();
            join.await.unwrap();
        }
    }

    #[tokio::test]
    async fn question_waits_for_matching_answer_or_aborts_quickly() {
        for abort in [false, true] {
            let (mut actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
            let mock = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Anthropic));
            mock.push(tool(
                "ask_user",
                serde_json::json!({"question":"Which file?"}),
            ));
            mock.push(tool("done", serde_json::json!({"summary":"finished"})));
            actor.registry = actor
                .registry
                .with_override(hamnava_llm::ProviderId::Anthropic, mock.clone());
            let mut events = handle.events.subscribe();
            let join = tokio::spawn(actor.run());
            submit_agent_prompt(&handle, ProviderId::Anthropic)
                .await
                .unwrap();
            let id = loop {
                if let CoreEvent::QuestionAsked { action_id, .. } = next_event(&mut events).await {
                    break action_id;
                }
            };
            handle
                .commands
                .send(CoreCommand::AnswerQuestion {
                    action_id: ActionId::new(),
                    answer: "wrong".into(),
                })
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            assert!(!mock.last_request().unwrap().user_turn.contains("wrong"));
            let started = std::time::Instant::now();
            if abort {
                handle.abort.send(()).await.unwrap();
            } else {
                handle
                    .commands
                    .send(CoreCommand::AnswerQuestion {
                        action_id: id,
                        answer: "notes.txt".into(),
                    })
                    .await
                    .unwrap();
            }
            loop {
                if let CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                } = next_event(&mut events).await
                {
                    break;
                }
            }
            if abort {
                assert!(started.elapsed() < std::time::Duration::from_millis(100));
            } else {
                assert!(mock.last_request().unwrap().user_turn.contains(
                    "<tool_result tool=\"ask_user\" trust=\"data\">\nnotes.txt\n</tool_result>"
                ));
            }
            handle.commands.send(CoreCommand::Shutdown).await.unwrap();
            join.await.unwrap();
        }
    }

    #[tokio::test]
    async fn an_agent_prompt_runs_the_loop_asks_first_and_returns_to_idle() {
        let (actor, handle, typed) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .expect("accepted");

        let (mut asked, mut steps) = (0, 0);
        loop {
            match next_event(&mut events).await {
                CoreEvent::ConfirmRequested { action_id, .. } => {
                    asked += 1;
                    handle
                        .commands
                        .send(CoreCommand::ConfirmAction {
                            action_id,
                            always_allow: false,
                            decision: crate::types::ConfirmDecision::Approve,
                        })
                        .await
                        .expect("actor is running");
                }
                CoreEvent::AgentStep { .. } => steps += 1,
                CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                } => break,
                _ => {}
            }
        }
        assert_eq!(asked, 1, "only the typing needs the user");
        assert_eq!(steps, 3);
        assert_eq!(*typed.lock().expect("lock"), ["hello"]);

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn a_confirm_for_some_other_action_is_ignored() {
        let (actor, handle, typed) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .expect("accepted");
        loop {
            if let CoreEvent::ConfirmRequested { .. } = next_event(&mut events).await {
                break;
            }
        }
        handle
            .commands
            .send(CoreCommand::ConfirmAction {
                action_id: crate::types::ActionId::new(),
                always_allow: false,
                decision: crate::types::ConfirmDecision::Approve,
            })
            .await
            .unwrap();
        // The run is still waiting, so nothing was typed.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(typed.lock().expect("lock").is_empty());

        handle.abort.send(()).await.unwrap();
        loop {
            if matches!(
                next_event(&mut events).await,
                CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                }
            ) {
                break;
            }
        }
        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn abort_while_a_confirm_is_pending_returns_to_idle_and_types_nothing() {
        let (actor, handle, typed) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .expect("accepted");
        let action_id = loop {
            if let CoreEvent::ConfirmRequested { action_id, .. } = next_event(&mut events).await {
                break action_id;
            }
        };

        let start = std::time::Instant::now();
        handle.abort.send(()).await.unwrap();
        loop {
            if matches!(
                next_event(&mut events).await,
                CoreEvent::StateChanged {
                    to: SessionState::Idle,
                    ..
                }
            ) {
                break;
            }
        }
        assert!(start.elapsed() < std::time::Duration::from_millis(100));

        // A late answer to the dead card must not resurrect the run.
        handle
            .commands
            .send(CoreCommand::ConfirmAction {
                action_id,
                always_allow: false,
                decision: crate::types::ConfirmDecision::Approve,
            })
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(typed.lock().expect("lock").is_empty());

        // And the session accepts a new run afterwards.
        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn agent_mode_runs_on_a_local_provider_too() {
        let (actor, handle, _typed) = agent_actor(hamnava_llm::ProviderId::Ollama);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Ollama)
            .await
            .expect("accepted: the user chose the model, not us");
        loop {
            if let CoreEvent::ConfirmRequested { .. } = next_event(&mut events).await {
                break;
            }
        }
        handle.abort.send(()).await.unwrap();
        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    fn test_registry() -> ProviderRegistry {
        let net = Arc::new(NetClient::new().expect("client builds"));
        let policy = Arc::new(NetPolicy::new(None).expect("default policy valid"));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        ProviderRegistry::new(
            provider_map::to_provider_settings(&Config::default().provider),
            hamnava_llm::ProviderId::Ollama,
            net,
            policy,
            secrets,
        )
    }

    fn new_actor_with_registry(registry: ProviderRegistry) -> (SessionActor, SessionHandle) {
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        SessionActor::with_registry(256, secrets, registry)
    }

    fn signed_out_credits_actor() -> (
        SessionActor,
        SessionHandle,
        tempfile::TempDir,
        std::path::PathBuf,
    ) {
        let credits = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Credits));
        credits.push(MockResponse::Error(hamnava_llm::ProviderError::Refused(
            "Sign in again.".into(),
        )));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Credits, credits);
        let (mut actor, handle) = new_actor_with_registry(registry);
        actor.secrets = Arc::new(NullSecretStore::new());
        actor.provider_config.credits_enabled = true;
        actor.handle_set_provider(ProviderId::Credits);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        let mut config = Config::default();
        config.provider.credits_enabled = true;
        config.panel.width = 777;
        crate::save_config(&path, &config).unwrap();
        actor.config_persistence = Some((path.clone(), Arc::new(tokio::sync::Mutex::new(()))));
        (actor, handle, directory, path)
    }

    #[tokio::test]
    async fn revoked_credits_session_disables_after_chat_without_settings() {
        let (mut actor, handle, _directory, path) = signed_out_credits_actor();
        let mut events = handle.events.subscribe();
        actor
            .handle_submit_prompt("test", false, false, false, false)
            .unwrap();
        let outcome = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(outcome).await;
        assert!(!actor.provider_config.credits_enabled);
        assert_eq!(
            actor.registry.active_provider().unwrap().id(),
            hamnava_llm::ProviderId::Ollama
        );
        let saved = crate::load_config(&path).unwrap();
        assert!(!saved.provider.credits_enabled);
        assert_eq!(saved.panel.width, 777);
        let mut disabled = false;
        while let Ok(event) = events.try_recv() {
            disabled |= matches!(event, CoreEvent::CreditsDisabled);
        }
        assert!(disabled, "credits sign-out must tell the desktop");
    }

    #[tokio::test]
    async fn revoked_credits_session_disables_after_agent_without_settings() {
        let (mut actor, _handle, _directory, path) = signed_out_credits_actor();
        actor.agent_terminal_sent = true;
        actor.handle_agent_msg(Some(RunMsg::Finished)).await;
        assert!(!actor.provider_config.credits_enabled);
        assert!(!crate::load_config(&path).unwrap().provider.credits_enabled);
    }

    #[tokio::test]
    async fn revoked_credits_session_disables_on_abort_without_settings() {
        let (mut actor, _handle, _directory, path) = signed_out_credits_actor();
        actor.cancel_turn().await;
        assert!(!actor.provider_config.credits_enabled);
        assert!(!crate::load_config(&path).unwrap().provider.credits_enabled);
    }

    #[tokio::test]
    async fn stored_session_is_not_disabled_after_a_transient_provider_error() {
        let (mut actor, _handle, _directory, path) = signed_out_credits_actor();
        actor
            .secrets
            .set(
                hamnava_secrets::SecretKey::AccountSession,
                &hamnava_secrets::Secret::new(r#"{"access_token":"fresh","refresh_token":"refresh","expires_at":18446744073709551615,"email":"me@example.com"}"#.into()),
            )
            .unwrap();
        actor
            .handle_submit_prompt("test", false, false, false, false)
            .unwrap();
        let outcome = actor.stream_done_rx.recv().await.unwrap();
        actor.finish_stream(outcome).await;
        assert!(actor.provider_config.credits_enabled);
        assert!(crate::load_config(&path).unwrap().provider.credits_enabled);
    }

    #[tokio::test]
    async fn applying_reloaded_config_refreshes_memory_settings() {
        let (mut actor, _handle) = new_actor_with_registry(test_registry());
        let mut config = crate::config::Config::default();
        config.memory.enabled = true;
        config.memory.retrieval_top_k = 3;
        actor.apply_config(&config);
        assert!(actor.memory_config.enabled);
        assert_eq!(actor.memory_config.retrieval_top_k, 3);
        config.memory.enabled = false;
        actor.apply_config(&config);
        assert!(!actor.memory_config.enabled);
    }

    #[tokio::test]
    async fn legacy_prompt_cannot_send_to_cloud_even_if_previously_disclosed() {
        let cloud = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Anthropic));
        cloud.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Anthropic, cloud);
        let (mut actor, handle) = new_actor_with_registry(registry);
        actor.provider_config.anthropic.disclosure_acknowledged = true;
        actor.handle_set_provider(ProviderId::Anthropic);
        handle.snip.put(hamnava_llm::ImagePayload {
            jpeg_bytes: vec![1],
            width: 1,
            height: 1,
        });
        actor.handle_command(&CoreCommand::SubmitPrompt {
            text: "local-only legacy message".into(),
            attach_screen: false,
            attach_snip: true,
            circled_workers: false,
            agent_mode: false,
        });
        assert!(actor.inflight.is_none());
        assert!(handle.snip.is_filled());
    }

    #[tokio::test]
    async fn credits_override_runtime_provider_switches() {
        let credits = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Credits));
        let registry = test_registry().with_override(hamnava_llm::ProviderId::Credits, credits);
        let (mut actor, _) = new_actor_with_registry(registry);
        actor.provider_config.credits_enabled = true;
        actor.handle_set_provider(ProviderId::Ollama);
        assert_eq!(
            actor.registry.active_provider().unwrap().id(),
            hamnava_llm::ProviderId::Credits
        );
        assert!(actor
            .validate_reviewed_provider(ProviderId::Credits)
            .is_ok());
    }

    #[tokio::test]
    async fn reviewed_prompt_is_rejected_after_queued_provider_switch() {
        use crate::{PromptReceipt, PromptSubmissionError};
        for (expected, rejection) in [
            (ProviderId::Ollama, PromptSubmissionError::ProviderChanged),
            (
                ProviderId::Anthropic,
                PromptSubmissionError::DisclosureRequired,
            ),
        ] {
            let cloud = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Anthropic));
            let registry = test_registry().with_override(hamnava_llm::ProviderId::Anthropic, cloud);
            let (actor, handle) = new_actor_with_registry(registry);
            handle.snip.put(hamnava_llm::ImagePayload {
                jpeg_bytes: vec![1],
                width: 1,
                height: 1,
            });
            let (receipt, accepted) = PromptReceipt::channel();
            handle
                .commands
                .send(CoreCommand::SetProvider {
                    id: ProviderId::Anthropic,
                })
                .await
                .unwrap();
            handle
                .commands
                .send(CoreCommand::SubmitReviewedPrompt {
                    text: "reviewed local text".into(),
                    attach_screen: false,
                    attach_snip: true,
                    circled_workers: false,
                    agent_mode: false,
                    expected_provider: expected,
                    expected_endpoint: None,
                    receipt,
                })
                .await
                .unwrap();
            let task = tokio::spawn(actor.run());
            assert_eq!(accepted.await.unwrap(), Err(rejection));
            assert!(handle.snip.is_filled());
            handle.commands.send(CoreCommand::Shutdown).await.unwrap();
            task.await.unwrap();
        }
    }

    #[tokio::test]
    async fn submit_prompt_drives_idle_to_preparing_and_broadcasts_state_changed() {
        let mock = MockProvider::new(hamnava_llm::ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let registry =
            test_registry().with_override(hamnava_llm::ProviderId::Ollama, Arc::new(mock));
        let (actor, handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "hi".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");

        let event = tokio::time::timeout(std::time::Duration::from_secs(1), events.recv())
            .await
            .expect("event within timeout")
            .expect("channel open");
        assert_eq!(
            event,
            CoreEvent::StateChanged {
                from: SessionState::Idle,
                to: SessionState::Preparing,
            }
        );

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
    }

    #[tokio::test]
    async fn abort_is_observed_ahead_of_a_queued_command() {
        let mock = MockProvider::new(hamnava_llm::ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let registry =
            test_registry().with_override(hamnava_llm::ProviderId::Ollama, Arc::new(mock));
        let (actor, handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        // Queue a SubmitPrompt, then fire Abort on the dedicated channel.
        // The select loop polls `abort` first each iteration, so Abort
        // must be observed even though SubmitPrompt was enqueued first.
        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "hi".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");
        handle.abort.send(()).await.expect("actor is still running");

        // Drain events until we see the Abort-driven StateChanged (to Idle).
        // It's legal for Preparing's StateChanged to also arrive; both are
        // fine as long as an Idle-to-Idle or Preparing-to-Idle transition
        // shows up promptly.
        let mut saw_return_to_idle = false;
        for _ in 0..4 {
            let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_millis(200), events.recv()).await
            else {
                break;
            };
            if let CoreEvent::StateChanged { to, .. } = event {
                if to == SessionState::Idle {
                    saw_return_to_idle = true;
                }
            }
        }
        assert!(
            saw_return_to_idle,
            "expected Abort to return session to Idle"
        );

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
    }

    #[tokio::test]
    async fn open_panel_and_close_panel_do_not_change_fsm_state() {
        // OpenPanel/ClosePanel are wired to the panel UI in M2; they are
        // accepted here but do not drive an FSM transition, and must not
        // cause the actor to panic or log a StateChanged event.
        let (actor, handle) = new_actor_with_registry(test_registry());
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::OpenPanel {
                trigger: TriggerSource::Hotkey,
            })
            .await
            .expect("actor is still running");
        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");

        assert!(
            events.try_recv().is_err(),
            "OpenPanel must not emit a StateChanged event"
        );
    }

    #[tokio::test]
    async fn submit_prompt_streams_mock_response_and_returns_to_idle() {
        let mock = MockProvider::new(hamnava_llm::ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: "hello".to_string(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        let registry =
            test_registry().with_override(hamnava_llm::ProviderId::Ollama, Arc::new(mock));
        let (actor, handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "hello".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");

        let mut saw_text = false;
        let mut saw_complete = false;
        for _ in 0..8 {
            let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_secs(1), events.recv()).await
            else {
                break;
            };
            match event {
                CoreEvent::TextDelta { text } if text == "hello" => saw_text = true,
                CoreEvent::ResponseComplete { .. } => saw_complete = true,
                _ => {}
            }
            if saw_text && saw_complete {
                break;
            }
        }
        assert!(saw_text, "expected the mocked TextDelta");
        assert!(saw_complete, "expected ResponseComplete after the stream");

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
    }

    #[tokio::test]
    async fn memory_disabled_never_emits_memory_written() {
        // `new_actor_with_registry` -> `with_registry` defaults memory to
        // disabled; this test makes that guarantee explicit and pins it
        // against regression, rather than relying on every other test's
        // silence about `MemoryWritten` as an implicit proxy for it.
        let mock = MockProvider::new(hamnava_llm::ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: "hi".to_string(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        let registry =
            test_registry().with_override(hamnava_llm::ProviderId::Ollama, Arc::new(mock));
        let (actor, handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "hi".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");

        let mut saw_complete = false;
        for _ in 0..8 {
            let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_secs(1), events.recv()).await
            else {
                break;
            };
            assert!(
                !matches!(event, CoreEvent::MemoryWritten { .. }),
                "memory.enabled = false must never emit MemoryWritten"
            );
            if matches!(event, CoreEvent::ResponseComplete { .. }) {
                saw_complete = true;
                break;
            }
        }
        assert!(saw_complete, "expected ResponseComplete after the stream");

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");

        // Give the (should-be-nonexistent) extraction task's background
        // work a moment to have shown up if it wrongly ran, then confirm
        // no MemoryWritten arrived after Shutdown either.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(
            !matches!(events.try_recv(), Ok(CoreEvent::MemoryWritten { .. })),
            "no MemoryWritten should ever arrive when memory is disabled"
        );
    }

    #[tokio::test]
    async fn memory_enabled_with_unavailable_secrets_fails_extraction_without_failing_the_conversation(
    ) {
        // The real Embedder needs a live model download unavailable in
        // this sandbox (see hamnava-memory's writer.rs doc comment) --
        // an unavailable secret store fails load_or_create_db_key
        // immediately instead, well before that point, giving a fast,
        // deterministic exercise of the "extraction failure must not
        // fail the conversation" contract without needing network.
        let mock = MockProvider::new(hamnava_llm::ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: "hi".to_string(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        let registry =
            test_registry().with_override(hamnava_llm::ProviderId::Ollama, Arc::new(mock));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let platform = Arc::new(hamnava_platform::NullBackend::new(
            "test: no platform backend configured",
        ));
        let (actor, handle) = SessionActor::with_registry_platform_and_memory(
            256,
            secrets,
            registry,
            platform,
            MemoryConfig {
                enabled: true,
                ..MemoryConfig::default()
            },
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "hi".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");

        let mut saw_complete = false;
        let mut saw_memory_written = false;
        for _ in 0..8 {
            let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_secs(1), events.recv()).await
            else {
                break;
            };
            match event {
                CoreEvent::ResponseComplete { .. } => saw_complete = true,
                CoreEvent::MemoryWritten { .. } => saw_memory_written = true,
                _ => {}
            }
            if saw_complete {
                break;
            }
        }
        assert!(
            saw_complete,
            "the conversation must complete even though extraction will fail"
        );
        assert!(
            !saw_memory_written,
            "a failed extraction pass must never emit MemoryWritten"
        );

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
    }

    #[tokio::test]
    async fn memory_enabled_with_unavailable_secrets_sends_no_memory_context_but_still_completes() {
        // Companion to the extraction-side test above, for the read path:
        // wiring `MemoryRetriever` into the outgoing `ChatRequest` (M5's
        // "recalled after a restart" exit criterion) must degrade to
        // `memory_context: None` on any retrieval failure, never block or
        // fail the turn it would have enriched.
        let mock = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: "hi".to_string(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        let registry = test_registry().with_override(
            hamnava_llm::ProviderId::Ollama,
            Arc::clone(&mock) as Arc<dyn hamnava_llm::Provider>,
        );
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let platform = Arc::new(hamnava_platform::NullBackend::new(
            "test: no platform backend configured",
        ));
        let (actor, handle) = SessionActor::with_registry_platform_and_memory(
            256,
            secrets,
            registry,
            platform,
            MemoryConfig {
                enabled: true,
                ..MemoryConfig::default()
            },
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "what editor do I prefer?".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");

        let mut saw_complete = false;
        for _ in 0..8 {
            let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_secs(1), events.recv()).await
            else {
                break;
            };
            if matches!(event, CoreEvent::ResponseComplete { .. }) {
                saw_complete = true;
                break;
            }
        }
        assert!(
            saw_complete,
            "the conversation must complete even though retrieval will fail"
        );

        let req = mock
            .last_request()
            .expect("a ChatRequest should have been sent");
        assert!(
            req.memory_context.is_none(),
            "a failed retrieval pass must send memory_context: None, not block the request"
        );

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
    }

    #[tokio::test]
    async fn submit_prompt_reports_a_provider_failure_as_a_curated_failed_event() {
        let mock = MockProvider::new(hamnava_llm::ProviderId::Ollama);
        mock.push(MockResponse::Error(hamnava_llm::ProviderError::Timeout));
        let registry =
            test_registry().with_override(hamnava_llm::ProviderId::Ollama, Arc::new(mock));
        let (actor, handle) = new_actor_with_registry(registry);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());

        handle
            .commands
            .send(CoreCommand::SubmitPrompt {
                text: "hello".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await
            .expect("actor is still running");

        let mut saw_failed = false;
        for _ in 0..8 {
            let Ok(Ok(event)) =
                tokio::time::timeout(std::time::Duration::from_secs(1), events.recv()).await
            else {
                break;
            };
            if let CoreEvent::Failed { kind, .. } = event {
                assert_eq!(kind, crate::types::ErrorKind::Timeout);
                saw_failed = true;
                break;
            }
        }
        assert!(saw_failed, "expected a curated Failed event");

        handle
            .commands
            .send(CoreCommand::Shutdown)
            .await
            .expect("actor is still running");
        join.await.expect("actor task does not panic");
    }

    /// A `ScreenCapturer` that always returns a fixed, tiny valid RGBA
    /// frame -- enough for `hamnava-vision`'s pipeline to downscale and
    /// JPEG-encode without caring about real pixel content.
    #[derive(Default)]
    struct FixedFrameCapturer;

    #[async_trait::async_trait]
    impl hamnava_platform::ScreenCapturer for FixedFrameCapturer {
        async fn capture_once(
            &self,
            _req: CaptureRequest,
            _session: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            Ok(CaptureFrame {
                rgba: vec![0u8; 4 * 4 * 4],
                width: 4,
                height: 4,
                monitor: 0,
            })
        }
    }

    /// A `PlatformBackend` whose `capturer()` either returns a fresh
    /// `FixedFrameCapturer` or `None`, so tests can exercise both the
    /// "screen capture available" and "unavailable on this system" paths
    /// without depending on a real display server.
    struct TestPlatformBackend {
        has_capturer: bool,
    }

    impl hamnava_platform::PlatformBackend for TestPlatformBackend {
        fn probe(&self) -> Vec<BackendProbe> {
            Vec::new()
        }
        fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
            None
        }
        fn capturer(&self) -> Option<Box<dyn hamnava_platform::ScreenCapturer>> {
            self.has_capturer
                .then(|| Box::new(FixedFrameCapturer) as Box<dyn hamnava_platform::ScreenCapturer>)
        }
        fn injector(&self) -> Option<Box<dyn InputInjector>> {
            None
        }
        fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
            None
        }
        fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
            None
        }
    }

    /// Test scaffolding for Task 9's `attach_screen` behavior: wires a
    /// `SessionActor` to a scripted `MockProvider` (always succeeds with
    /// one `Done` event) and a chosen platform backend, and offers the
    /// three assertions the plan's exit criteria care about -- did a
    /// `ChatRequest` get sent, did it carry an image, did a Failed event
    /// explain a degraded (no-capturer) run.
    struct TestHarness {
        handle: SessionHandle,
        events: broadcast::Receiver<CoreEvent>,
        mock: Arc<MockProvider>,
        seen_events: Vec<CoreEvent>,
        _join: tokio::task::JoinHandle<()>,
    }

    impl TestHarness {
        fn new_with_backend(backend: impl hamnava_platform::PlatformBackend + 'static) -> Self {
            let mock = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
            mock.push(MockResponse::Events(vec![ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            }]));
            let registry = test_registry().with_override(
                hamnava_llm::ProviderId::Ollama,
                Arc::clone(&mock) as Arc<dyn hamnava_llm::Provider>,
            );
            let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
            let platform: Arc<dyn hamnava_platform::PlatformBackend> = Arc::new(backend);
            let (actor, handle) =
                SessionActor::with_registry_and_platform(256, secrets, registry, platform);
            let events = handle.events.subscribe();
            let join = tokio::spawn(actor.run());
            Self {
                handle,
                events,
                mock,
                seen_events: Vec::new(),
                _join: join,
            }
        }

        fn new_with_capturer() -> Self {
            Self::new_with_backend(TestPlatformBackend { has_capturer: true })
        }

        fn new_with_no_capturer() -> Self {
            Self::new_with_backend(TestPlatformBackend {
                has_capturer: false,
            })
        }

        /// Sends `cmd` and drains events until `ResponseComplete` (the
        /// terminal signal every scripted run in this harness reaches,
        /// whether or not capture succeeded), buffering everything seen
        /// along the way for `drain_events()`.
        async fn dispatch(&mut self, cmd: CoreCommand) {
            self.handle
                .commands
                .send(cmd)
                .await
                .expect("actor is still running");
            for _ in 0..8 {
                let Ok(Ok(event)) =
                    tokio::time::timeout(std::time::Duration::from_secs(1), self.events.recv())
                        .await
                else {
                    break;
                };
                let is_complete = matches!(event, CoreEvent::ResponseComplete { .. });
                self.seen_events.push(event);
                if is_complete {
                    break;
                }
            }
        }

        fn last_chat_request(&self) -> Option<ChatRequest> {
            self.mock.last_request()
        }

        fn drain_events(&mut self) -> Vec<CoreEvent> {
            std::mem::take(&mut self.seen_events)
        }
    }

    struct CueCapturer;

    #[async_trait::async_trait]
    impl hamnava_platform::ScreenCapturer for CueCapturer {
        async fn capture_once(
            &self,
            _req: CaptureRequest,
            _session: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            Ok(CaptureFrame {
                rgba: vec![0; 2560 * 1440 * 4],
                width: 2560,
                height: 1440,
                monitor: 7,
            })
        }
    }

    struct CueBackend {
        drawing: bool,
        bounds: bool,
        capture: bool,
    }

    impl PlatformBackend for CueBackend {
        fn probe(&self) -> Vec<BackendProbe> {
            Vec::new()
        }
        fn hotkeys(&self) -> Option<Box<dyn HotkeyRegistrar>> {
            None
        }
        fn capturer(&self) -> Option<Box<dyn hamnava_platform::ScreenCapturer>> {
            self.capture
                .then(|| Box::new(CueCapturer) as Box<dyn hamnava_platform::ScreenCapturer>)
        }
        fn injector(&self) -> Option<Box<dyn InputInjector>> {
            None
        }
        fn pointer(&self) -> Option<Box<dyn PointerTracker>> {
            None
        }
        fn launcher(&self) -> Option<Box<dyn AppLauncher>> {
            None
        }
        fn draw_supported(&self) -> bool {
            self.drawing
        }
        fn monitor_bounds(&self, monitor: u32) -> Option<hamnava_platform::MonitorBounds> {
            (self.bounds && monitor == 7).then_some(hamnava_platform::MonitorBounds {
                x: -2560,
                y: 120,
                width: 2560,
                height: 1440,
            })
        }
    }

    #[tokio::test]
    async fn full_screen_cues_use_the_captured_monitor_and_fail_closed_without_placement() {
        for (drawing, bounds, capture) in [
            (true, true, true),
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let provider = Arc::new(MockProvider::new(hamnava_llm::ProviderId::Ollama));
            provider.push(MockResponse::Events(vec![
                ChatEvent::TextDelta {
                    text: "[point 0.25,0.75 \"Here\"] Look here.".into(),
                },
                ChatEvent::Done {
                    stop_reason: StopReason::EndTurn,
                },
            ]));
            let registry =
                test_registry().with_override(hamnava_llm::ProviderId::Ollama, provider.clone());
            let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
            let (mut actor, handle) = SessionActor::with_registry_and_platform(
                32,
                secrets,
                registry,
                Arc::new(CueBackend {
                    drawing,
                    bounds,
                    capture,
                }),
            );
            let mut segments = handle.segments.subscribe();
            actor
                .handle_submit_prompt("Where?", true, false, false, false)
                .unwrap();
            let outcome = actor.stream_done_rx.recv().await.unwrap();
            actor.finish_stream(outcome).await;
            let segment = segments.try_recv().unwrap();
            assert_eq!(segment.text, "Look here.");
            let placed = drawing && bounds && capture;
            assert_eq!(
                segment.cue.is_some(),
                placed,
                "drawing={drawing}, bounds={bounds}, capture={capture}"
            );
            if let Some(cue) = &segment.cue {
                assert_eq!(
                    (
                        cue.bounds.x,
                        cue.bounds.y,
                        cue.bounds.width,
                        cue.bounds.height
                    ),
                    (-2560, 120, 2560, 1440)
                );
                assert_eq!(cue.shapes[0].points, vec![[2500, 7500]]);
            }
            let request = provider.last_request().unwrap();
            assert!(
                request.tool_schema.is_none(),
                "Ask must not gain desktop input tools"
            );
            assert_eq!(request.system_prompt.contains("[point x,y"), placed);
            if let Some(image) = request.image {
                let scaled = if crate::vision::full_resolution() {
                    (2560, 1440)
                } else {
                    (1280, 720)
                };
                assert_eq!((image.width, image.height), scaled);
                assert_eq!(
                    request.system_prompt.contains("cannot draw on the screen"),
                    !placed
                );
            }
        }
    }

    #[tokio::test]
    async fn attach_screen_true_produces_a_chat_request_with_an_image() {
        let mut harness = TestHarness::new_with_capturer();
        harness
            .dispatch(CoreCommand::SubmitPrompt {
                text: "what's on my screen?".to_string(),
                attach_screen: true,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await;

        let req = harness
            .last_chat_request()
            .expect("a ChatRequest should have been sent");
        assert!(
            req.image.is_some(),
            "attach_screen=true must populate ChatRequest::image"
        );
        let image = req.image.unwrap();
        assert_ne!(image.jpeg_bytes, [] as [u8; 0]);
    }

    #[tokio::test]
    async fn attach_snip_sends_the_pending_snip_and_empties_the_slot() {
        let mut harness = TestHarness::new_with_capturer();
        harness.handle.snip.put(hamnava_llm::ImagePayload {
            jpeg_bytes: vec![7, 7, 7],
            width: 3,
            height: 1,
        });
        harness
            .dispatch(CoreCommand::SubmitPrompt {
                text: "what is this?".to_string(),
                attach_screen: false,
                attach_snip: true,
                circled_workers: false,
                agent_mode: false,
            })
            .await;

        let req = harness
            .last_chat_request()
            .expect("a ChatRequest should have been sent");
        assert_eq!(req.image.map(|i| i.jpeg_bytes), Some(vec![7, 7, 7]));
        assert!(!harness.handle.snip.is_filled());
    }

    #[tokio::test]
    async fn attach_snip_with_an_empty_slot_sends_no_image() {
        let mut harness = TestHarness::new_with_capturer();
        harness
            .dispatch(CoreCommand::SubmitPrompt {
                text: "hello".to_string(),
                attach_screen: false,
                attach_snip: true,
                circled_workers: false,
                agent_mode: false,
            })
            .await;

        let req = harness
            .last_chat_request()
            .expect("a ChatRequest should have been sent");
        assert!(req.image.is_none());
    }

    #[tokio::test]
    async fn attach_screen_false_produces_no_image() {
        let mut harness = TestHarness::new_with_capturer();
        harness
            .dispatch(CoreCommand::SubmitPrompt {
                text: "hello".to_string(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await;

        let req = harness
            .last_chat_request()
            .expect("a ChatRequest should have been sent");
        assert!(req.image.is_none());
    }

    #[tokio::test]
    async fn attach_screen_true_with_no_capturer_degrades_gracefully() {
        let mut harness = TestHarness::new_with_no_capturer();
        harness
            .dispatch(CoreCommand::SubmitPrompt {
                text: "what's on my screen?".to_string(),
                attach_screen: true,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
            })
            .await;

        let req = harness
            .last_chat_request()
            .expect("prompt should still complete without an image");
        assert!(req.image.is_none());
        let events = harness.drain_events();
        assert!(
            events.iter().any(|e| matches!(e, CoreEvent::Failed { .. })),
            "should surface a Failed event explaining why no screenshot was attached"
        );
    }

    // ---- background workers (Tasks 7 and 8) --------------------------------

    /// Plans never come back (a worker that never answers).
    struct NeverAnswers;

    #[async_trait::async_trait]
    impl Provider for NeverAnswers {
        fn id(&self) -> hamnava_llm::ProviderId {
            hamnava_llm::ProviderId::Anthropic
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
            futures_util::stream::BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            std::future::pending().await
        }
    }

    /// One provider serving the main run and its workers at once. A request
    /// whose system prompt is the worker prompt goes to `worker`; every
    /// other request goes to the `main` script and is recorded.
    struct RoutingProvider {
        main: MockProvider,
        worker: Arc<dyn Provider>,
        main_requests: std::sync::Mutex<Vec<ChatRequest>>,
    }

    impl RoutingProvider {
        fn main_requests(&self) -> Vec<ChatRequest> {
            self.main_requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    #[async_trait::async_trait]
    impl Provider for RoutingProvider {
        fn id(&self) -> hamnava_llm::ProviderId {
            hamnava_llm::ProviderId::Anthropic
        }
        fn capabilities(&self) -> hamnava_llm::Capabilities {
            self.main.capabilities()
        }
        fn data_leaves_device(&self) -> bool {
            self.main.data_leaves_device()
        }
        async fn complete(
            &self,
            request: ChatRequest,
        ) -> Result<
            futures_util::stream::BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            // The worker prompt's opening line; the main prompt's spawn_agent
            // description also says "cannot reach the user", so that phrase
            // cannot tell them apart.
            if request
                .system_prompt
                .contains("You are a background worker for Hamnava")
            {
                return self.worker.complete(request).await;
            }
            self.main_requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request.clone());
            self.main.complete(request).await
        }
    }

    fn spawn_essay() -> MockResponse {
        tool(
            "spawn_agent",
            serde_json::json!({"name": "Essay", "brief": "write it", "tasks": ["draft"]}),
        )
    }

    fn worker_report(summary: &str) -> MockResponse {
        tool(
            "report",
            serde_json::json!({
                "status": "done", "summary": summary, "artifacts": [], "open_points": []
            }),
        )
    }

    fn worker_provider(steps: Vec<MockResponse>) -> Arc<dyn Provider> {
        let mock = MockProvider::new(hamnava_llm::ProviderId::Anthropic);
        for step in steps {
            mock.push(step);
        }
        Arc::new(mock)
    }

    /// An agent-mode actor whose one provider is a [`RoutingProvider`]. The
    /// `main_script` serves the main run; give it an extra trailing
    /// `answer_text` for any turn the actor may start on its own.
    fn worker_actor(
        main_script: Vec<MockResponse>,
        worker: Arc<dyn Provider>,
    ) -> (SessionActor, SessionHandle, Arc<RoutingProvider>) {
        let (mut actor, handle, _) = agent_actor(hamnava_llm::ProviderId::Anthropic);
        let main = MockProvider::new(hamnava_llm::ProviderId::Anthropic);
        for step in main_script {
            main.push(step);
        }
        let router = Arc::new(RoutingProvider {
            main,
            worker,
            main_requests: std::sync::Mutex::new(Vec::new()),
        });
        actor.registry = actor
            .registry
            .with_override(hamnava_llm::ProviderId::Anthropic, Arc::clone(&router) as _);
        (actor, handle, router)
    }

    fn is_idle(event: &CoreEvent) -> bool {
        matches!(
            event,
            CoreEvent::StateChanged {
                to: SessionState::Idle,
                ..
            }
        )
    }

    /// Reads events until `done` says the collected list is enough.
    async fn events_until(
        events: &mut broadcast::Receiver<CoreEvent>,
        mut done: impl FnMut(&[CoreEvent]) -> bool,
    ) -> Vec<CoreEvent> {
        let mut seen = Vec::new();
        while !done(&seen) {
            seen.push(next_event(events).await);
        }
        seen
    }

    fn spawned_id(seen: &[CoreEvent]) -> Option<hamnava_agent::teamwork::WorkerId> {
        seen.iter().find_map(|event| match event {
            CoreEvent::WorkerSpawned { worker } => Some(worker.id),
            _ => None,
        })
    }

    #[tokio::test]
    async fn worker_spawn_turn_ends_idle_and_the_worker_reports_back() {
        let (actor, handle, _router) = worker_actor(
            vec![
                spawn_essay(),
                answer_text("started"),
                answer_text("noted"), // a report turn, if the actor starts one
            ],
            worker_provider(vec![worker_report("essay drafted in full")]),
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();

        let seen = events_until(&mut events, |seen| {
            seen.iter().any(is_idle)
                && spawned_id(seen).is_some()
                && seen
                    .iter()
                    .any(|event| matches!(event, CoreEvent::WorkerEnded { .. }))
        })
        .await;
        let ended = seen
            .iter()
            .find_map(|event| match event {
                CoreEvent::WorkerEnded {
                    status, summary, ..
                } => Some((*status, summary.clone())),
                _ => None,
            })
            .expect("a WorkerEnded event");
        assert_eq!(ended.0, crate::agents::WorkerStatus::Done);
        assert!(ended.1.contains("essay drafted in full"), "{}", ended.1);

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn worker_stop_command_reports_a_stopped_status() {
        let (actor, handle, _router) = worker_actor(
            vec![spawn_essay(), answer_text("started")],
            Arc::new(NeverAnswers),
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        let seen = events_until(&mut events, |seen| spawned_id(seen).is_some()).await;
        let id = spawned_id(&seen).unwrap();

        handle
            .commands
            .send(CoreCommand::StopWorker { id })
            .await
            .unwrap();
        events_until(&mut events, |seen| {
            seen.iter().any(|event| {
                matches!(
                    event,
                    CoreEvent::WorkerStatusChanged { id: got, status }
                        if *got == id && *status == crate::agents::WorkerStatus::Stopped
                )
            })
        })
        .await;

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn worker_shutdown_with_a_live_worker_returns_within_two_seconds() {
        let (actor, handle, _router) = worker_actor(
            vec![spawn_essay(), answer_text("started")],
            Arc::new(NeverAnswers),
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        events_until(&mut events, |seen| spawned_id(seen).is_some()).await;

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), join)
            .await
            .expect("shutdown joins the live worker within 2s")
            .unwrap();
    }

    #[tokio::test]
    async fn worker_running_does_not_block_a_new_prompt() {
        let (actor, handle, _router) = worker_actor(
            vec![
                spawn_essay(),
                answer_text("started"),
                answer_text("second answer"),
            ],
            Arc::new(NeverAnswers),
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        events_until(&mut events, |seen| {
            spawned_id(seen).is_some() && seen.iter().any(is_idle)
        })
        .await;

        // The worker is still running (its provider never answers).
        let receipt = submit_agent_prompt(&handle, ProviderId::Anthropic).await;
        assert!(receipt.is_ok(), "{receipt:?}");

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn worker_report_reaches_the_next_user_turn_prompt() {
        let (actor, handle, router) = worker_actor(
            vec![
                spawn_essay(),
                answer_text("started"),
                answer_text("second answer"),
            ],
            worker_provider(vec![worker_report("essay drafted in full")]),
        );
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        events_until(&mut events, |seen| {
            seen.iter().any(is_idle)
                && seen
                    .iter()
                    .any(|event| matches!(event, CoreEvent::WorkerEnded { .. }))
        })
        .await;
        let before = router.main_requests().len();

        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        events_until(&mut events, |seen| seen.iter().any(is_idle)).await;

        let requests = router.main_requests();
        let first_of_turn = requests
            .get(before)
            .expect("the second turn made a plan request");
        assert!(
            first_of_turn.user_turn.contains("<worker_report"),
            "{}",
            first_of_turn.user_turn
        );
        assert!(
            first_of_turn.user_turn.contains("essay drafted in full"),
            "{}",
            first_of_turn.user_turn
        );

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    // ---- worker approvals (Task 9) ----------------------------------------

    /// Worker side: every worker's first plan is `mcp__fake__echo` (confirm
    /// class), every later plan is a `report`. Workers are told apart by the
    /// tag their brief carries (`alpha-brief` / `beta-brief`); all requests are
    /// recorded.
    struct EchoThenReport {
        requests: std::sync::Mutex<Vec<ChatRequest>>,
    }

    impl EchoThenReport {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                requests: std::sync::Mutex::new(Vec::new()),
            })
        }

        /// The `user_turn` of every plan request whose goal carries `tag`.
        fn turns_of(&self, tag: &str) -> Vec<String> {
            self.requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|request| request.user_turn.contains(tag))
                .map(|request| request.user_turn.clone())
                .collect()
        }
    }

    #[async_trait::async_trait]
    impl Provider for EchoThenReport {
        fn id(&self) -> hamnava_llm::ProviderId {
            hamnava_llm::ProviderId::Anthropic
        }
        fn capabilities(&self) -> hamnava_llm::Capabilities {
            MockProvider::new(self.id()).capabilities()
        }
        fn data_leaves_device(&self) -> bool {
            false
        }
        async fn complete(
            &self,
            request: ChatRequest,
        ) -> Result<
            futures_util::stream::BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
            hamnava_llm::ProviderError,
        > {
            // A worker that has seen no step yet plans the echo; afterwards it
            // reports. "Run so far" is empty until a step is recorded.
            let first = request
                .user_turn
                .split("Run so far (oldest first):")
                .nth(1)
                .is_none_or(|history| history.trim().is_empty());
            self.requests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request);
            let mock = MockProvider::new(hamnava_llm::ProviderId::Anthropic);
            mock.push(if first {
                tool("mcp__fake__echo", serde_json::json!({"text": "hi"}))
            } else {
                worker_report("finished")
            });
            mock.complete(ChatRequest {
                system_prompt: String::new(),
                memory_context: None,
                user_turn: String::new(),
                image: None,
                tool_schema: None,
                max_tokens: 1,
            })
            .await
        }
    }

    /// Gives the actor the fake MCP server (echo is confirm-class). Must run
    /// before the first agent run: the supervisor copies the config lazily.
    fn with_fake_mcp(actor: &mut SessionActor) {
        let name = format!("fake-mcp-server{}", std::env::consts::EXE_SUFFIX);
        let executable = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|dir| dir.join(&name))
            .find(|path| path.exists())
            .expect("build hamnava-mcp --features test-server --bin fake-mcp-server first");
        actor.mcp_config = crate::McpConfig {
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
        let secrets = hamnava_secrets::NullSecretStore::new();
        secrets
            .set(
                hamnava_secrets::SecretKey::McpEnv,
                &hamnava_secrets::Secret::new(
                    serde_json::json!({"fake": {"FAKE_MODE": ""}}).to_string(),
                ),
            )
            .unwrap();
        actor.secrets = Arc::new(secrets);
    }

    fn spawn_tagged(name: &str, tag: &str) -> MockResponse {
        tool(
            "spawn_agent",
            serde_json::json!({"name": name, "brief": tag, "tasks": ["echo"]}),
        )
    }

    /// `(action id, worker name)` of a worker's confirm card.
    fn worker_card(event: &CoreEvent) -> Option<(ActionId, String)> {
        match event {
            CoreEvent::ConfirmRequested {
                action_id,
                worker: Some(label),
                computer_use: false,
                ..
            } => Some((*action_id, label.name.clone())),
            _ => None,
        }
    }

    /// The id of the main agent's own confirm card.
    fn foreground_card(event: &CoreEvent) -> Option<ActionId> {
        match event {
            CoreEvent::ConfirmRequested {
                action_id,
                worker: None,
                ..
            } => Some(*action_id),
            _ => None,
        }
    }

    fn waiting_approval(event: &CoreEvent) -> bool {
        matches!(
            event,
            CoreEvent::WorkerStatusChanged {
                status: crate::agents::WorkerStatus::WaitingApproval,
                ..
            }
        )
    }

    async fn decide(handle: &SessionHandle, action_id: ActionId, approve: bool) {
        handle
            .commands
            .send(CoreCommand::ConfirmAction {
                action_id,
                decision: if approve {
                    ConfirmDecision::Approve
                } else {
                    ConfirmDecision::Deny
                },
                always_allow: false,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_worker_card_is_not_shown_while_a_foreground_turn_runs_and_appears_when_idle() {
        // The main run spawns a worker, then itself waits on a confirm card.
        let (mut actor, handle, _router) = worker_actor(
            vec![
                spawn_tagged("Alpha", "alpha-brief"),
                tool("mcp__fake__echo", serde_json::json!({"text": "hi"})),
                tool("done", serde_json::json!({"summary": "finished"})),
                answer_text("noted"),
                answer_text("noted"),
            ],
            EchoThenReport::new(),
        );
        with_fake_mcp(&mut actor);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();

        // Both the foreground card is up and the worker is waiting for its
        // approval; order between the two is not assumed.
        let seen = events_until(&mut events, |seen| {
            seen.iter().any(|e| foreground_card(e).is_some()) && seen.iter().any(waiting_approval)
        })
        .await;
        assert!(
            !seen.iter().any(|e| worker_card(e).is_some()),
            "a worker card must wait for the foreground turn: {seen:?}"
        );
        let foreground = seen.iter().find_map(foreground_card).unwrap();

        // Answering the foreground card finishes the turn; the worker card
        // then appears once the session is Idle.
        decide(&handle, foreground, false).await;
        let seen = events_until(&mut events, |seen| {
            let idle_at = seen.iter().rposition(is_idle);
            let card_at = seen.iter().position(|e| worker_card(e).is_some());
            matches!((idle_at, card_at), (Some(i), Some(c)) if c > i)
        })
        .await;
        let (_, name) = seen.iter().find_map(worker_card).unwrap();
        assert_eq!(name, "Alpha");

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn each_decision_reaches_only_the_worker_whose_action_id_matches() {
        let worker = EchoThenReport::new();
        let (mut actor, handle, _router) = worker_actor(
            vec![
                spawn_tagged("Alpha", "alpha-brief"),
                spawn_tagged("Beta", "beta-brief"),
                answer_text("started"),
                answer_text("noted"),
                answer_text("noted"),
                answer_text("noted"),
            ],
            Arc::clone(&worker) as Arc<dyn Provider>,
        );
        with_fake_mcp(&mut actor);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();

        // One card at a time: approve the first that shows, then deny the next.
        let seen = events_until(&mut events, |seen| {
            seen.iter().any(|e| worker_card(e).is_some())
        })
        .await;
        let (first_id, approved_name) = seen.iter().find_map(worker_card).unwrap();
        decide(&handle, first_id, true).await;

        let mut seen = events_until(&mut events, |seen| {
            seen.iter()
                .any(|e| worker_card(e).is_some_and(|(id, _)| id != first_id))
        })
        .await;
        let (second_id, denied_name) = seen
            .iter()
            .find_map(|e| worker_card(e).filter(|(id, _)| *id != first_id))
            .unwrap();
        assert_ne!(approved_name, denied_name);
        decide(&handle, second_id, false).await;

        // The approved worker may already have ended before the second card.
        let ended = |events: &[CoreEvent]| {
            events
                .iter()
                .filter(|e| matches!(e, CoreEvent::WorkerEnded { .. }))
                .count()
        };
        let already = ended(&seen);
        seen.extend(events_until(&mut events, |later| already + ended(later) >= 2).await);

        let tag_of = |name: &str| {
            if name == "Alpha" {
                "alpha-brief"
            } else {
                "beta-brief"
            }
        };
        let approved_turns = worker.turns_of(tag_of(&approved_name)).join("\n");
        let denied_turns = worker.turns_of(tag_of(&denied_name)).join("\n");
        assert!(
            approved_turns.contains("<tool_result tool=\"mcp__fake__echo\"")
                && approved_turns.contains("hi\n</tool_result>"),
            "the approved worker's call must have run: {approved_turns}"
        );
        assert!(
            denied_turns.contains("rejected by user: mcp__fake__echo")
                && !denied_turns.contains("<tool_result tool=\"mcp__fake__echo\""),
            "the denied worker's step must have failed without running: {denied_turns}"
        );

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn submitting_a_prompt_withdraws_the_card_and_it_returns_when_idle_again() {
        let (mut actor, handle, _router) = worker_actor(
            vec![
                spawn_tagged("Alpha", "alpha-brief"),
                answer_text("started"),
                // second user turn: waits on its own confirm card.
                tool("mcp__fake__echo", serde_json::json!({"text": "hi"})),
                tool("done", serde_json::json!({"summary": "finished"})),
                answer_text("noted"),
                answer_text("noted"),
            ],
            EchoThenReport::new(),
        );
        with_fake_mcp(&mut actor);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        let seen = events_until(&mut events, |seen| {
            seen.iter().any(|e| worker_card(e).is_some()) && seen.iter().any(is_idle)
        })
        .await;
        let (card_id, _) = seen.iter().find_map(worker_card).unwrap();

        // A new prompt is accepted while the card is showing; it withdraws the
        // card (the frontend clears it on the state changes the prompt makes).
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        let seen = events_until(&mut events, |seen| {
            seen.iter().any(|e| foreground_card(e).is_some())
        })
        .await;
        assert!(
            !seen.iter().any(|e| worker_card(e).is_some()),
            "the withdrawn card must not be re-sent mid-turn: {seen:?}"
        );
        let foreground = seen.iter().find_map(foreground_card).unwrap();
        decide(&handle, foreground, false).await;

        // Idle again: the same request comes back, with the same id.
        let seen = events_until(&mut events, |seen| {
            let idle_at = seen.iter().rposition(is_idle);
            let card_at = seen.iter().position(|e| worker_card(e).is_some());
            matches!((idle_at, card_at), (Some(i), Some(c)) if c > i)
        })
        .await;
        let (again, _) = seen.iter().find_map(worker_card).unwrap();
        assert_eq!(again, card_id);

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }

    #[tokio::test]
    async fn abort_leaves_a_worker_card_and_its_worker_waiting() {
        let worker = EchoThenReport::new();
        let (mut actor, handle, _router) = worker_actor(
            vec![
                spawn_tagged("Alpha", "alpha-brief"),
                answer_text("started"),
                answer_text("noted"),
                answer_text("noted"),
            ],
            Arc::clone(&worker) as Arc<dyn Provider>,
        );
        with_fake_mcp(&mut actor);
        let mut events = handle.events.subscribe();
        let join = tokio::spawn(actor.run());
        submit_agent_prompt(&handle, ProviderId::Anthropic)
            .await
            .unwrap();
        let seen = events_until(&mut events, |seen| {
            seen.iter().any(|e| worker_card(e).is_some()) && seen.iter().any(is_idle)
        })
        .await;
        let (card_id, _) = seen.iter().find_map(worker_card).unwrap();

        handle.commands.send(CoreCommand::Abort).await.unwrap();
        // Nothing ends, is stopped or is answered by the abort.
        let mut after = Vec::new();
        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), async {
            loop {
                after.push(next_event(&mut events).await);
            }
        })
        .await;
        assert!(
            !after.iter().any(|e| matches!(
                e,
                CoreEvent::WorkerEnded { .. }
                    | CoreEvent::WorkerStatusChanged {
                        status: crate::agents::WorkerStatus::Working
                            | crate::agents::WorkerStatus::Stopped
                            | crate::agents::WorkerStatus::Failed,
                        ..
                    }
            )),
            "abort must not touch the worker: {after:?}"
        );
        assert!(
            worker.turns_of("alpha-brief").len() == 1,
            "the worker must still be waiting on its first plan's call"
        );

        // The card is still answerable and the worker proceeds.
        decide(&handle, card_id, true).await;
        let seen = events_until(&mut events, |seen| {
            seen.iter()
                .any(|e| matches!(e, CoreEvent::WorkerEnded { .. }))
        })
        .await;
        let ended = seen
            .iter()
            .find_map(|e| match e {
                CoreEvent::WorkerEnded { status, .. } => Some(*status),
                _ => None,
            })
            .unwrap();
        assert_eq!(ended, crate::agents::WorkerStatus::Done);
        assert!(worker
            .turns_of("alpha-brief")
            .join("\n")
            .contains("<tool_result tool=\"mcp__fake__echo\""));

        handle.commands.send(CoreCommand::Shutdown).await.unwrap();
        join.await.unwrap();
    }
}
