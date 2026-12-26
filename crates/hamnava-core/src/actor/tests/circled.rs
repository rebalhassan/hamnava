//! Circled workers: the ids wait in the snip slot, ride along with the next
//! prompt as a block ahead of the user's text, and the main agent relays
//! instructions with `message_agent`. Declared as `mod circled;` inside
//! `actor.rs`'s `tests` module, so `super::*` reaches that module's helpers.

use std::time::Duration;

use hamnava_agent::teamwork::WorkerId;

use super::teamwork_turns::request_where;
use super::*;
use crate::agents::reports::circled_block;
use crate::agents::{WorkerInfo, WorkerStatus};

/// The fixed first line of a circled block.
const CIRCLED_SENTENCE: &str = "The user circled these workers; what they say next is about them:";

fn info(id: u32, name: &str, brief: &str, status: WorkerStatus) -> WorkerInfo {
    WorkerInfo {
        id: WorkerId(id),
        name: name.to_owned(),
        brief: brief.to_owned(),
        tasks: Vec::new(),
        status,
        finished: None,
    }
}

// ---- the block ---------------------------------------------------------

#[test]
fn the_circled_block_names_each_worker_with_status_and_clipped_brief() {
    let long = "b".repeat(400);
    let roster = vec![
        info(2, "Email to Sam", "short brief", WorkerStatus::Working),
        info(4, "Tidy downloads", &long, WorkerStatus::Done),
    ];
    let block = circled_block(&roster, &[WorkerId(4), WorkerId(2)]);
    let clipped = format!("{}…", "b".repeat(300));
    let expected = format!(
        "{CIRCLED_SENTENCE}\n- w4 \"Tidy downloads\" — done — brief: {clipped}\n\
         - w2 \"Email to Sam\" — working — brief: short brief"
    );
    assert_eq!(block, expected);
    assert!(!block.contains(&"b".repeat(301)), "{block}");
}

#[test]
fn a_circled_worker_that_is_gone_is_reported_as_no_longer_existing() {
    let roster = vec![info(2, "Email to Sam", "write it", WorkerStatus::Working)];
    let block = circled_block(&roster, &[WorkerId(5)]);
    assert_eq!(
        block,
        format!("{CIRCLED_SENTENCE}\n- w5 — no longer exists")
    );
}

#[test]
fn an_empty_circle_list_gives_no_block() {
    let roster = vec![info(2, "Email to Sam", "write it", WorkerStatus::Working)];
    assert_eq!(circled_block(&roster, &[]), "");
    assert_eq!(circled_block(&[], &[]), "");
}

// ---- helpers -----------------------------------------------------------

/// Submits "type a greeting" in agent mode, consuming the slot's circled ids
/// when `circled_workers` is set.
async fn submit_circled(
    handle: &SessionHandle,
    provider: ProviderId,
    circled_workers: bool,
) -> Result<(), crate::PromptSubmissionError> {
    let (receipt, accepted) = crate::PromptReceipt::channel();
    handle
        .commands
        .send(CoreCommand::SubmitReviewedPrompt {
            text: "type a greeting".into(),
            attach_screen: false,
            attach_snip: false,
            circled_workers,
            agent_mode: true,
            expected_provider: provider,
            expected_endpoint: None,
            receipt,
        })
        .await
        .expect("actor is running");
    accepted.await.expect("receipt answered")
}

/// A worker that keeps taking steps (so it is still running when a second
/// prompt arrives) and records every request it is sent.
struct RecordingBusy {
    count: std::sync::atomic::AtomicU32,
    seen: std::sync::Mutex<Vec<ChatRequest>>,
}

impl RecordingBusy {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            count: std::sync::atomic::AtomicU32::new(0),
            seen: std::sync::Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<ChatRequest> {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl Provider for RecordingBusy {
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
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());
        tokio::time::sleep(Duration::from_millis(150)).await;
        let n = self.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mock = MockProvider::new(self.id());
        mock.push(tool(
            "set_tasks",
            serde_json::json!({"tasks": [{"text": format!("step {n}"), "done": false}]}),
        ));
        mock.complete(request).await
    }
}

fn spare_answers(count: usize) -> Vec<MockResponse> {
    (0..count).map(|_| answer_text("noted")).collect()
}

fn named(name: &str) -> MockResponse {
    tool(
        "spawn_agent",
        serde_json::json!({"name": name, "brief": "do it", "tasks": ["draft"]}),
    )
}

async fn stop(handle: &SessionHandle, join: tokio::task::JoinHandle<()>) {
    handle.commands.send(CoreCommand::Shutdown).await.unwrap();
    join.await.unwrap();
}

// ---- the turn ----------------------------------------------------------

#[tokio::test]
async fn a_prompt_with_circled_workers_puts_the_block_in_the_first_plan_and_empties_the_slot() {
    let mut script = vec![
        named("Alpha"),
        answer_text("started"),
        answer_text("second"),
    ];
    script.extend(spare_answers(4));
    let (actor, handle, router) =
        worker_actor(script, worker_provider(vec![worker_report("done")]));
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    // Keep report turns out of the way.
    handle
        .commands
        .send(CoreCommand::SetUserComposing { composing: true })
        .await
        .unwrap();
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && spawned_id(seen).is_some()
    })
    .await;

    handle.snip.put_circled(vec![WorkerId(1)]);
    let receipt = submit_circled(&handle, ProviderId::Anthropic, true).await;
    assert!(receipt.is_ok(), "{receipt:?}");

    let request = request_where(&router, 8, |r| r.user_turn.contains(CIRCLED_SENTENCE))
        .await
        .expect("the circled block rides in the first plan");
    assert!(request.user_turn.contains("w1"), "{}", request.user_turn);
    assert!(request.user_turn.contains("type a greeting"));
    let block_at = request.user_turn.find(CIRCLED_SENTENCE).unwrap();
    let prompt_at = request.user_turn.find("type a greeting").unwrap();
    assert!(block_at < prompt_at, "the block comes ahead of the prompt");
    assert_eq!(handle.snip.take_circled(), Vec::<WorkerId>::new());

    stop(&handle, join).await;
}

#[tokio::test]
async fn a_prompt_without_the_flag_leaves_the_circled_workers_in_the_slot() {
    let mut script = vec![
        named("Alpha"),
        answer_text("started"),
        answer_text("second"),
    ];
    script.extend(spare_answers(4));
    let (actor, handle, router) =
        worker_actor(script, worker_provider(vec![worker_report("done")]));
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    handle
        .commands
        .send(CoreCommand::SetUserComposing { composing: true })
        .await
        .unwrap();
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && spawned_id(seen).is_some()
    })
    .await;

    handle.snip.put_circled(vec![WorkerId(1)]);
    let receipt = submit_circled(&handle, ProviderId::Anthropic, false).await;
    assert!(receipt.is_ok(), "{receipt:?}");
    // Wait for the second turn's first plan so the turn is under way.
    request_where(&router, 8, |r| {
        r.user_turn.contains("type a greeting") && !r.user_turn.contains(CIRCLED_SENTENCE)
    })
    .await
    .expect("the second turn plans");

    assert!(!router
        .main_requests()
        .iter()
        .any(|r| r.user_turn.contains(CIRCLED_SENTENCE)));
    assert_eq!(handle.snip.take_circled(), vec![WorkerId(1)]);

    stop(&handle, join).await;
}

#[tokio::test]
async fn a_rejected_prompt_does_not_consume_the_circled_workers() {
    let (actor, handle, router) = worker_actor(spare_answers(4), worker_provider(Vec::new()));
    let join = tokio::spawn(actor.run());
    handle.snip.put_circled(vec![WorkerId(1)]);

    // The active provider is Anthropic; a prompt reviewed for Ollama is refused.
    let receipt = submit_circled(&handle, ProviderId::Ollama, true).await;
    assert_eq!(receipt, Err(crate::PromptSubmissionError::ProviderChanged));
    assert!(router.main_requests().is_empty(), "no plan was requested");
    assert_eq!(handle.snip.take_circled(), vec![WorkerId(1)]);

    stop(&handle, join).await;
}

#[tokio::test]
async fn a_scripted_main_agent_that_calls_message_agent_delivers_the_text_to_that_worker() {
    let mut script = vec![
        named("Alpha"),
        answer_text("started"),
        tool(
            "message_agent",
            serde_json::json!({"id": "w1", "text": "make it shorter"}),
        ),
        answer_text("passed it on"),
    ];
    script.extend(spare_answers(4));
    let busy = RecordingBusy::new();
    let (actor, handle, router) = worker_actor(script, Arc::clone(&busy) as Arc<dyn Provider>);
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    handle
        .commands
        .send(CoreCommand::SetUserComposing { composing: true })
        .await
        .unwrap();
    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| {
        seen.iter().any(is_idle) && spawned_id(seen).is_some()
    })
    .await;

    handle.snip.put_circled(vec![WorkerId(1)]);
    let receipt = submit_circled(&handle, ProviderId::Anthropic, true).await;
    assert!(receipt.is_ok(), "{receipt:?}");
    request_where(&router, 8, |r| r.user_turn.contains(CIRCLED_SENTENCE))
        .await
        .expect("the main agent is told which workers were circled");

    // The worker is still stepping; a later request of its carries the text.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        if busy
            .requests()
            .iter()
            .any(|r| r.user_turn.contains("make it shorter"))
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the worker never saw the relayed message"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    stop(&handle, join).await;
}
