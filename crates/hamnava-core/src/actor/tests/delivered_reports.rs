//! A report the main agent already passed on stays in its context while the
//! worker is listed, so "type that poem" works after the report turn.
//! Declared as `mod delivered_reports;` inside `actor.rs`'s `tests` module.

use std::time::Duration;

use super::teamwork_turns::request_where;
use super::*;

/// The fixed first sentence of a report turn's goal.
const REPORT_SENTENCE: &str =
    "Your workers reported. Decide what, if anything, the user should hear.";

fn is_report_turn(request: &ChatRequest) -> bool {
    request.user_turn.contains(REPORT_SENTENCE)
}

/// Runs a user turn that spawns one worker, waits for its report turn to
/// finish, and returns the worker's id.
async fn report_passed_on(
    handle: &SessionHandle,
    events: &mut broadcast::Receiver<CoreEvent>,
    router: &RoutingProvider,
) -> hamnava_agent::teamwork::WorkerId {
    submit_agent_prompt(handle, ProviderId::Anthropic)
        .await
        .unwrap();
    let seen = events_until(events, |seen| {
        seen.iter().any(is_idle)
            && seen
                .iter()
                .any(|event| matches!(event, CoreEvent::WorkerEnded { .. }))
    })
    .await;
    let id = seen
        .iter()
        .find_map(|event| match event {
            CoreEvent::WorkerSpawned { worker } => Some(worker.id),
            _ => None,
        })
        .unwrap();
    request_where(router, 8, is_report_turn)
        .await
        .expect("a report turn passes the report on");
    // The scripted report turn answers at once; let it settle.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    id
}

fn actor_with_one_report() -> (SessionActor, SessionHandle, Arc<RoutingProvider>) {
    worker_actor(
        vec![
            spawn_essay(),
            answer_text("started"),
            answer_text("Your essay is ready."),
            answer_text("next answer"),
            answer_text("spare"),
        ],
        worker_provider(vec![worker_report("essay drafted in full")]),
    )
}

#[tokio::test]
async fn a_report_already_passed_on_rides_with_the_next_user_turn() {
    let (actor, handle, router) = actor_with_one_report();
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    report_passed_on(&handle, &mut events, &router).await;
    // Drop the report turn's own idle so the wait below is for the new turn.
    while events.try_recv().is_ok() {}
    let before = router.main_requests().len();

    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| seen.iter().any(is_idle)).await;

    let requests = router.main_requests();
    let turn = &requests
        .get(before)
        .expect("the next turn asked the model")
        .user_turn;
    assert!(!turn.contains(REPORT_SENTENCE), "{turn}");
    assert!(turn.contains("essay drafted in full"), "{turn}");
    assert_eq!(turn.matches("<worker_report").count(), 1, "{turn}");

    handle.commands.send(CoreCommand::Shutdown).await.unwrap();
    join.await.unwrap();
}

#[tokio::test]
async fn dismissing_a_worker_drops_its_report_from_the_next_turn() {
    let (actor, handle, router) = actor_with_one_report();
    let mut events = handle.events.subscribe();
    let join = tokio::spawn(actor.run());
    let id = report_passed_on(&handle, &mut events, &router).await;
    handle
        .commands
        .send(CoreCommand::DismissWorker { id })
        .await
        .unwrap();
    // Drop the report turn's own idle so the wait below is for the new turn.
    while events.try_recv().is_ok() {}
    let before = router.main_requests().len();

    submit_agent_prompt(&handle, ProviderId::Anthropic)
        .await
        .unwrap();
    events_until(&mut events, |seen| seen.iter().any(is_idle)).await;

    let requests = router.main_requests();
    let turn = &requests
        .get(before)
        .expect("the next turn asked the model")
        .user_turn;
    assert!(!turn.contains("essay drafted in full"), "{turn}");

    handle.commands.send(CoreCommand::Shutdown).await.unwrap();
    join.await.unwrap();
}
