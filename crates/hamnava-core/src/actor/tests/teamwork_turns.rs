//! Tasks 10 and 11: report turns, and workers stopping when credits or the
//! provider change. Declared as `mod teamwork_turns;` inside `actor.rs`'s
//! `tests` module, so `super::*` reaches that module's helpers.
//!
//! Every test runs on real time (the worker ledger opens SQLite on blocking
//! threads, so paused time is not trusted); the 2 s report window makes the
//! report-turn tests take a few seconds each.

use std::time::Duration;

use super::*;

/// The fixed first sentence of a report turn's goal.
const REPORT_SENTENCE: &str =
    "Your workers reported. Decide what, if anything, the user should hear.";

// ---- providers ---------------------------------------------------------

/// Waits `delay` before every plan of `inner`.
struct Delayed {
    delay: Duration,
    inner: Arc<dyn Provider>,
}

#[async_trait::async_trait]
impl Provider for Delayed {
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
        tokio::time::sleep(self.delay).await;
        self.inner.complete(request).await
    }
}

/// Worker side: a worker whose brief carries `alpha-brief` plans the fake
/// echo (confirm class, so it waits on a card) and then reports; every other
/// worker reports at once.
struct AlphaEchoesOthersReport;

#[async_trait::async_trait]
impl Provider for AlphaEchoesOthersReport {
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
        let first = request
            .user_turn
            .split("Run so far (oldest first):")
            .nth(1)
            .is_none_or(|history| history.trim().is_empty());
        let echo = first && request.user_turn.contains("alpha-brief");
        let mock = MockProvider::new(self.id());
        mock.push(if echo {
            tool("mcp__fake__echo", serde_json::json!({"text": "hi"}))
        } else {
            worker_report("finished")
        });
        mock.complete(request).await
    }
}

/// Wraps the router: a report turn's plan request is recorded and then never
/// answered (a report turn that is still running); everything else goes on
/// to the router.
struct StallReportTurn {
    inner: Arc<RoutingProvider>,
    stalled: std::sync::Mutex<Vec<ChatRequest>>,
}

impl StallReportTurn {
    fn stalled(&self) -> Vec<ChatRequest> {
        self.stalled
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl Provider for StallReportTurn {
    fn id(&self) -> hamnava_llm::ProviderId {
        hamnava_llm::ProviderId::Anthropic
    }
    fn capabilities(&self) -> hamnava_llm::Capabilities {
        self.inner.capabilities()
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
        if request.user_turn.contains(REPORT_SENTENCE) {
            self.stalled
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(request);
            return std::future::pending().await;
        }
        self.inner.complete(request).await
    }
}

/// Every plan takes a moment and sets a different task list, so a worker
/// on it keeps taking steps (and so can be blocked between steps).
struct Busy {
    count: std::sync::atomic::AtomicU32,
}

impl Busy {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            count: std::sync::atomic::AtomicU32::new(0),
        })
    }
}

#[async_trait::async_trait]
impl Provider for Busy {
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
        tokio::time::sleep(Duration::from_millis(100)).await;
        let n = self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mock = MockProvider::new(self.id());
        mock.push(tool(
            "set_tasks",
            serde_json::json!({"tasks": [{"text": format!("step {n}"), "done": false}]}),
        ));
        mock.complete(request).await
    }
}

/// The same provider under another id, so a `SetProvider` to it is a real
/// change of provider while one [`RoutingProvider`] still serves both.
struct Relabel {
    id: hamnava_llm::ProviderId,
    inner: Arc<RoutingProvider>,
}

#[async_trait::async_trait]
impl Provider for Relabel {
    fn id(&self) -> hamnava_llm::ProviderId {
        self.id
    }
    fn capabilities(&self) -> hamnava_llm::Capabilities {
        self.inner.capabilities()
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
        self.inner.complete(request).await
    }
}

// ---- helpers -----------------------------------------------------------

fn is_report_turn(request: &ChatRequest) -> bool {
    request.user_turn.contains(REPORT_SENTENCE)
}

fn worker_report_blocks(text: &str) -> usize {
    text.matches("<worker_report").count()
}

fn ended_count(seen: &[CoreEvent]) -> usize {
    seen.iter()
        .filter(|event| matches!(event, CoreEvent::WorkerEnded { .. }))
        .count()
}

/// Polls the router's recorded main requests for up to `secs` seconds until
/// one satisfies `pred`.
pub(super) async fn request_where(
    router: &RoutingProvider,
    secs: u64,
    pred: impl Fn(&ChatRequest) -> bool,
) -> Option<ChatRequest> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(found) = router.main_requests().into_iter().find(|r| pred(r)) {
            return Some(found);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn composing(handle: &SessionHandle, composing: bool) {
    handle
        .commands
        .send(CoreCommand::SetUserComposing { composing })
        .await
        .unwrap();
}

fn spare(count: usize) -> Vec<MockResponse> {
    (0..count).map(|_| answer_text("noted")).collect()
}

fn spawn_named(name: &str) -> MockResponse {
    tool(
        "spawn_agent",
        serde_json::json!({"name": name, "brief": "do it", "tasks": ["draft"]}),
    )
}

async fn shut_down(handle: &SessionHandle, join: tokio::task::JoinHandle<()>) {
    handle.commands.send(CoreCommand::Shutdown).await.unwrap();
    join.await.unwrap();
}

// ---- Task 10: report turns ---------------------------------------------

#[tokio::test]
async fn report_turn_batches_two_reports_inside_the_window() {
    let mut script = vec![
        spawn_named("Alpha"),
        spawn_named("Beta"),
        answer_text("started"),
    ];
    script.extend(spare(4));
    let (actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![
            worker_report("alpha drafted"),
            worker_report("beta drafted"),
        ]),
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && ended_count(seen) >= 2
    })
    .await;

    let request = request_where(&router, 8, is_report_turn)
        .await
        .expect("a report turn starts once the window has passed");
    assert_eq!(
        worker_report_blocks(&request.user_turn),
        2,
        "both reports ride in one turn: {}",
        request.user_turn
    );

    // The turn completes and drops its reports: no second report turn.
    tokio::time::sleep(Duration::from_millis(4500)).await;
    let turns = router
        .main_requests()
        .iter()
        .filter(|r| is_report_turn(r))
        .count();
    assert_eq!(turns, 1, "one report turn for two reports");

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_waits_for_a_worker_card() {
    let mut script = vec![
        spawn_tagged("Alpha", "alpha-brief"),
        spawn_tagged("Quick", "quick-brief"),
        answer_text("started"),
    ];
    script.extend(spare(4));
    let (mut actor, handle, router) = worker_actor(script, Arc::new(AlphaEchoesOthersReport));
    with_fake_mcp(&mut actor);
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    // Quick's report is queued and Alpha's card is up on an idle session.
    let seen = events_until(&mut events, |seen| {
        seen.iter().any(is_idle)
            && ended_count(seen) >= 1
            && seen.iter().any(|e| worker_card(e).is_some())
    })
    .await;
    let (card, _) = seen.iter().find_map(worker_card).unwrap();

    // Well past the 2 s window: still no report turn while the card shows.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert!(
        !router.main_requests().iter().any(is_report_turn),
        "no report turn while a worker card is showing"
    );

    // Answering the card lets Alpha report; then both reports ride along.
    decide(&handle, card, true).await;
    let request = request_where(&router, 8, is_report_turn)
        .await
        .expect("a report turn starts once the card is gone");
    assert_eq!(worker_report_blocks(&request.user_turn), 2);

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_waits_for_a_foreground_turn() {
    let mut script = vec![
        spawn_named("Slow"),
        answer_text("started"),
        // The second user turn waits on its own confirm card.
        tool("mcp__fake__echo", serde_json::json!({"text": "hi"})),
        tool("done", serde_json::json!({"summary": "finished"})),
    ];
    script.extend(spare(4));
    let slow: Arc<dyn Provider> = Arc::new(Delayed {
        delay: Duration::from_millis(1500),
        inner: worker_provider(vec![worker_report("slow drafted")]),
    });
    let (mut actor, handle, router) = worker_actor(script, slow);
    with_fake_mcp(&mut actor);
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && spawned_id(seen).is_some()
    })
    .await;

    // Turn two is up (a card is pending) when the worker's report arrives.
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    let seen = events_until(&mut events, |seen| {
        seen.iter().any(|e| foreground_card(e).is_some()) && ended_count(seen) >= 1
    })
    .await;
    let foreground = seen.iter().find_map(foreground_card).unwrap();

    tokio::time::sleep(Duration::from_millis(3000)).await;
    assert!(
        !router.main_requests().iter().any(is_report_turn),
        "no report turn while a foreground turn is running"
    );

    // The user turn ends; the report turn follows.
    decide(&handle, foreground, false).await;
    let request = request_where(&router, 8, is_report_turn)
        .await
        .expect("a report turn starts once the foreground turn is over");
    assert!(request.user_turn.contains("slow drafted"));

    shut_down(&handle, join).await;
}
/// The main agent waits for a helper inside one turn: `list_agents` must hand
/// it the report, and the report must not then start a turn of its own.
#[tokio::test]
async fn list_agents_hands_over_a_finished_report_once() {
    let mut script = vec![
        spawn_named("Poet"),
        // Holds the turn open until the worker has ended.
        tool("mcp__fake__echo", serde_json::json!({"text": "hi"})),
        tool("list_agents", serde_json::json!({})),
        tool("done", serde_json::json!({"summary": "finished"})),
    ];
    script.extend(spare(3));
    let (mut actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![worker_report("rain fills the gutter")]),
    );
    with_fake_mcp(&mut actor);
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    let seen = events_until(&mut events, |seen| {
        seen.iter().any(|e| foreground_card(e).is_some()) && ended_count(seen) >= 1
    })
    .await;
    let foreground = seen.iter().find_map(foreground_card).unwrap();
    decide(&handle, foreground, false).await;
    events_until(&mut events, |seen| seen.iter().any(is_idle)).await;

    let told = router
        .main_requests()
        .iter()
        .any(|r| r.user_turn.contains("rain fills the gutter"));
    assert!(told, "list_agents gave the report to the running turn");

    let again = request_where(&router, 4, is_report_turn).await;
    assert!(again.is_none(), "a report already read starts no turn");

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_is_sent_no_screen_tool_and_no_screenshot() {
    let mut script = vec![spawn_essay(), answer_text("started")];
    script.extend(spare(4));
    let (actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![worker_report("essay drafted")]),
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && ended_count(seen) >= 1
    })
    .await;

    let request = request_where(&router, 8, is_report_turn)
        .await
        .expect("a report turn starts");
    assert!(request.image.is_none(), "a report turn has no screenshot");
    assert!(
        request.system_prompt.contains("not by the user"),
        "the unattended prompt is used: {}",
        request.system_prompt
    );
    assert!(request.user_turn.contains("<worker_report"));
    let names: Vec<String> = request
        .tool_schema
        .unwrap_or_default()
        .into_iter()
        .map(|def| def.name)
        .collect();
    for screen in ["observe", "click", "type_text", "press_key", "scroll"] {
        assert!(
            !names.iter().any(|name| name == screen),
            "a report turn must not be offered `{screen}`: {names:?}"
        );
    }

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_gives_way_to_a_user_prompt_and_its_reports_ride_along() {
    // Review Focus 2. The report turn's plan never comes back.
    let mut script = vec![spawn_essay(), answer_text("started")];
    script.extend(vec![answer_text("second answer")]);
    script.extend(spare(3));
    let (mut actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![worker_report("essay drafted")]),
    );
    let stall = Arc::new(StallReportTurn {
        inner: Arc::clone(&router),
        stalled: std::sync::Mutex::new(Vec::new()),
    });
    actor.registry = actor.registry.with_override(
        hamnava_llm::ProviderId::Anthropic,
        Arc::clone(&stall) as Arc<dyn Provider>,
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && ended_count(seen) >= 1
    })
    .await;

    // Wait until the report turn is running (its plan request is stuck).
    for _ in 0..160 {
        if !stall.stalled().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(stall.stalled().len(), 1, "the report turn is in flight");

    // A prompt is never refused as Busy because of a report turn.
    let receipt = submit_agent_prompt(&handle, ProviderId::Anthropic).await;
    assert!(receipt.is_ok(), "{receipt:?}");

    // The cancelled turn's reports ride along into the user turn.
    let request = request_where(&router, 8, |r| {
        r.user_turn.contains("type a greeting") && r.user_turn.contains("<worker_report")
    })
    .await
    .expect("the user turn's first plan carries the report");
    assert!(request.user_turn.contains("essay drafted"));
    assert!(!is_report_turn(&request));

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_waits_while_the_user_is_composing() {
    let mut script = vec![spawn_essay(), answer_text("started")];
    script.extend(spare(4));
    let (actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![worker_report("essay drafted")]),
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    composing(&handle, true).await;
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && ended_count(seen) >= 1
    })
    .await;

    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert!(
        !router.main_requests().iter().any(is_report_turn),
        "no report turn while the user is composing"
    );

    // Composing ends; the window has long passed, so the turn starts.
    composing(&handle, false).await;
    let request = request_where(&router, 8, is_report_turn)
        .await
        .expect("a report turn starts once composing ends");
    assert!(request.user_turn.contains("essay drafted"));

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_failure_requeues_its_reports() {
    let mut script = vec![
        spawn_essay(),
        answer_text("started"),
        // The report turn fails.
        MockResponse::Error(hamnava_llm::ProviderError::Refused("boom".into())),
        answer_text("second answer"),
    ];
    script.extend(spare(4));
    let (actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![worker_report("essay drafted")]),
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && ended_count(seen) >= 1
    })
    .await;

    request_where(&router, 8, is_report_turn)
        .await
        .expect("the report turn started (and failed)");
    // Keep the actor from retrying on its own while the test settles.
    composing(&handle, true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let receipt = submit_agent_prompt(&handle, ProviderId::Anthropic).await;
    assert!(receipt.is_ok(), "{receipt:?}");
    // The first user turn also matches "type a greeting"; the second is the
    // one that must carry the requeued report.
    let request = request_where(&router, 8, |r| {
        r.user_turn.contains("type a greeting") && r.user_turn.contains("<worker_report")
    })
    .await
    .expect("the second user turn carries the requeued report");
    assert!(
        request.user_turn.contains("<worker_report") && request.user_turn.contains("essay drafted"),
        "the failed turn's reports must come back: {}",
        request.user_turn
    );
    assert_eq!(worker_report_blocks(&request.user_turn), 1);

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn report_turn_spawns_spend_the_unattended_budget() {
    let mut script = vec![
        spawn_essay(),
        answer_text("started"),
        // The report turn: two spawns against a budget of one.
        spawn_named("Second"),
        spawn_named("Third"),
        answer_text("handled"),
    ];
    script.extend(spare(4));
    let (actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![
            worker_report("essay drafted"),
            worker_report("second drafted"),
        ]),
    );
    let actor = actor.with_agents_config(crate::config::AgentsConfig {
        unattended_spawn_budget: 1,
        ..crate::config::AgentsConfig::default()
    });
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && ended_count(seen) >= 1
    })
    .await;

    // The report turn's third plan sees the second spawn's refusal in its
    // run history.
    let refused = request_where(&router, 10, |r| {
        is_report_turn(r) && r.user_turn.contains("until the user speaks again")
    })
    .await
    .expect("the second unattended spawn is refused");
    assert!(refused.user_turn.contains(REPORT_SENTENCE));

    shut_down(&handle, join).await;
}

// ---- Task 11: credits and provider changes -----------------------------

#[tokio::test]
async fn block_all_on_credits_disabled_ends_live_workers_as_blocked() {
    let mut script = vec![spawn_essay(), answer_text("started")];
    script.extend(spare(4));
    let (mut actor, handle, _router) = worker_actor(script, Busy::new());
    // A signed-out account: when the turn ends, reconcile disables credits.
    actor.provider_config.credits_enabled = true;
    actor.secrets = Arc::new(NullSecretStore::new());
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    composing(&handle, true).await;
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();

    let seen = events_until(&mut events, |seen| ended_count(seen) >= 1).await;
    let (status, summary) = seen
        .iter()
        .find_map(|event| match event {
            CoreEvent::WorkerEnded {
                status, summary, ..
            } => Some((*status, summary.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(status, crate::agents::WorkerStatus::Blocked);
    assert!(
        summary.to_lowercase().contains("credits"),
        "the summary names credits: {summary}"
    );

    // Exactly one end, and the desktop heard that credits were disabled.
    let mut later = Vec::new();
    let _ = tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            later.push(next_event(&mut events).await);
        }
    })
    .await;
    assert_eq!(ended_count(&seen) + ended_count(&later), 1);
    assert!(seen
        .iter()
        .chain(later.iter())
        .any(|e| matches!(e, CoreEvent::CreditsDisabled)));

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn block_all_when_the_provider_changes() {
    let mut script = vec![spawn_essay(), answer_text("started"), answer_text("second")];
    script.extend(spare(4));
    let (mut actor, handle, router) = worker_actor(script, Busy::new());
    // A second, differently labelled provider backed by the same router, so
    // the next user turn can still be recorded after the switch.
    actor.registry = actor.registry.with_override(
        hamnava_llm::ProviderId::Ollama,
        Arc::new(Relabel {
            id: hamnava_llm::ProviderId::Ollama,
            inner: Arc::clone(&router),
        }),
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    // Keep report turns out of the way: the report must wait for the user.
    composing(&handle, true).await;
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && spawned_id(seen).is_some()
    })
    .await;

    handle
        .commands
        .send(CoreCommand::SetProvider {
            id: ProviderId::Ollama,
        })
        .await
        .unwrap();
    let seen = events_until(&mut events, |seen| ended_count(seen) >= 1).await;
    let (status, summary) = seen
        .iter()
        .find_map(|event| match event {
            CoreEvent::WorkerEnded {
                status, summary, ..
            } => Some((*status, summary.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(status, crate::agents::WorkerStatus::Blocked);
    assert!(
        summary.to_lowercase().contains("provider"),
        "the summary names the provider change: {summary}"
    );

    // Exactly one report is queued for it: the next user turn carries it.
    let receipt = submit_agent_prompt(&handle, ProviderId::Ollama).await;
    assert!(receipt.is_ok(), "{receipt:?}");
    let request = request_where(&router, 8, |r| {
        r.user_turn.contains("type a greeting") && r.user_turn.contains("<worker_report")
    })
    .await
    .expect("the user turn carries the blocked worker's report");
    assert_eq!(worker_report_blocks(&request.user_turn), 1);

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn block_all_not_triggered_by_setting_the_same_provider() {
    let mut script = vec![spawn_essay(), answer_text("started")];
    script.extend(spare(4));
    let (actor, handle, _router) = worker_actor(script, Busy::new());
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    composing(&handle, true).await;
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && spawned_id(seen).is_some()
    })
    .await;

    handle
        .commands
        .send(CoreCommand::SetProvider {
            id: ProviderId::Anthropic,
        })
        .await
        .unwrap();
    let mut after = Vec::new();
    let _ = tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            after.push(next_event(&mut events).await);
        }
    })
    .await;
    assert!(
        !after
            .iter()
            .any(|e| matches!(e, CoreEvent::WorkerEnded { .. })),
        "the same provider leaves workers alone: {after:?}"
    );

    shut_down(&handle, join).await;
}

// ---- Stage 3: the roster read for windows that open late ---------------

#[tokio::test]
async fn the_handle_reads_the_roster_in_spawn_order_and_drops_a_dismissed_worker() {
    let mut script = vec![
        spawn_named("Alpha"),
        spawn_named("Beta"),
        answer_text("started"),
    ];
    script.extend(spare(4));
    let (actor, handle, _router) = worker_actor(
        script,
        worker_provider(vec![
            worker_report("alpha drafted"),
            worker_report("beta drafted"),
        ]),
    );
    assert!(
        handle.workers().await.is_empty(),
        "no roster before a worker"
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| ended_count(seen) >= 2).await;

    let roster = handle.workers().await;
    let names: Vec<&str> = roster.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "Beta"]);
    assert!(roster.iter().all(|w| !w.status.is_live()), "{roster:?}");

    let first = roster[0].id;
    handle
        .commands
        .send(CoreCommand::DismissWorker { id: first })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while handle.workers().await.iter().any(|w| w.id == first) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "dismiss never reached the roster read"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let names: Vec<String> = handle.workers().await.into_iter().map(|w| w.name).collect();
    assert_eq!(names, ["Beta"]);

    shut_down(&handle, join).await;
}
