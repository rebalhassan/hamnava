//! Review fixes for the supervisor: revival on the given provider and within
//! the worker limit, inboxes that never block it, the saved config read at
//! every drive, and credits workers ending blocked. Declared as
//! `mod review_fixes;` inside `supervisor.rs`'s `tests` module.

use super::*;

// ---- providers ---------------------------------------------------------

/// Keeps every request's `user_turn`, then answers from a script.
struct Recording {
    id: ProviderId,
    seen: Arc<std::sync::Mutex<Vec<String>>>,
    script: MockProvider,
}

impl Recording {
    fn new(
        id: ProviderId,
        steps: Vec<MockResponse>,
    ) -> (Arc<Self>, Arc<std::sync::Mutex<Vec<String>>>) {
        let script = MockProvider::new(id);
        for step in steps {
            script.push(step);
        }
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        (
            Arc::new(Self {
                id,
                seen: Arc::clone(&seen),
                script,
            }),
            seen,
        )
    }
}

fn count(seen: &Arc<std::sync::Mutex<Vec<String>>>) -> usize {
    seen.lock().unwrap().len()
}

#[async_trait::async_trait]
impl Provider for Recording {
    fn id(&self) -> ProviderId {
        self.id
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
        self.seen.lock().unwrap().push(req.user_turn.clone());
        self.script.complete(req).await
    }
}

/// A credits provider whose plans are refused for want of credits.
struct OutOfCredits;

#[async_trait::async_trait]
impl Provider for OutOfCredits {
    fn id(&self) -> ProviderId {
        ProviderId::Credits
    }
    fn capabilities(&self) -> hamnava_llm::Capabilities {
        MockProvider::new(ProviderId::Ollama).capabilities()
    }
    fn data_leaves_device(&self) -> bool {
        true
    }
    async fn complete(
        &self,
        _: ChatRequest,
    ) -> Result<
        BoxStream<'static, Result<ChatEvent, hamnava_llm::ProviderError>>,
        hamnava_llm::ProviderError,
    > {
        Err(hamnava_llm::ProviderError::Refused(
            "You're out of starter credits. Add credits to keep going.".into(),
        ))
    }
}

// ---- tests -------------------------------------------------------------

#[tokio::test]
async fn revival_runs_on_the_provider_it_is_given() {
    let mut env = env();
    let (first, first_seen) = Recording::new(
        ProviderId::Ollama,
        vec![
            report("needs_input", "Who is Sam?"),
            report("done", "never reached on the first provider"),
        ],
    );
    let id = spawn(&env, first, "mailer").await;
    let parked = ended(&mut env.events, id).await;
    assert_eq!(parked.status, WorkerStatus::Parked);
    assert_eq!(count(&first_seen), 1);

    let (second, second_seen) = Recording::new(ProviderId::Ollama, vec![report("done", "Sent.")]);
    env.handle
        .message(
            id,
            SpawnOrigin::Attended,
            second,
            "Sam Lee".into(),
            KnownUrls::default(),
        )
        .await
        .unwrap();
    let finished = ended(&mut env.events, id).await;
    assert_eq!(finished.status, WorkerStatus::Done);
    assert!(
        count(&second_seen) >= 1,
        "the revived worker plans on the provider it was given"
    );
    assert_eq!(
        count(&first_seen),
        1,
        "the spawn-time provider is not asked again"
    );
}

#[tokio::test]
async fn revival_respects_the_worker_limit() {
    let mut env = env();
    let done = spawn(&env, scripted(vec![report("done", "ok")]), "finisher").await;
    assert_eq!(
        ended(&mut env.events, done).await.status,
        WorkerStatus::Done
    );
    for n in 0..4 {
        spawn(&env, Arc::new(Never), &format!("w{n}")).await;
    }
    let refused = env
        .handle
        .message(
            done,
            SpawnOrigin::Attended,
            scripted(vec![report("done", "again")]),
            "again".into(),
            KnownUrls::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(refused, SupervisorError::TooManyWorkers));
}

#[tokio::test]
async fn a_full_inbox_never_blocks_the_supervisor() {
    let env = env();
    // The worker never answers its plan, so it never drains its inbox.
    let id = spawn(&env, Arc::new(Never), "stuck").await;
    for n in 0..40 {
        tokio::time::timeout(
            Duration::from_secs(1),
            env.handle.message(
                id,
                SpawnOrigin::Attended,
                Arc::new(Never),
                format!("note {n}"),
                KnownUrls::default(),
            ),
        )
        .await
        .expect("a message returns promptly")
        .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(2), env.handle.stop(id))
        .await
        .expect("the supervisor still answers")
        .unwrap();
}

#[tokio::test]
async fn a_worker_reads_memory_and_mcp_from_the_saved_config_at_each_drive() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let mut saved = crate::config::Config::default();
    saved.memory.enabled = false;
    saved.files.granted = vec![dir.path().to_path_buf()];
    crate::save_config(&config_path, &saved).unwrap();

    let db = dir.path().join("ledger.db");
    let (handle, mut events, _join) = start(SupervisorDeps {
        ledger_opener: opener(db),
        secrets: Arc::new(NullSecretStore::new()),
        mcp_config: McpConfig::default(),
        config_persistence: Some((config_path, Arc::new(tokio::sync::Mutex::new(())))),
        // What the supervisor captured at start says memory is on.
        memory_enabled: true,
        config: AgentsConfig::default(),
        files: crate::FilesConfig::default(),
        tools: crate::agent_tools::toolbox::ToolDeps::new(Arc::new(NullSecretStore::new())),
        credits: false,
    });
    let (provider, seen) = Recording::new(
        ProviderId::Ollama,
        vec![
            tool("recall", serde_json::json!({"query": "dark mode"})),
            report("done", "Tried."),
        ],
    );
    let id = handle
        .spawn(
            "main-run".into(),
            SpawnOrigin::Attended,
            provider,
            "rememberer".into(),
            "brief".into(),
            vec![],
            Vec::new(),
            KnownUrls::default(),
        )
        .await
        .unwrap();
    ended(&mut events, id).await;
    let turns = seen.lock().unwrap().clone();
    let after_recall = turns.get(1).expect("a plan followed the recall");
    assert!(
        after_recall.contains("memory is turned off"),
        "the saved config switched memory off for the worker: {after_recall}"
    );
}

#[tokio::test]
async fn a_credits_worker_out_of_credits_ends_blocked() {
    let mut env = env();
    let id = spawn(&env, Arc::new(OutOfCredits), "spender").await;
    let finished = ended(&mut env.events, id).await;
    assert_eq!(finished.status, WorkerStatus::Blocked);
    let said = format!(
        "{} {}",
        finished.reason.clone().unwrap_or_default(),
        finished
            .report
            .as_ref()
            .map(|r| r.summary.clone())
            .unwrap_or_default()
    )
    .to_lowercase();
    assert!(said.contains("credits"), "reason mentions credits: {said}");
    assert_eq!(roster_status(&env, id).await, WorkerStatus::Blocked);
}
