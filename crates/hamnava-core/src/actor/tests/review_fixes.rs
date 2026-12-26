//! Review fixes for background workers: the next worker card at once, no
//! report turn behind a queued card, a refused prompt giving the card back,
//! and chat turns carrying unread reports. Declared as `mod review_fixes;`
//! inside `actor.rs`'s `tests` module, so `super::*` reaches its helpers.
//!
//! Every test runs on real time, like `teamwork_turns`.

use std::time::Duration;

use super::*;

/// The fixed first sentence of a report turn's goal.
const REPORT_SENTENCE: &str =
    "Your workers reported. Decide what, if anything, the user should hear.";

// ---- providers ---------------------------------------------------------

/// Worker side: a worker whose brief carries `alpha-brief` or `beta-brief`
/// plans the fake echo on its first plan (confirm class, so it waits on a
/// card) and then reports; every other worker reports at once.
struct AlphaAndBetaEcho;

#[async_trait::async_trait]
impl Provider for AlphaAndBetaEcho {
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
        let echo = first
            && (request.user_turn.contains("alpha-brief")
                || request.user_turn.contains("beta-brief"));
        let mock = MockProvider::new(self.id());
        mock.push(if echo {
            tool("mcp__fake__echo", serde_json::json!({"text": "hi"}))
        } else {
            worker_report("finished")
        });
        mock.complete(request).await
    }
}

/// Wraps the router and reports another provider id once `flipped` is set,
/// so a prompt reviewed for that provider reaches the actor while the
/// registry still serves the router.
struct Flip {
    inner: Arc<RoutingProvider>,
    flipped: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl Provider for Flip {
    fn id(&self) -> hamnava_llm::ProviderId {
        if self.flipped.load(std::sync::atomic::Ordering::SeqCst) {
            hamnava_llm::ProviderId::OpenAiCompat
        } else {
            hamnava_llm::ProviderId::Anthropic
        }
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

fn spare(count: usize) -> Vec<MockResponse> {
    (0..count).map(|_| answer_text("noted")).collect()
}

async fn composing(handle: &SessionHandle, composing: bool) {
    handle
        .commands
        .send(CoreCommand::SetUserComposing { composing })
        .await
        .unwrap();
}

async fn shut_down(handle: &SessionHandle, join: tokio::task::JoinHandle<()>) {
    handle.commands.send(CoreCommand::Shutdown).await.unwrap();
    join.await.unwrap();
}

/// `(worker id, action id)` of a worker's confirm card.
fn card_of(event: &CoreEvent) -> Option<(hamnava_agent::teamwork::WorkerId, ActionId)> {
    match event {
        CoreEvent::ConfirmRequested {
            action_id,
            worker: Some(label),
            computer_use: false,
            ..
        } => Some((label.id, *action_id)),
        _ => None,
    }
}

async fn request_where(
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

// ---- tests -------------------------------------------------------------

#[tokio::test]
async fn ending_the_worker_whose_card_shows_brings_up_the_next_card() {
    let mut script = vec![
        spawn_tagged("Alpha", "alpha-brief"),
        spawn_tagged("Beta", "beta-brief"),
        answer_text("started"),
    ];
    script.extend(spare(4));
    let (mut actor, handle, _router) = worker_actor(script, Arc::new(AlphaAndBetaEcho));
    with_fake_mcp(&mut actor);
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    let seen = events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && seen.iter().any(|e| card_of(e).is_some())
    })
    .await;
    let (first_worker, _) = seen.iter().find_map(card_of).unwrap();
    // Let the other worker's approval reach the queue behind the showing card.
    tokio::time::sleep(Duration::from_millis(800)).await;

    handle
        .commands
        .send(CoreCommand::StopWorker { id: first_worker })
        .await
        .unwrap();
    // At once: not only after the 2 s report window and the report turn the
    // first worker's end arms, which would also bring the session back idle.
    let seen = tokio::time::timeout(
        Duration::from_secs(1),
        events_until(&mut events, |seen| {
            seen.iter()
                .filter_map(card_of)
                .any(|(worker, _)| worker != first_worker)
        }),
    )
    .await
    .expect("the next card shows at once when the showing worker ends");
    assert!(
        seen.iter()
            .filter_map(card_of)
            .any(|(worker, _)| worker != first_worker),
        "the other worker's card shows once the first worker has ended"
    );

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn no_report_turn_while_a_worker_approval_is_queued() {
    // Alpha's card shows, Beta's is queued, Quick has reported. Stopping
    // Alpha ends it (another report is queued); Beta's card then shows and
    // no report turn may start behind it.
    let mut script = vec![
        spawn_tagged("Alpha", "alpha-brief"),
        spawn_tagged("Beta", "beta-brief"),
        spawn_tagged("Quick", "quick-brief"),
        answer_text("started"),
    ];
    script.extend(spare(4));
    let (mut actor, handle, router) = worker_actor(script, Arc::new(AlphaAndBetaEcho));
    with_fake_mcp(&mut actor);
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    let seen = events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && seen.iter().any(|e| card_of(e).is_some())
    })
    .await;
    let (first_worker, _) = seen.iter().find_map(card_of).unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;

    handle
        .commands
        .send(CoreCommand::StopWorker { id: first_worker })
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter()
            .filter_map(card_of)
            .any(|(worker, _)| worker != first_worker)
    })
    .await;

    // Well past the 2 s window: Beta's card is up, so no report turn.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert!(
        !router.main_requests().iter().any(is_report_turn),
        "no report turn while a worker approval is showing or queued"
    );

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn a_refused_prompt_gives_the_worker_card_back() {
    let mut script = vec![spawn_tagged("Alpha", "alpha-brief"), answer_text("started")];
    script.extend(spare(4));
    let (mut actor, handle, router) = worker_actor(script, Arc::new(AlphaAndBetaEcho));
    with_fake_mcp(&mut actor);
    // Once the provider reports as OpenAI-compatible, the find-on-screen
    // provider cannot be built (an unusable endpoint), so the agent run is
    // refused after the prompt has claimed the turn.
    let flipped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    actor.registry = actor.registry.with_override(
        hamnava_llm::ProviderId::Anthropic,
        Arc::new(Flip {
            inner: router,
            flipped: Arc::clone(&flipped),
        }),
    );
    actor.provider_config.openai_compat.disclosure_acknowledged = true;
    actor.provider_config.openai_compat.base_url = "not a url".into();
    actor.provider_config.find_on_screen_models.openai_compat = "some-model".into();
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    let seen = events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && seen.iter().any(|e| card_of(e).is_some())
    })
    .await;
    let (_, card) = seen.iter().find_map(card_of).unwrap();

    flipped.store(true, std::sync::atomic::Ordering::SeqCst);
    let (receipt, accepted) = crate::PromptReceipt::channel();
    handle
        .commands
        .send(CoreCommand::SubmitReviewedPrompt {
            text: "type a greeting".into(),
            attach_screen: false,
            attach_snip: false,
            circled_workers: false,
            agent_mode: true,
            expected_provider: ProviderId::OpenAiCompat,
            expected_endpoint: None,
            receipt,
        })
        .await
        .unwrap();
    let refused = accepted.await.expect("receipt answered");
    assert!(refused.is_err(), "the prompt is refused: {refused:?}");

    let seen = events_until(&mut events, |seen| {
        seen.iter().filter_map(card_of).any(|(_, id)| id == card)
    })
    .await;
    assert!(
        seen.iter().filter_map(card_of).any(|(_, id)| id == card),
        "the card the refused prompt withdrew is offered again"
    );

    shut_down(&handle, join).await;
}

#[tokio::test]
async fn a_chat_turn_carries_unread_reports() {
    let mut script = vec![spawn_essay(), answer_text("started")];
    script.push(answer_text("chat reply"));
    script.extend(spare(3));
    let (actor, handle, router) = worker_actor(
        script,
        worker_provider(vec![worker_report("essay drafted")]),
    );
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    // The user is composing, so no report turn takes the report.
    composing(&handle, true).await;
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle)
            && seen
                .iter()
                .any(|e| matches!(e, CoreEvent::WorkerEnded { .. }))
    })
    .await;

    // A plain chat turn, not an agent run.
    let (receipt, accepted) = crate::PromptReceipt::channel();
    handle
        .commands
        .send(CoreCommand::SubmitReviewedPrompt {
            text: "how is it going?".into(),
            attach_screen: false,
            attach_snip: false,
            circled_workers: false,
            agent_mode: false,
            expected_provider: ProviderId::Anthropic,
            expected_endpoint: None,
            receipt,
        })
        .await
        .unwrap();
    accepted.await.expect("receipt answered").unwrap();

    let request = request_where(&router, 8, |r| {
        r.user_turn.contains("how is it going?") && !is_report_turn(r)
    })
    .await
    .expect("the chat turn reaches the provider");
    assert!(
        request.user_turn.contains("<worker_report"),
        "a chat turn carries the unread reports: {}",
        request.user_turn
    );
    assert!(request.user_turn.contains("essay drafted"));

    shut_down(&handle, join).await;
}
