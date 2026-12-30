//! The worker driver: one background run, plan, policy, execute, record.
//!
//! A worker has no screen, pointer, keyboard or user. Its only tools are
//! memory reads, MCP tools, `set_tasks` and `report`; its risky calls go to
//! the supervisor as approvals and wait for the user's decision. Every await
//! races the cancel signal, and a cancelled run completes its pending ledger
//! row before it returns.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use hamnava_agent::ledger::Ledger;
use hamnava_agent::policy::rules::PolicyFile;
use hamnava_agent::role::AgentRole;
use hamnava_agent::teamwork::{TaskItem, WorkerId, WorkerReport};
use hamnava_agent::{AgentLoop, AgentLoopLimits, AgentState, KnownUrls, ToolCall};
use hamnava_llm::Provider;
use hamnava_mcp::Connection;
use hamnava_secrets::SecretStore;
use tokio::sync::{mpsc, watch};

use super::{LedgerOpener, WorkerStatus};
use crate::agent_tools::mcp::{shut_down, ConfigPersistence};
use crate::agent_wiring::{CoreLlmProviderAdapter, MemoryLedgerStore, ObservationSlot};
use crate::types::{ActionId, RiskLevel};
use crate::ConfirmDetails;

/// A worker's agent loop.
pub type WorkerLoop = AgentLoop<MemoryLedgerStore, CoreLlmProviderAdapter>;

/// Everything a worker needs to start, or start again after a revival.
pub struct WorkerSetup {
    /// The worker's id.
    pub id: WorkerId,
    /// Its agent run id; its ledger rows carry it.
    pub run_id: String,
    /// The brief and the first task list.
    pub goal: String,
    /// The web addresses the main agent vouched for in what it wrote.
    pub known_urls: KnownUrls,
    /// The model it was spawned with; it keeps it for life.
    pub provider: Arc<dyn Provider>,
    /// Opens its ledger connection.
    pub ledger_opener: LedgerOpener,
    /// Secrets for MCP environments and the memory key.
    pub secrets: Arc<dyn SecretStore>,
    /// The MCP servers it may use.
    pub mcp_config: crate::McpConfig,
    /// Where an "always allow" for an MCP tool is saved.
    pub config_persistence: Option<ConfigPersistence>,
    /// Whether memory reads are allowed.
    pub memory_enabled: bool,
    /// Its budget.
    pub limits: AgentLoopLimits,
    /// Its file, document and web tools, confined to its folders.
    pub tools: crate::agent_tools::ToolBox,
}

/// A worker between runs: its setup and, once it has run, its loop.
pub struct WorkerRun {
    /// How to start it.
    pub setup: WorkerSetup,
    /// Its loop, kept across revivals so its history and ledger chain go on.
    pub agent: Option<WorkerLoop>,
}

/// What a running worker tells the supervisor.
#[derive(Debug)]
pub enum WorkerMsg {
    /// It is working again, or waiting for an approval.
    Status(WorkerStatus),
    /// It replaced its task list.
    Tasks(Vec<TaskItem>),
    /// It waits for the user to decide on an action.
    Approval {
        /// The id the decision must carry.
        action_id: ActionId,
        /// What the action does.
        summary: String,
        /// How risky it is.
        risk: RiskLevel,
        /// MCP call details.
        details: Option<ConfirmDetails>,
    },
}

/// What the supervisor sends a running worker.
#[derive(Debug)]
pub enum WorkerInput {
    /// A message from the main agent, seen at the next plan.
    Message {
        /// What it says.
        text: String,
        /// The addresses in it the main agent vouched for.
        known_urls: KnownUrls,
    },
    /// The user's decision on an approval.
    Decision {
        /// The approval it answers.
        action_id: ActionId,
        /// Whether the user approved.
        approved: bool,
        /// Whether to stop asking about this MCP tool.
        always_allow: bool,
    },
    /// Finish the current step, then stop as blocked for this reason.
    Block(String),
}

/// Why a worker run ended.
#[derive(Debug)]
pub enum Ending {
    /// It called `report`.
    Report(WorkerReport),
    /// It answered in text instead of reporting.
    Answered(String),
    /// A budget ran out; the text says which.
    Budget(String),
    /// It was blocked from outside, for this reason.
    Blocked(String),
    /// It was cancelled.
    Cancelled,
    /// It could not start or its loop failed.
    Error(String),
}

/// A finished run: the worker, ready to be revived, and how it ended.
pub struct WorkerEnd {
    /// The worker.
    pub run: WorkerRun,
    /// How it ended.
    pub ending: Ending,
}

/// Runs a worker until it reports, runs out of budget, is blocked or is
/// cancelled, then hands it back.
pub async fn drive_worker(
    mut run: WorkerRun,
    out: mpsc::Sender<(WorkerId, WorkerMsg)>,
    mut inbox: mpsc::UnboundedReceiver<WorkerInput>,
    mut cancel: watch::Receiver<bool>,
) -> WorkerEnd {
    let ending = drive(&mut run, &out, &mut inbox, &mut cancel).await;
    WorkerEnd { run, ending }
}

/// Resolves once the worker is told to stop, or its supervisor is gone.
async fn cancelled(cancel: &mut watch::Receiver<bool>) {
    let _ = cancel.wait_for(|stop| *stop).await;
}

// The lint treats a connection like a held lock; it must live this long.
#[allow(clippy::significant_drop_tightening)]
async fn drive(
    run: &mut WorkerRun,
    out: &mpsc::Sender<(WorkerId, WorkerMsg)>,
    inbox: &mut mpsc::UnboundedReceiver<WorkerInput>,
    cancel: &mut watch::Receiver<bool>,
) -> Ending {
    refresh_settings(&mut run.setup).await;
    let started = tokio::select! {
        biased;
        () = cancelled(cancel) => None,
        servers = crate::agent_tools::mcp::start(
            &run.setup.mcp_config,
            &run.setup.secrets,
            AgentRole::Worker,
        ) => Some(servers),
    };
    let Some(servers) = started else {
        return Ending::Cancelled;
    };
    if run.agent.is_none() {
        let built = tokio::select! {
            biased;
            () = cancelled(cancel) => None,
            built = build(&run.setup, servers.registry.clone()) => Some(built),
        };
        match built {
            Some(Ok(agent)) => run.agent = Some(agent),
            Some(Err(error)) => {
                shut_down(servers.clients).await;
                return Ending::Error(error);
            }
            None => {
                shut_down(servers.clients).await;
                return Ending::Cancelled;
            }
        }
    }
    let ending = match run.agent.as_mut() {
        Some(agent) => {
            // A kept loop (a revival) takes the model and MCP tools in force
            // now; a fresh one was just built with them.
            agent
                .planner_mut()
                .retarget(Arc::clone(&run.setup.provider), servers.registry.clone());
            agent.set_mcp_registry(servers.registry.clone());
            for failure in &servers.failures {
                agent.note_tool_failure(failure);
            }
            steps(agent, &run.setup, &servers.clients, out, inbox, cancel).await
        }
        None => Ending::Error("the worker could not start".into()),
    };
    shut_down(servers.clients).await;
    ending
}

/// Reads the MCP servers, their approvals and the memory switch from the
/// saved config, as the main agent does at every run, so a worker never acts
/// on an approval the user has since revoked.
async fn refresh_settings(setup: &mut WorkerSetup) {
    let Some((path, gate)) = &setup.config_persistence else {
        return;
    };
    let guard = gate.lock().await;
    let path = path.clone();
    let loaded = tokio::task::spawn_blocking(move || crate::load_config(&path)).await;
    drop(guard);
    if let Ok(Ok(config)) = loaded {
        setup.mcp_config = config.mcp;
        setup.memory_enabled = config.memory.enabled;
    } else {
        tracing::warn!("a worker could not reread the saved config; using the last one");
    }
}

/// Why a failed plan ends the worker as blocked rather than failed: the
/// Hamnava credits it runs on are spent or no longer available.
fn credits_block(provider: &dyn Provider, error: &hamnava_agent::AgentError) -> Option<String> {
    use hamnava_llm::ProviderError as P;
    if provider.id() != hamnava_llm::ProviderId::Credits {
        return None;
    }
    let hamnava_agent::AgentError::Provider(source) = error else {
        return None;
    };
    matches!(
        source.downcast_ref::<P>(),
        Some(P::Refused(_) | P::Auth(_) | P::SecretUnavailable(_))
    )
    .then(|| "Hamnava credits ran out or the account signed out".to_string())
}

async fn build(
    setup: &WorkerSetup,
    registry: hamnava_agent::schema::McpToolRegistry,
) -> Result<WorkerLoop, String> {
    let conn = (setup.ledger_opener)(Arc::clone(&setup.secrets)).await?;
    let policy = PolicyFile::load_bundled().map_err(|e| e.to_string())?;
    let provider = CoreLlmProviderAdapter::new(
        Arc::clone(&setup.provider),
        crate::prompt::worker_system_prompt(&crate::agent_run::always_hidden()),
        ObservationSlot::default(),
    )
    .with_mcp_registry(registry.clone());
    let mut agent = AgentLoop::new(
        setup.run_id.clone(),
        setup.goal.clone(),
        Ledger::new(MemoryLedgerStore::new(conn)),
        policy,
        provider,
        setup.limits,
        crate::agent_run::policy_context(),
    )
    .with_mcp_registry(registry)
    .with_role(AgentRole::Worker)
    .with_builtin_restrictions(Vec::new(), crate::agent_run::always_hidden())
    .with_context_source(Arc::new(crate::agent_tools::toolbox::FileFacts {
        inner: None,
        base: crate::agent_run::policy_context(),
        guard: setup.tools.guard.clone(),
    }));
    agent.known_urls().learn_all(&setup.known_urls);
    Ok(agent)
}

/// Ends the run as cancelled, completing any pending ledger row.
fn cancel_run(agent: &mut WorkerLoop, reason: &str, ending: Ending) -> Ending {
    if let Err(error) = agent.cancel(reason) {
        tracing::warn!(%error, "a cancelled worker could not complete its ledger row");
    }
    ending
}

async fn send(out: &mpsc::Sender<(WorkerId, WorkerMsg)>, id: WorkerId, msg: WorkerMsg) {
    // The supervisor outlives its workers; a closed channel means it is gone.
    let _ = out.send((id, msg)).await;
}

#[allow(clippy::too_many_lines)] // one linear state machine reads best in one place
async fn steps(
    agent: &mut WorkerLoop,
    setup: &WorkerSetup,
    clients: &HashMap<String, Connection>,
    out: &mpsc::Sender<(WorkerId, WorkerMsg)>,
    inbox: &mut mpsc::UnboundedReceiver<WorkerInput>,
    cancel: &mut watch::Receiver<bool>,
) -> Ending {
    let id = setup.id;
    loop {
        // Messages and blocks that arrived during the last step.
        while let Ok(input) = inbox.try_recv() {
            match input {
                WorkerInput::Message { text, known_urls } => {
                    // A finished worker plans again, or it would end with the message unread.
                    if agent.state() == AgentState::Done {
                        agent.revive(setup.limits);
                    }
                    agent.known_urls().learn_all(&known_urls);
                    agent.push_message("main agent", &text);
                }
                WorkerInput::Block(reason) => {
                    return cancel_run(agent, &reason, Ending::Blocked(reason.clone()));
                }
                // A decision for an approval that is no longer asked.
                WorkerInput::Decision { .. } => {}
            }
        }
        let step = tokio::select! {
            biased;
            () = cancelled(cancel) => None,
            step = agent.run_step() => Some(step),
        };
        let report = match step {
            None => return cancel_run(agent, "stopped", Ending::Cancelled),
            Some(Err(error)) => {
                return credits_block(setup.provider.as_ref(), &error)
                    .map_or_else(|| Ending::Error(error.to_string()), Ending::Blocked);
            }
            Some(Ok(report)) => report,
        };
        let call = match report.state {
            // Something arrived while the last plan was written: read it before ending.
            AgentState::Done if !inbox.is_empty() => continue,
            AgentState::Done | AgentState::Paused => break,
            AgentState::AwaitingConfirm => {
                let Some(prompt) = report.confirm else { break };
                let details = crate::agent_tools::mcp::confirm_details(agent.pending_call());
                let action_id = ActionId::new();
                send(out, id, WorkerMsg::Status(WorkerStatus::WaitingApproval)).await;
                send(
                    out,
                    id,
                    WorkerMsg::Approval {
                        action_id,
                        summary: prompt.summary,
                        risk: crate::agent_run::risk_for_card(prompt.risk),
                        details: details.clone(),
                    },
                )
                .await;
                let asked = Instant::now();
                let (approved, always_allow) = loop {
                    let input = tokio::select! {
                        biased;
                        () = cancelled(cancel) => None,
                        input = inbox.recv() => Some(input),
                    };
                    match input {
                        None | Some(None) => {
                            return cancel_run(agent, "stopped", Ending::Cancelled);
                        }
                        Some(Some(WorkerInput::Decision {
                            action_id: answered,
                            approved,
                            always_allow,
                        })) if answered == action_id => break (approved, always_allow),
                        Some(Some(WorkerInput::Message { text, known_urls })) => {
                            agent.known_urls().learn_all(&known_urls);
                            agent.push_message("main agent", &text);
                        }
                        Some(Some(WorkerInput::Block(reason))) => {
                            return cancel_run(agent, &reason, Ending::Blocked(reason.clone()));
                        }
                        Some(Some(WorkerInput::Decision { .. })) => {}
                    }
                };
                agent.exclude_wait(asked.elapsed());
                send(out, id, WorkerMsg::Status(WorkerStatus::Working)).await;
                if approved && always_allow {
                    if let Some(details) = details {
                        if crate::agent_tools::mcp::persist_allow(
                            setup.config_persistence.as_ref(),
                            &details.server,
                            &details.tool,
                        )
                        .await
                        {
                            agent.allow_mcp_tool(&details.server, &details.tool);
                        }
                    }
                }
                match agent.resolve_confirm(approved) {
                    Ok(resolved) => resolved.execute,
                    Err(error) => return Ending::Error(error.to_string()),
                }
            }
            AgentState::Executing => report.execute,
            // A worker has no ask_user; anything else just plans again.
            AgentState::AwaitingAnswer => {
                return cancel_run(
                    agent,
                    "a worker cannot ask the user",
                    Ending::Error("a worker cannot ask the user".into()),
                );
            }
            AgentState::Planning | AgentState::Observing => None,
        };
        let Some(call) = call else { continue };
        let result = tokio::select! {
            biased;
            () = cancelled(cancel) => None,
            result = perform(&call, setup, clients, out) => Some(result),
        };
        let Some(result) = result else {
            return cancel_run(agent, "stopped", Ending::Cancelled);
        };
        let result = result.map(|outcome| crate::agent_run::learn(agent, outcome));
        if let Err(error) = agent.record_outcome(result) {
            return Ending::Error(error.to_string());
        }
    }
    if let Some(report) = agent.report() {
        return Ending::Report(report.clone());
    }
    if agent.state() == AgentState::Done {
        return Ending::Answered(agent.response().unwrap_or_default());
    }
    let reason = match agent.stop_reason().as_deref() {
        Some("max_steps reached") => "The worker reached its step limit before finishing.",
        Some("max_seconds reached") => "The worker reached its time limit before finishing.",
        Some("max_consecutive_failures reached") => {
            "The worker stopped after repeated tool failures."
        }
        Some("repeated_actions") => "The worker kept repeating the same actions.",
        _ => "The worker stopped before reporting.",
    };
    Ending::Budget(agent.last_failure().map_or_else(
        || reason.to_owned(),
        |failure| {
            format!(
                "{reason} Last failure: {}",
                failure.chars().take(1000).collect::<String>()
            )
        },
    ))
}

async fn perform(
    call: &ToolCall,
    setup: &WorkerSetup,
    clients: &HashMap<String, Connection>,
    out: &mpsc::Sender<(WorkerId, WorkerMsg)>,
) -> Result<crate::agent_tools::ToolOutcome, String> {
    if let Some(result) = crate::agent_tools::perform_tool(&setup.tools, call).await {
        return result;
    }
    perform_own(call, setup, clients, out)
        .await
        .map(|text| crate::agent_tools::ToolOutcome::text(&text))
}

/// The worker's own tools: MCP, memory, its task list and its report.
async fn perform_own(
    call: &ToolCall,
    setup: &WorkerSetup,
    clients: &HashMap<String, Connection>,
    out: &mpsc::Sender<(WorkerId, WorkerMsg)>,
) -> Result<String, String> {
    match call {
        ToolCall::Mcp {
            server,
            tool,
            arguments,
        } => crate::agent_tools::mcp::call(clients, server, tool, arguments).await,
        ToolCall::Recall { query } => {
            if !setup.memory_enabled {
                return Err("memory is turned off in Settings".into());
            }
            let key = crate::memory_extraction::load_db_key(&setup.secrets)
                .await
                .map_err(|e| e.to_string())?;
            crate::agent_tools::memory_tools::recall(
                &crate::memory_extraction::memory_db_path(),
                &key,
                query,
            )
            .await
        }
        ToolCall::SetTasks { tasks } => {
            send(out, setup.id, WorkerMsg::Tasks(tasks.clone())).await;
            Ok("task list updated".into())
        }
        ToolCall::Report(_) => Ok("report received".into()),
        // The loop refuses anything else by role before it is handed out.
        other => Err(format!("{} is not available to a worker", other.name())),
    }
}
