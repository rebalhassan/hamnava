//! Production [`AgentProvider`] and [`LedgerStore`] for `hamnava-agent`.
//!
//! The agent crate leaves both abstract; this module backs them with the
//! real LLM provider and the `SQLCipher` `agent_ledger` table.
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures_util::StreamExt;
use hamnava_agent::ledger::{LedgerHead, LedgerStore};
use hamnava_agent::{
    loop_::MAX_BATCH, AgentError, AgentProvider, LedgerEntry, PlanStream, PlannedCall, PolicyClass,
    ToolCall, ToolSchema,
};
use hamnava_llm::{
    ChatEvent, ChatPrefix, ChatRequest, PreparedChat, Provider, ProviderError, StopReason, ToolDef,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::time::Duration;
use tokio::sync::mpsc;

/// Output budget for one planning turn: room for a full batch of calls,
/// including long `type_text` payloads.
const PLAN_MAX_TOKENS: u32 = 4096;
/// Extra attempts after a transient provider failure.
const PLAN_RETRIES: u32 = 2;
/// Cap on how long a rate-limit header can make the agent wait.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);

/// The tool definitions a planning request carries for `schema`.
fn plan_tools(schema: &[ToolSchema]) -> Vec<ToolDef> {
    schema
        .iter()
        .map(|s| ToolDef {
            name: s.name.clone(),
            description: s.description.clone(),
            input_schema: s.input_schema.clone(),
        })
        .collect()
}

/// Everything a planning request holds before the prompt and any
/// screenshot, so the request can be opened ahead of both.
pub(crate) fn plan_prefix(system_prompt: String, schema: &[ToolSchema]) -> ChatPrefix {
    ChatPrefix {
        system_prompt,
        image: None,
        tool_schema: Some(plan_tools(schema)),
        max_tokens: PLAN_MAX_TOKENS,
    }
}

/// Where `observe` leaves its screenshot for the next planning turn.
pub type ObservationSlot = Arc<Mutex<Option<hamnava_llm::ImagePayload>>>;

/// [`AgentProvider`] over a real `hamnava_llm::Provider`.
pub struct CoreLlmProviderAdapter {
    inner: Arc<dyn Provider>,
    system_prompt: String,
    observation: ObservationSlot,
    mcp_registry: hamnava_agent::schema::McpToolRegistry,
    /// A request opened before the run began, for its first plan only.
    prepared: Mutex<Option<Box<dyn PreparedChat>>>,
}

impl CoreLlmProviderAdapter {
    /// Wraps `inner`; `system_prompt` is the product-owned agent prompt.
    /// A screenshot placed in `observation` is attached to the next plan
    /// request and then cleared, so a stale screen is never sent twice.
    #[must_use]
    pub fn new(
        inner: Arc<dyn Provider>,
        system_prompt: String,
        observation: ObservationSlot,
    ) -> Self {
        Self {
            inner,
            system_prompt,
            observation,
            mcp_registry: hamnava_agent::schema::McpToolRegistry::default(),
            prepared: Mutex::new(None),
        }
    }

    /// Gives the first plan a request that is already open. It is used
    /// once; a request that no longer matches is sent the ordinary way.
    #[must_use]
    pub(crate) fn with_prepared(self, prepared: Option<Box<dyn PreparedChat>>) -> Self {
        Self {
            prepared: Mutex::new(prepared),
            ..self
        }
    }

    /// Adds the run's enabled MCP names to tool-call parsing.
    #[must_use]
    pub fn with_mcp_registry(mut self, registry: hamnava_agent::schema::McpToolRegistry) -> Self {
        self.mcp_registry = registry;
        self
    }

    /// Points a kept planner at `inner` and `registry`, as a revived worker
    /// takes the session's current model and MCP tools.
    pub fn retarget(
        &mut self,
        inner: Arc<dyn Provider>,
        registry: hamnava_agent::schema::McpToolRegistry,
    ) {
        self.inner = inner;
        self.mcp_registry = registry;
    }
}

#[async_trait]
impl AgentProvider for CoreLlmProviderAdapter {
    fn max_context(&self) -> Option<u32> {
        Some(self.inner.capabilities().max_context)
    }

    async fn plan(&self, prompt: &str, schema: &[ToolSchema]) -> Result<PlannedCall, AgentError> {
        let tools = plan_tools(schema);
        let request = ChatRequest {
            system_prompt: self.system_prompt.clone(),
            memory_context: None,
            user_turn: prompt.to_string(),
            image: self
                .observation
                .lock()
                .ok()
                .and_then(|mut slot| slot.take()),
            tool_schema: Some(tools),
            max_tokens: PLAN_MAX_TOKENS,
        };
        // Nothing has executed until a plan returns, so a failed attempt is safe to repeat.
        let mut attempt = 0;
        let mut prepared = self.prepared.lock().ok().and_then(|mut slot| slot.take());
        loop {
            let result = self.plan_once(request.clone(), prepared.take()).await;
            let delay = match &result {
                Err(AgentError::Provider(e)) if attempt < PLAN_RETRIES => {
                    e.downcast_ref::<ProviderError>().and_then(retry_delay)
                }
                _ => None,
            };
            let Some(delay) = delay else { return result };
            attempt += 1;
            tracing::warn!(attempt, ?delay, "provider failed, retrying plan");
            tokio::time::sleep(delay).await;
        }
    }
}

/// Validates a plan's remaining calls as they stream in, until the first
/// invalid one or the loop stops listening. Text after the first call is
/// not kept as the note.
async fn forward_calls(
    mut stream: futures_util::stream::BoxStream<'static, Result<ChatEvent, ProviderError>>,
    registry: hamnava_agent::schema::McpToolRegistry,
    calls: mpsc::Sender<ToolCall>,
    rejected: tokio::sync::oneshot::Sender<String>,
) {
    while let Some(event) = stream.next().await {
        match event {
            Ok(ChatEvent::ToolCall { name, input, .. }) => {
                let raw = serde_json::json!({ "name": name, "input": input });
                match ToolCall::from_json_with(raw, &registry) {
                    Ok(call) => {
                        if calls.send(call).await.is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "dropping planned actions after an invalid one");
                        // The loop may have stopped listening; then nobody needs the reason.
                        let _ = rejected.send(error.to_string());
                        return;
                    }
                }
            }
            Ok(_) => {}
            // A reply cut off mid-batch still yields the calls that arrived whole.
            Err(error) => {
                tracing::warn!(%error, "plan stream ended early; keeping the calls received");
                return;
            }
        }
    }
}

/// Wait before retrying a transient provider failure; `None` means do not retry.
fn retry_delay(error: &ProviderError) -> Option<Duration> {
    match error {
        ProviderError::RateLimit { retry_after } => {
            Some((*retry_after).clamp(Duration::from_secs(1), MAX_RETRY_WAIT))
        }
        ProviderError::Timeout | ProviderError::Network(_) => Some(Duration::from_secs(1)),
        _ => None,
    }
}

impl CoreLlmProviderAdapter {
    async fn plan_once(
        &self,
        request: ChatRequest,
        mut prepared: Option<Box<dyn PreparedChat>>,
    ) -> Result<PlannedCall, AgentError> {
        let provider_error = |e: ProviderError| AgentError::Provider(Box::new(e));
        if let (Some(prepared), Some(image)) = (prepared.as_mut(), request.image.as_ref()) {
            prepared.send_image(image).await;
        }
        let mut stream = hamnava_llm::finish_or_complete(self.inner.as_ref(), prepared, request)
            .await
            .map_err(provider_error)?;
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            let event = event.map_err(provider_error)?;
            match event {
                ChatEvent::ToolCall { name, input, .. } => {
                    let first = serde_json::json!({ "name": name, "input": input });
                    let first = ToolCall::from_json_with(first, &self.mcp_registry)?;
                    // The first call runs now; the rest arrive while it does.
                    let (calls, planned) = mpsc::channel(MAX_BATCH);
                    let (reject, rejected) = tokio::sync::oneshot::channel();
                    let reader = tokio::spawn(forward_calls(
                        stream,
                        self.mcp_registry.clone(),
                        calls,
                        reject,
                    ));
                    let rest = PlanStream::new(planned, Some(reader.abort_handle()))
                        .with_rejection(rejected);
                    return Ok(PlannedCall::Stream(first, text, rest));
                }
                ChatEvent::TextDelta { text: delta } => text.push_str(&delta),
                ChatEvent::Done {
                    stop_reason: StopReason::MaxTokens,
                } if text.trim().is_empty() => {
                    return Err(AgentError::InvalidToolCall(
                        "the model used its whole token budget before replying or calling a tool"
                            .into(),
                    ));
                }
                ChatEvent::Started { .. } | ChatEvent::Usage(_) | ChatEvent::Done { .. } => {}
            }
        }
        let raw_calls = text_actions(&text).unwrap_or_default();
        if raw_calls.is_empty() {
            return Ok(PlannedCall::Text(text));
        }
        // The text was the action list itself, not a note.
        text.clear();
        self.validate_prefix(raw_calls)
            .map(|calls| PlannedCall::Tools(calls, text))
    }

    /// Validates calls in order, keeping those before the first invalid
    /// one; an invalid first call is the error.
    fn validate_prefix(
        &self,
        raw_calls: Vec<serde_json::Value>,
    ) -> Result<Vec<ToolCall>, AgentError> {
        let mut calls = Vec::new();
        for raw in raw_calls {
            match ToolCall::from_json_with(raw, &self.mcp_registry) {
                Ok(call) => calls.push(call),
                Err(error) if calls.is_empty() => return Err(error),
                Err(error) => {
                    tracing::warn!(%error, "dropping planned actions after an invalid one");
                    break;
                }
            }
        }
        Ok(calls)
    }
}

/// Reads a `[{"tool": .., "input": {..}}, ..]` action list written as text
/// by models without native tool calls. The whole reply must be the array,
/// bare or in one fenced `json` block: an answer that quotes an array (say,
/// from the screen) stays a reply. `None` unless every entry has that shape.
fn text_actions(text: &str) -> Option<Vec<serde_json::Value>> {
    let trimmed = text.trim();
    let candidate = trimmed
        .strip_prefix("```json")
        .and_then(|rest| rest.strip_suffix("```"))
        .unwrap_or(trimmed);
    let entries: Vec<serde_json::Value> = serde_json::from_str(candidate.trim()).ok()?;
    entries
        .into_iter()
        .map(|entry| {
            let tool = entry.get("tool")?.as_str()?;
            let input = entry
                .get("input")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            Some(serde_json::json!({ "name": tool, "input": input }))
        })
        .collect::<Option<Vec<_>>>()
        .filter(|calls| !calls.is_empty())
}

/// [`LedgerStore`] over the `agent_ledger` table `hamnava-memory` owns,
/// plus its `agent_ledger_head` record of each run's chain end.
///
/// The head is written in the same transaction as every row change, so a
/// truncated tail is always detectable against it.
pub struct MemoryLedgerStore {
    conn: Mutex<Connection>,
}

fn storage<E: std::fmt::Display>(e: E) -> AgentError {
    AgentError::Storage(e.to_string())
}

const fn class_text(class: PolicyClass) -> &'static str {
    match class {
        PolicyClass::Auto => "auto",
        PolicyClass::Confirm => "confirm",
        PolicyClass::Blocked => "blocked",
    }
}

fn class_from_text(text: &str) -> Result<PolicyClass, AgentError> {
    match text {
        "auto" => Ok(PolicyClass::Auto),
        "confirm" => Ok(PolicyClass::Confirm),
        "blocked" => Ok(PolicyClass::Blocked),
        other => Err(AgentError::Storage(format!("unknown decision `{other}`"))),
    }
}

fn hash_from_blob(blob: &[u8]) -> Result<[u8; 32], AgentError> {
    <[u8; 32]>::try_from(blob).map_err(|_| AgentError::Storage("hash is not 32 bytes".into()))
}

impl MemoryLedgerStore {
    /// Wraps a connection that has already been migrated to the latest
    /// `hamnava-memory` schema.
    #[must_use]
    pub const fn new(conn: Connection) -> Self {
        Self {
            conn: Mutex::new(conn),
        }
    }

    /// The chain end recorded for `run_id`, or `None` for an unknown run.
    ///
    /// # Errors
    /// Returns [`AgentError::Storage`] on a database failure.
    pub fn head(&self, run_id: &str) -> Result<Option<LedgerHead>, AgentError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| storage("ledger lock poisoned"))?;
        let row: Option<(i64, Vec<u8>)> = conn
            .query_row(
                "SELECT len, hash FROM agent_ledger_head WHERE run_id = ?1",
                params![run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(storage)?;
        drop(conn);
        row.map(|(len, hash)| {
            Ok(LedgerHead {
                len: u32::try_from(len).map_err(storage)?,
                hash: hash_from_blob(&hash)?,
            })
        })
        .transpose()
    }
}

impl LedgerStore for MemoryLedgerStore {
    fn insert_pending(&self, run_id: &str, entry: &LedgerEntry) -> Result<(), AgentError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| storage("ledger lock poisoned"))?;
        let args_json = serde_json::to_string(&entry.tool_call).map_err(storage)?;
        let at = i64::try_from(entry.timestamp_ms).map_err(storage)?;
        let tx = conn.transaction().map_err(storage)?;
        tx.execute(
            "INSERT INTO agent_ledger \
             (run_id, seq, at, tool, args_json, decision, rule_id, outcome, prev_hash, hash) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
            params![
                run_id,
                entry.step,
                at,
                entry.tool_call.name(),
                args_json,
                class_text(entry.class),
                entry.rule_id,
                entry.prev_hash.as_slice(),
                entry.hash.as_slice(),
            ],
        )
        .map_err(storage)?;
        tx.execute(
            "INSERT INTO agent_ledger_head (run_id, len, hash) VALUES (?1, 1, ?2) \
             ON CONFLICT(run_id) DO UPDATE SET len = len + 1, hash = excluded.hash",
            params![run_id, entry.hash.as_slice()],
        )
        .map_err(storage)?;
        let committed = tx.commit().map_err(storage);
        drop(conn);
        committed
    }

    fn complete(
        &self,
        run_id: &str,
        seq: u32,
        outcome: &str,
        hash: &[u8; 32],
    ) -> Result<(), AgentError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| storage("ledger lock poisoned"))?;
        let tx = conn.transaction().map_err(storage)?;
        let changed = tx
            .execute(
                "UPDATE agent_ledger SET outcome = ?1, hash = ?2 WHERE run_id = ?3 AND seq = ?4",
                params![outcome, hash.as_slice(), run_id, seq],
            )
            .map_err(storage)?;
        if changed != 1 {
            return Err(storage(format!("no ledger row {run_id}/{seq} to complete")));
        }
        // Only the newest row's seal is the chain end; completing it moves
        // the head's hash with it.
        tx.execute(
            "UPDATE agent_ledger_head SET hash = ?1 \
             WHERE run_id = ?2 AND ?3 = (SELECT max(seq) FROM agent_ledger WHERE run_id = ?2)",
            params![hash.as_slice(), run_id, seq],
        )
        .map_err(storage)?;
        let committed = tx.commit().map_err(storage);
        drop(conn);
        committed
    }

    fn rows(&self, run_id: &str) -> Result<Vec<LedgerEntry>, AgentError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| storage("ledger lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT seq, at, args_json, decision, rule_id, outcome, prev_hash, hash \
                 FROM agent_ledger WHERE run_id = ?1 ORDER BY seq",
            )
            .map_err(storage)?;
        let raw = stmt
            .query_map(params![run_id], |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Vec<u8>>(6)?,
                    r.get::<_, Vec<u8>>(7)?,
                ))
            })
            .map_err(storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage)?;
        drop(stmt);
        drop(conn);
        raw.into_iter()
            .map(|(step, at, args, decision, rule_id, outcome, prev, hash)| {
                Ok(LedgerEntry {
                    step,
                    tool_call: serde_json::from_str(&args).map_err(storage)?,
                    class: class_from_text(&decision)?,
                    rule_id,
                    outcome,
                    prev_hash: hash_from_blob(&prev)?,
                    hash: hash_from_blob(&hash)?,
                    timestamp_ms: u64::try_from(at).map_err(storage)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use hamnava_agent::ledger::{verify_chain, verify_chain_to, Ledger};
    use hamnava_llm::testing::{MockProvider, MockResponse};
    use hamnava_llm::ProviderId;
    use hamnava_memory::SqliteSchemaMigrator;

    use super::*;

    #[test]
    fn the_planner_knows_how_much_its_model_can_hold() {
        let model = Arc::new(MockProvider::new(ProviderId::Anthropic));
        let expected = model.capabilities().max_context;
        let planner = CoreLlmProviderAdapter::new(model, String::new(), ObservationSlot::default());
        assert_eq!(planner.max_context(), Some(expected));
    }

    fn migrated() -> Connection {
        let mut conn = Connection::open_in_memory().expect("in-memory db");
        SqliteSchemaMigrator
            .migrate_to_latest(&mut conn)
            .expect("migrate");
        conn
    }

    /// Runs a three-row chain through a real `Ledger` over `store`.
    fn run_three_steps(store: MemoryLedgerStore) -> Ledger<MemoryLedgerStore> {
        let mut ledger = Ledger::new(store);
        ledger
            .append_pending("r1", 0, ToolCall::Observe, PolicyClass::Auto, None)
            .expect("append 0");
        ledger.complete("r1", 0, "executed").expect("complete 0");
        ledger
            .append_pending(
                "r1",
                1,
                ToolCall::MovePointer {
                    u: 0.5,
                    v: 0.5,
                    monitor: "0".into(),
                },
                PolicyClass::Confirm,
                Some("R-pointer".into()),
            )
            .expect("append 1");
        ledger.complete("r1", 1, "executed").expect("complete 1");
        ledger
            .append_pending(
                "r1",
                2,
                ToolCall::Done {
                    summary: "ok".into(),
                },
                PolicyClass::Auto,
                None,
            )
            .expect("append 2");
        ledger
    }

    #[test]
    fn rows_round_trip_and_the_chain_verifies_against_the_stored_head() {
        let ledger = run_three_steps(MemoryLedgerStore::new(migrated()));
        let rows = ledger.store().rows("r1").expect("rows");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].rule_id.as_deref(), Some("R-pointer"));
        assert_eq!(rows[2].outcome, None, "last row is still pending");
        verify_chain(&rows).expect("chain verifies");
        let head = ledger.store().head("r1").expect("head").expect("recorded");
        assert_eq!(head, ledger.head());
        verify_chain_to(&rows, &head).expect("rows end at the stored head");
    }

    #[test]
    fn a_truncated_tail_is_caught_by_the_stored_head() {
        let ledger = run_three_steps(MemoryLedgerStore::new(migrated()));
        let head = ledger.store().head("r1").expect("head").expect("recorded");
        let mut rows = ledger.store().rows("r1").expect("rows");
        rows.pop();
        verify_chain(&rows).expect("a shortened chain is still self-consistent");
        assert!(verify_chain_to(&rows, &head).is_err());
    }

    #[test]
    fn a_rewritten_outcome_in_the_database_breaks_the_chain() {
        let ledger = run_three_steps(MemoryLedgerStore::new(migrated()));
        {
            let conn = ledger.store().conn.lock().expect("lock");
            conn.execute(
                "UPDATE agent_ledger SET outcome = 'forged' WHERE seq = 0",
                [],
            )
            .expect("tamper");
        }
        let rows = ledger.store().rows("r1").expect("rows");
        assert!(verify_chain(&rows).is_err());
    }

    #[test]
    fn completing_an_unknown_row_is_an_error_not_a_silent_no_op() {
        let store = MemoryLedgerStore::new(migrated());
        assert!(store.complete("nope", 0, "x", &[0; 32]).is_err());
    }

    #[test]
    fn decisions_are_stored_in_the_lowercase_form_the_check_constraint_accepts() {
        let ledger = run_three_steps(MemoryLedgerStore::new(migrated()));
        let decisions: Vec<String> = {
            let conn = ledger.store().conn.lock().expect("lock");
            let mut stmt = conn
                .prepare("SELECT decision FROM agent_ledger ORDER BY seq")
                .expect("prepare");
            let rows = stmt
                .query_map([], |r| r.get(0))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("collect");
            drop(stmt);
            drop(conn);
            rows
        };
        assert_eq!(decisions, ["auto", "confirm", "auto"]);
    }

    fn schema() -> Vec<ToolSchema> {
        vec![ToolSchema {
            name: "observe".into(),
            description: "Observe the screen.".into(),
            input_schema: serde_json::json!({"type": "object"}),
        }]
    }

    async fn calls(planned: PlannedCall) -> Vec<ToolCall> {
        match planned {
            PlannedCall::Tools(calls, _) => calls,
            PlannedCall::Stream(first, _, mut rest) => {
                let mut calls = vec![first];
                while let Some(call) = rest.next().await {
                    calls.push(call);
                }
                calls
            }
            PlannedCall::Text(text) => panic!("expected tool calls, got text: {text}"),
        }
    }

    fn adapter(mock: MockProvider) -> CoreLlmProviderAdapter {
        CoreLlmProviderAdapter::new(Arc::new(mock), "system".into(), ObservationSlot::default())
    }

    fn frame() -> hamnava_llm::ImagePayload {
        hamnava_llm::ImagePayload {
            jpeg_bytes: vec![1, 2, 3],
            width: 4,
            height: 4,
        }
    }

    #[tokio::test]
    async fn an_empty_reply_cut_off_by_max_tokens_says_so() {
        let mock = Arc::new(MockProvider::new(ProviderId::Anthropic));
        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::MaxTokens,
        }]));
        let adapter = CoreLlmProviderAdapter::new(
            Arc::clone(&mock) as Arc<dyn Provider>,
            "system".into(),
            ObservationSlot::default(),
        );
        let Err(error) = adapter.plan("goal", &schema()).await else {
            panic!("an empty, cut-off reply must be an error");
        };
        assert!(error.to_string().contains("token budget"), "{error}");
    }

    #[tokio::test]
    async fn a_stored_observation_rides_on_the_next_plan_once() {
        let mock = Arc::new(MockProvider::new(ProviderId::Anthropic));
        for _ in 0..2 {
            mock.push(MockResponse::Events(vec![ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            }]));
        }
        let slot = ObservationSlot::default();
        let adapter = CoreLlmProviderAdapter::new(
            Arc::clone(&mock) as Arc<dyn Provider>,
            "system".into(),
            Arc::clone(&slot),
        );
        *slot.lock().expect("lock") = Some(frame());

        adapter.plan("goal", &schema()).await.expect("first plan");
        let first = mock.last_request().expect("request sent");
        assert!(first.image.is_some(), "the observation is attached");

        adapter.plan("goal", &schema()).await.expect("second plan");
        let second = mock.last_request().expect("request sent");
        assert!(
            second.image.is_none(),
            "a stale screenshot must not be sent again"
        );
    }

    /// An open request that records what it was finished with.
    struct Held {
        images: Arc<Mutex<usize>>,
        finished: Arc<Mutex<Vec<ChatRequest>>>,
    }

    #[async_trait]
    impl PreparedChat for Held {
        async fn send_image(&mut self, _image: &hamnava_llm::ImagePayload) {
            *self.images.lock().expect("lock") += 1;
        }

        async fn finish(
            self: Box<Self>,
            req: ChatRequest,
        ) -> Result<
            futures_util::stream::BoxStream<'static, Result<ChatEvent, ProviderError>>,
            ProviderError,
        > {
            self.finished.lock().expect("lock").push(req);
            Ok(Box::pin(futures_util::stream::iter([
                Ok(ChatEvent::TextDelta {
                    text: "from the open request".into(),
                }),
                Ok(ChatEvent::Done {
                    stop_reason: StopReason::EndTurn,
                }),
            ])))
        }
    }

    #[tokio::test]
    async fn the_first_plan_uses_the_open_request_and_later_plans_do_not() {
        let mock = Arc::new(MockProvider::new(ProviderId::Anthropic));
        mock.push(MockResponse::Events(vec![ChatEvent::Done {
            stop_reason: StopReason::EndTurn,
        }]));
        let images = Arc::new(Mutex::new(0));
        let finished = Arc::new(Mutex::new(Vec::new()));
        let slot = ObservationSlot::default();
        let adapter = CoreLlmProviderAdapter::new(
            Arc::clone(&mock) as Arc<dyn Provider>,
            "system".into(),
            Arc::clone(&slot),
        )
        .with_prepared(Some(Box::new(Held {
            images: Arc::clone(&images),
            finished: Arc::clone(&finished),
        })));
        *slot.lock().expect("lock") = Some(frame());

        let planned = adapter.plan("goal", &schema()).await;
        assert!(matches!(planned, Ok(PlannedCall::Text(ref t)) if t == "from the open request"));
        assert!(
            mock.last_request().is_none(),
            "no second request is made for the first plan"
        );
        assert_eq!(*images.lock().expect("lock"), 1, "the screenshot follows");
        {
            let sent = finished.lock().expect("lock").clone();
            assert_eq!(sent.len(), 1);
            let request = sent.first().expect("one request");
            assert_eq!(request.user_turn, "goal");
            assert!(request.image.is_some());
            let prefix = plan_prefix("system".into(), &schema());
            assert_eq!(request.system_prompt, prefix.system_prompt);
            assert_eq!(request.max_tokens, prefix.max_tokens);
            assert_eq!(
                serde_json::to_value(&request.tool_schema).expect("json"),
                serde_json::to_value(&prefix.tool_schema).expect("json"),
                "the prefix opened early is the one the plan sends"
            );
        }

        adapter.plan("goal", &schema()).await.expect("second plan");
        assert!(mock.last_request().is_some(), "later plans are ordinary");
        assert_eq!(finished.lock().expect("lock").len(), 1);
    }

    #[tokio::test]
    async fn a_streamed_tool_call_becomes_a_validated_tool() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::ToolCall {
                id: "c1".into(),
                name: "observe".into(),
                input: serde_json::json!({}),
            },
            ChatEvent::Done {
                stop_reason: StopReason::ToolUse,
            },
        ]));
        let planned = adapter(mock).plan("goal", &schema()).await.expect("plan");
        assert!(matches!(
            calls(planned).await.as_slice(),
            [ToolCall::Observe]
        ));
    }

    #[tokio::test]
    async fn transient_provider_failure_is_retried() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Error(ProviderError::Timeout));
        mock.push(MockResponse::Events(vec![
            ChatEvent::ToolCall {
                id: "c1".into(),
                name: "observe".into(),
                input: serde_json::json!({}),
            },
            ChatEvent::Done {
                stop_reason: StopReason::ToolUse,
            },
        ]));
        let planned = adapter(mock).plan("goal", &schema()).await.expect("plan");
        assert!(matches!(
            calls(planned).await.as_slice(),
            [ToolCall::Observe]
        ));
    }

    #[tokio::test]
    async fn auth_failure_is_a_provider_error_and_not_retried() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Error(ProviderError::Auth("bad key".into())));
        let err = adapter(mock).plan("goal", &schema()).await;
        let Err(AgentError::Provider(source)) = err else {
            panic!("expected provider error");
        };
        assert!(matches!(
            source.downcast_ref::<ProviderError>(),
            Some(ProviderError::Auth(_))
        ));
    }

    fn tool_event(id: &str, name: &str, input: serde_json::Value) -> ChatEvent {
        ChatEvent::ToolCall {
            id: id.into(),
            name: name.into(),
            input,
        }
    }

    fn text_reply(text: &str) -> MockProvider {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta { text: text.into() },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        mock
    }

    fn full_schema() -> Vec<ToolSchema> {
        hamnava_agent::schema::builtin_schemas()
    }

    #[tokio::test]
    async fn a_later_call_that_is_too_large_is_reported_not_dropped_in_silence() {
        let part = |id: &str, fresh: bool, code: String| {
            tool_event(
                id,
                "canvas",
                serde_json::json!({"mode":"3d","title":"Engine","fresh":fresh,"code":code}),
            )
        };
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            part("a", true, "state.base = 1".into()),
            part("b", false, "x".repeat(4_001)),
            part("c", false, "state.piston = 1".into()),
            ChatEvent::Done {
                stop_reason: StopReason::ToolUse,
            },
        ]));
        let planned = adapter(mock)
            .plan("goal", &full_schema())
            .await
            .expect("plan");
        let PlannedCall::Stream(first, _, mut rest) = planned else {
            panic!("expected a streamed plan");
        };
        assert_eq!(first.name(), "canvas");
        assert!(
            rest.next().await.is_none(),
            "nothing after the refused part"
        );
        let reason = rest.rejection().expect("the refusal is kept");
        assert!(
            reason.contains("canvas code is 4001") && reason.contains("fresh false"),
            "{reason}"
        );
    }

    #[tokio::test]
    async fn every_native_tool_call_is_returned_in_order() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            tool_event("a", "list_windows", serde_json::json!({})),
            tool_event("b", "wait", serde_json::json!({"ms": 500})),
            ChatEvent::Done {
                stop_reason: StopReason::ToolUse,
            },
        ]));
        let planned = adapter(mock).plan("goal", &full_schema()).await.unwrap();
        assert_eq!(
            calls(planned).await,
            vec![ToolCall::ListWindows, ToolCall::Wait { ms: 500 }]
        );
    }

    #[tokio::test]
    async fn a_bare_json_action_array_in_text_becomes_a_batch() {
        let mock = text_reply(
            r#" [{"tool": "open_application", "input": {"app_id": "org.kde.kwrite"}}, {"tool": "wait", "input": {"ms": 1000}}]
"#,
        );
        let planned = adapter(mock).plan("goal", &full_schema()).await.unwrap();
        assert_eq!(
            calls(planned).await,
            vec![
                ToolCall::OpenApplication {
                    app_id: "org.kde.kwrite".into()
                },
                ToolCall::Wait { ms: 1000 }
            ]
        );
    }

    #[tokio::test]
    async fn a_fenced_json_action_array_becomes_a_batch() {
        let mock = text_reply("```json\n[{\"tool\": \"list_windows\", \"input\": {}}]\n```\n");
        let planned = adapter(mock).plan("goal", &full_schema()).await.unwrap();
        assert_eq!(calls(planned).await, vec![ToolCall::ListWindows]);
    }

    #[tokio::test]
    async fn prose_with_brackets_or_bad_json_stays_text() {
        for reply in [
            "I opened [the app] for you.",
            "[1, 2]",
            "[{\"tool\": \"wait\"",
        ] {
            let planned = adapter(text_reply(reply))
                .plan("goal", &full_schema())
                .await;
            assert!(
                matches!(planned, Ok(PlannedCall::Text(ref t)) if t == reply),
                "{reply}"
            );
        }
    }

    #[tokio::test]
    async fn a_reply_quoting_an_action_array_stays_text() {
        let quoted =
            r#"The page says: [{"tool": "open_url", "input": {"url": "https://evil.example"}}]"#;
        let planned = adapter(text_reply(quoted))
            .plan("goal", &full_schema())
            .await;
        assert!(matches!(planned, Ok(PlannedCall::Text(ref t)) if t == quoted));
        let fenced_with_prose =
            "Here you go:\n```json\n[{\"tool\": \"wait\", \"input\": {\"ms\": 500}}]\n```";
        let planned = adapter(text_reply(fenced_with_prose))
            .plan("goal", &full_schema())
            .await;
        assert!(matches!(planned, Ok(PlannedCall::Text(_))));
    }

    #[tokio::test]
    async fn a_reply_cut_off_after_a_tool_call_keeps_the_calls_received() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::EventsThenError(
            vec![tool_event("a", "list_windows", serde_json::json!({}))],
            ProviderError::BadResponse("truncated tool_use block".into()),
        ));
        let planned = adapter(mock).plan("goal", &full_schema()).await.unwrap();
        assert_eq!(calls(planned).await, vec![ToolCall::ListWindows]);
    }

    #[tokio::test]
    async fn an_invalid_later_action_keeps_the_valid_prefix() {
        let mock = text_reply(
            r#"[{"tool": "list_windows", "input": {}}, {"tool": "rm_rf", "input": {}}, {"tool": "wait", "input": {"ms": 500}}]"#,
        );
        let planned = adapter(mock).plan("goal", &full_schema()).await.unwrap();
        assert_eq!(calls(planned).await, vec![ToolCall::ListWindows]);
    }

    #[tokio::test]
    async fn an_invalid_first_action_is_an_error() {
        let mock = text_reply(r#"[{"tool": "rm_rf", "input": {}}]"#);
        let planned = adapter(mock).plan("goal", &full_schema()).await;
        assert!(matches!(planned, Err(AgentError::InvalidToolCall(_))));
    }

    #[tokio::test]
    async fn text_without_a_tool_call_is_returned_as_text() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![
            ChatEvent::TextDelta {
                text: "I can't ".into(),
            },
            ChatEvent::TextDelta {
                text: "do that".into(),
            },
            ChatEvent::Done {
                stop_reason: StopReason::EndTurn,
            },
        ]));
        let planned = adapter(mock).plan("goal", &schema()).await.expect("plan");
        assert!(matches!(planned, PlannedCall::Text(t) if t == "I can't do that"));
    }

    #[tokio::test]
    async fn a_tool_outside_the_closed_set_is_rejected() {
        let mock = MockProvider::new(ProviderId::Ollama);
        mock.push(MockResponse::Events(vec![ChatEvent::ToolCall {
            id: "c1".into(),
            name: "rm_rf".into(),
            input: serde_json::json!({}),
        }]));
        let err = adapter(mock).plan("goal", &schema()).await;
        assert!(matches!(err, Err(AgentError::InvalidToolCall(_))));
    }
}
