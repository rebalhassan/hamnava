//! Spawning a worker onto a narrowed set of folders, and the one-writer rule
//! for paths. Declared as `mod folders_and_claims;` inside `supervisor.rs`'s
//! `tests` module.

use super::*;

/// A provider that holds its first plan until released, then reports done.
fn gated_done() -> (Arc<dyn Provider>, Arc<tokio::sync::Notify>) {
    let release = Arc::new(tokio::sync::Notify::new());
    let script = MockProvider::new(ProviderId::Ollama);
    script.push(report("done", "Written."));
    let provider = Gated {
        release: Arc::clone(&release),
        seen: Arc::new(std::sync::Mutex::new(Vec::new())),
        script,
    };
    (Arc::new(provider), release)
}

async fn spawn_in(
    env: &Env,
    provider: Arc<dyn Provider>,
    name: &str,
    folders: Vec<String>,
) -> Result<WorkerId, SupervisorError> {
    env.handle
        .spawn(
            "main-run".into(),
            SpawnOrigin::Attended,
            provider,
            name.into(),
            format!("brief for {name}"),
            vec!["first task".into()],
            folders,
            KnownUrls::default(),
        )
        .await
}

#[tokio::test]
async fn a_spawn_narrowing_outside_the_grant_fails_with_the_tools_sentence() {
    let env = env();
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().to_string_lossy().into_owned();

    let err = spawn_in(&env, Arc::new(Never), "stray", vec![outside])
        .await
        .unwrap_err();
    match err {
        SupervisorError::Folders(sentence) => {
            assert_ne!(sentence, "");
            assert!(sentence.ends_with('.'), "a full sentence: {sentence}");
        }
        other => panic!("expected Folders, got {other:?}"),
    }
    assert_eq!(
        env.handle.roster().await.unwrap().len(),
        0,
        "no worker was added"
    );
}

#[tokio::test]
async fn a_spawn_with_a_folder_inside_the_grant_starts() {
    let env = env();
    std::fs::create_dir(env.grant.join("Essays")).unwrap();

    let id = spawn_in(&env, Arc::new(Never), "essayist", vec!["Essays".into()])
        .await
        .unwrap();
    assert_eq!(roster_status(&env, id).await, WorkerStatus::Working);
}

#[tokio::test]
async fn a_second_workers_write_to_a_path_the_first_wrote_fails_naming_the_first() {
    let env = env();
    let first = spawn(&env, Arc::new(Never), "drafter").await;
    let second = spawn(&env, Arc::new(Never), "editor").await;
    let path = env.grant.join("notes.txt");

    env.handle
        .claim_write(Some(first), path.clone())
        .await
        .unwrap();
    let err = env
        .handle
        .claim_write(Some(second), path)
        .await
        .unwrap_err();
    match &err {
        SupervisorError::WrittenByAnother { name } => assert_eq!(name, "drafter"),
        other => panic!("expected WrittenByAnother, got {other:?}"),
    }
    assert!(err.to_string().contains("drafter"));
}

#[tokio::test]
async fn the_claim_is_free_again_after_the_first_ends() {
    let mut env = env();
    let (provider, release) = gated_done();
    let first = spawn(&env, provider, "drafter").await;
    let second = spawn(&env, Arc::new(Never), "editor").await;
    let path = env.grant.join("notes.txt");

    env.handle
        .claim_write(Some(first), path.clone())
        .await
        .unwrap();
    assert!(matches!(
        env.handle.claim_write(Some(second), path.clone()).await,
        Err(SupervisorError::WrittenByAnother { .. })
    ));

    release.notify_one();
    assert_eq!(
        ended(&mut env.events, first).await.status,
        WorkerStatus::Done
    );
    env.handle.claim_write(Some(second), path).await.unwrap();
}

#[tokio::test]
async fn the_same_owner_can_claim_twice() {
    let env = env();
    let id = spawn(&env, Arc::new(Never), "drafter").await;
    let path = env.grant.join("notes.txt");

    env.handle
        .claim_write(Some(id), path.clone())
        .await
        .unwrap();
    env.handle.claim_write(Some(id), path).await.unwrap();
}

#[tokio::test]
async fn the_main_agent_is_named_when_it_holds_the_claim() {
    let env = env();
    let id = spawn(&env, Arc::new(Never), "drafter").await;
    let path = env.grant.join("notes.txt");

    env.handle.claim_write(None, path.clone()).await.unwrap();
    let err = env.handle.claim_write(Some(id), path).await.unwrap_err();
    match &err {
        SupervisorError::WrittenByAnother { name } => assert_eq!(name, "The main agent"),
        other => panic!("expected WrittenByAnother, got {other:?}"),
    }
    assert!(err.to_string().contains("The main agent"));
}
