//! Work for the next turn that does not depend on the user's words, begun
//! while they are still speaking.
//!
//! A head start opens the audit database and starts the user's servers and
//! connected apps. It sends nothing the user said or showed. The run that
//! follows claims it; one that is never claimed closes itself.

use std::sync::Arc;
use std::time::Duration;

use hamnava_agent::role::AgentRole;
use hamnava_secrets::SecretStore;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use hamnava_llm::{PreparedChat, Provider};

use crate::agent_tools::mcp::{self, ConfigPersistence, RunServers};
use crate::agents::LedgerOpener;
use crate::McpConfig;

/// Longest a head start waits for its turn: the longest recording plus
/// transcription and a moment to review the words.
const CLAIM_WAIT: Duration = Duration::from_secs(90);

/// What a head start has ready for the run.
pub struct Prepared {
    /// The audit database, when it opened.
    pub conn: Option<rusqlite::Connection>,
    /// The servers, with the configuration they were started from.
    pub servers: Option<(McpConfig, RunServers)>,
    /// The first model request, opened and waiting for the user's words.
    /// Built for exactly the tools of `servers`.
    pub chat: Option<Box<dyn PreparedChat>>,
}

impl Prepared {
    /// Closes everything that was started.
    async fn close(self) {
        if let Some((_, servers)) = self.servers {
            mcp::shut_down(servers.clients).await;
        }
    }
}

/// What a head start is given to work with.
pub struct Sources {
    pub ledger_opener: LedgerOpener,
    pub secrets: Arc<dyn SecretStore>,
    /// Used when the settings file cannot be read.
    pub mcp_config: McpConfig,
    pub config_persistence: Option<ConfigPersistence>,
    /// Opens the first model request early. `None` prepares no request.
    pub chat: Option<ChatSource>,
}

/// What the first model request is opened from.
pub struct ChatSource {
    pub provider: Arc<dyn Provider>,
    /// The agent's system prompt for a user's turn.
    pub system_prompt: String,
    /// Built-in tools the run will not offer.
    pub builtin_never: Vec<String>,
}

impl ChatSource {
    /// Opens the request a run with `servers` will make first. It carries
    /// the system prompt and tool definitions only.
    async fn open(self, servers: &RunServers) -> Option<Box<dyn PreparedChat>> {
        let mut schemas = hamnava_agent::schema::schemas_for(AgentRole::Main, &servers.registry);
        schemas.retain(|schema| !self.builtin_never.contains(&schema.name));
        let prefix = crate::agent_wiring::plan_prefix(self.system_prompt, &schemas);
        self.provider.prepare(prefix).await
    }
}

type ClaimRequest = oneshot::Sender<Prepared>;

/// A head start in progress or waiting for its turn.
pub struct HeadStart {
    claim: oneshot::Sender<ClaimRequest>,
    task: JoinHandle<()>,
}

impl HeadStart {
    /// Begins preparing a user's turn.
    pub(crate) fn begin(sources: Sources) -> Self {
        Self::begin_with(sources, CLAIM_WAIT)
    }

    fn begin_with(sources: Sources, wait: Duration) -> Self {
        let (claim, claimed) = oneshot::channel::<ClaimRequest>();
        let task = tokio::spawn(async move {
            let started = std::time::Instant::now();
            let (mut prepared, chat) = prepare(sources).await;
            let mut claimed = std::pin::pin!(claimed);
            // A run that arrives first does not wait for the request to open.
            let early = match (chat, prepared.servers.as_ref()) {
                (Some(chat), Some((_, servers))) => {
                    tokio::select! {
                        biased;
                        claim = claimed.as_mut() => Some(claim),
                        chat = chat.open(servers) => {
                            prepared.chat = chat;
                            None
                        }
                    }
                }
                _ => None,
            };
            tracing::info!(
                stage = "head_start_ready",
                elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "turn progress"
            );
            let left = wait.saturating_sub(started.elapsed());
            let claim = match early {
                Some(claim) => Ok(claim),
                None => tokio::time::timeout(left, claimed).await,
            };
            match claim {
                Ok(Ok(reply)) => {
                    // The run was dropped before it could take this.
                    if let Err(prepared) = reply.send(prepared) {
                        prepared.close().await;
                    }
                }
                Ok(Err(_)) | Err(_) => prepared.close().await,
            }
        });
        Self { claim, task }
    }

    /// Whether this head start has ended, used or not.
    pub(crate) fn is_over(&self) -> bool {
        self.task.is_finished()
    }

    /// Hands this head start to a run. `None` when it already expired.
    pub(crate) fn claim(self) -> Option<Claimed> {
        let (reply, prepared) = oneshot::channel();
        self.claim.send(reply).ok()?;
        Some(Claimed {
            prepared,
            task: self.task,
        })
    }

    /// Stops this head start and waits until what it started is gone.
    pub(crate) async fn cancel(self) {
        drop(self.claim);
        let _ = self.task.await;
    }
}

/// A head start that belongs to one run.
pub struct Claimed {
    prepared: oneshot::Receiver<Prepared>,
    task: JoinHandle<()>,
}

impl Claimed {
    /// Waits for the preparation to finish and takes its results.
    ///
    /// Dropping this future is safe: the head start then closes what it
    /// started and ends by itself.
    pub(crate) async fn take(self) -> Option<Prepared> {
        let prepared = self.prepared.await.ok();
        let _ = self.task.await;
        prepared
    }
}

/// The audit database and servers for a run: the head start's where it
/// has them, opened now where it does not. Servers are closed again when
/// the database cannot be opened, because the run then does not start.
pub async fn resources(
    head_start: Option<Claimed>,
    opener: &LedgerOpener,
    secrets: &Arc<dyn SecretStore>,
) -> (Result<rusqlite::Connection, String>, Ahead) {
    let prepared = match head_start {
        Some(head_start) => head_start.take().await,
        None => None,
    };
    let (conn, ahead) = prepared.map_or_else(
        || (None, Ahead::default()),
        |prepared| {
            let ahead = Ahead {
                servers: prepared.servers,
                chat: prepared.chat,
            };
            (prepared.conn, ahead)
        },
    );
    let conn = match conn {
        Some(conn) => Ok(conn),
        None => opener(Arc::clone(secrets)).await,
    };
    if conn.is_ok() {
        return (conn, ahead);
    }
    if let Some((_, servers)) = ahead.servers {
        mcp::shut_down(servers.clients).await;
    }
    (conn, Ahead::default())
}

/// What a run starts with when it was prepared for: nothing, by default.
#[derive(Default)]
pub struct Ahead {
    /// Servers already started, with the configuration they came from.
    /// Used only when that configuration is still the current one.
    pub servers: Option<(McpConfig, RunServers)>,
    /// The first model request, already open. Used only with `servers`.
    pub chat: Option<Box<dyn PreparedChat>>,
}

async fn prepare(sources: Sources) -> (Prepared, Option<ChatSource>) {
    let Sources {
        ledger_opener,
        secrets,
        mcp_config,
        config_persistence,
        chat,
    } = sources;
    let ledger = async {
        let started = std::time::Instant::now();
        let opened = ledger_opener(Arc::clone(&secrets)).await;
        tracing::info!(
            stage = "head_start_ledger",
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "turn progress"
        );
        match opened {
            Ok(conn) => Some(conn),
            Err(error) => {
                tracing::debug!(%error, "head start could not open the ledger");
                None
            }
        }
    };
    let servers = async {
        let config = reread(mcp_config, config_persistence.as_ref()).await;
        let servers = mcp::start(&config, &secrets, AgentRole::Main).await;
        (config, servers)
    };
    let (conn, servers) = tokio::join!(ledger, servers);
    let prepared = Prepared {
        conn,
        servers: Some(servers),
        chat: None,
    };
    (prepared, chat)
}

/// The servers section of the settings file, or `fallback` when it cannot be read.
pub async fn reread(fallback: McpConfig, persistence: Option<&ConfigPersistence>) -> McpConfig {
    let Some((path, gate)) = persistence else {
        return fallback;
    };
    let guard = gate.lock().await;
    let path = path.clone();
    let loaded = tokio::task::spawn_blocking(move || crate::load_config(&path)).await;
    drop(guard);
    match loaded {
        Ok(Ok(config)) => config.mcp,
        _ => fallback,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn sources(opened: &Arc<AtomicUsize>) -> Sources {
        let opened = Arc::clone(opened);
        Sources {
            ledger_opener: Arc::new(move |_secrets| {
                opened.fetch_add(1, Ordering::SeqCst);
                Box::pin(async {
                    let mut conn =
                        rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?;
                    hamnava_memory::SqliteSchemaMigrator
                        .migrate_to_latest(&mut conn)
                        .map_err(|e| e.to_string())?;
                    Ok(conn)
                })
            }),
            secrets: Arc::new(hamnava_secrets::NullSecretStore::unavailable()),
            mcp_config: McpConfig::default(),
            config_persistence: None,
            chat: None,
        }
    }

    #[tokio::test]
    async fn a_claimed_head_start_hands_over_what_it_prepared() {
        let opened = Arc::new(AtomicUsize::new(0));
        let head = HeadStart::begin(sources(&opened));
        let prepared = head
            .claim()
            .expect("not expired")
            .take()
            .await
            .expect("prepared");
        assert!(prepared.conn.is_some());
        let (config, servers) = prepared.servers.expect("servers");
        assert_eq!(config, McpConfig::default());
        assert!(servers.clients.is_empty());
        assert_eq!(opened.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_unclaimed_head_start_ends_by_itself() {
        let opened = Arc::new(AtomicUsize::new(0));
        let head = HeadStart::begin_with(sources(&opened), Duration::from_millis(20));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !head.is_over() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("expires");
        assert!(head.claim().is_none());
    }

    #[tokio::test]
    async fn a_cancelled_head_start_is_gone_when_cancel_returns() {
        let opened = Arc::new(AtomicUsize::new(0));
        let head = HeadStart::begin(sources(&opened));
        tokio::time::timeout(Duration::from_secs(5), head.cancel())
            .await
            .expect("cancel returns");
    }

    #[tokio::test]
    async fn a_dropped_claim_does_not_strand_the_head_start() {
        let opened = Arc::new(AtomicUsize::new(0));
        let head = HeadStart::begin(sources(&opened));
        let Claimed { prepared, task } = head.claim().expect("not expired");
        drop(prepared);
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("ends")
            .expect("no panic");
    }

    #[tokio::test]
    async fn settings_that_cannot_be_read_fall_back() {
        let fallback = McpConfig::default();
        assert_eq!(reread(fallback.clone(), None).await, fallback);
    }
}
