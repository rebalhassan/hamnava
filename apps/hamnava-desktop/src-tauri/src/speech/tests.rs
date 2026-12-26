use super::*;
use async_trait::async_trait;
use hamnava_audio::{
    output::PreparedOutput,
    tts::{PcmStream, VoiceChoice, VoicePage},
};
use hamnava_core::CompletedReply;
use hamnava_secrets::{NullSecretStore, Secret, SecretKey};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::watch;
use zeroize::Zeroizing;

#[derive(Default)]
struct FakeProvider {
    next: Mutex<Option<TtsError>>,
    texts: Mutex<Vec<String>>,
    calls: AtomicUsize,
    stall: AtomicBool,
    wait_before_send: AtomicBool,
    entered: AtomicBool,
    release: tokio::sync::Notify,
    active: Arc<AtomicUsize>,
    peak: AtomicUsize,
    pages: Mutex<std::collections::VecDeque<VoicePage>>,
    catalog_wait: AtomicBool,
    catalog_entered: AtomicUsize,
    catalog_active: Arc<AtomicUsize>,
    catalog_peak: AtomicUsize,
    catalog_release: tokio::sync::Notify,
    voices: Mutex<Vec<String>>,
    socket: Mutex<Option<Box<dyn hamnava_audio::tts::SpeechSocket>>>,
    socket_opens: AtomicUsize,
    socket_stall: AtomicBool,
}
struct RequestGuard(Arc<AtomicUsize>);
impl Drop for RequestGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
#[async_trait]
impl TtsProvider for FakeProvider {
    async fn voices(&self, _: Secret, _: Option<String>) -> Result<VoicePage, TtsError> {
        let active = self.catalog_active.fetch_add(1, Ordering::SeqCst) + 1;
        self.catalog_peak.fetch_max(active, Ordering::SeqCst);
        let _request = RequestGuard(self.catalog_active.clone());
        self.catalog_entered.fetch_add(1, Ordering::SeqCst);
        if self.catalog_wait.load(Ordering::SeqCst) {
            self.catalog_release.notified().await;
        }
        let page = self.pages.lock().unwrap().pop_front();
        if let Some(page) = page {
            return Ok(page);
        }
        Ok(VoicePage {
            voices: vec![VoiceChoice {
                voice_id: VoiceId::parse("voice_1".into())?,
                name: "A voice".into(),
            }],
            has_more: false,
            next_page_token: None,
        })
    }
    async fn synthesize(
        &self,
        _: Secret,
        voice: VoiceId,
        text: SpokenText,
    ) -> Result<PcmStream, TtsError> {
        self.voices.lock().unwrap().push(voice.as_str().to_owned());
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        let _request = RequestGuard(self.active.clone());
        if self.wait_before_send.load(Ordering::SeqCst) {
            self.entered.store(true, Ordering::SeqCst);
            self.release.notified().await;
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.texts.lock().unwrap().push(text.expose().to_owned());
        if self.stall.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let error = self.next.lock().unwrap().take();
        if let Some(error) = error {
            return Err(error);
        }
        Ok(Box::pin(futures_util::stream::iter([Ok(
            bytes::Bytes::from_static(&[0, 1, 0, 1]),
        )])))
    }
    async fn open_socket(
        &self,
        _: Secret,
        _: VoiceId,
    ) -> Result<Option<Box<dyn hamnava_audio::tts::SpeechSocket>>, TtsError> {
        self.socket_opens.fetch_add(1, Ordering::SeqCst);
        if self.socket_stall.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        Ok(self.socket.lock().unwrap().take())
    }
}
#[derive(Default)]
struct FakeOutput {
    active: Arc<AtomicUsize>,
    peak: AtomicUsize,
    preparing: AtomicBool,
    stall: AtomicBool,
    fail: Mutex<Option<TtsError>>,
    panic: AtomicBool,
    reap_failure: AtomicBool,
    samples: Arc<AtomicUsize>,
}
struct FakeLease {
    active: Arc<AtomicUsize>,
    started: watch::Sender<bool>,
    samples: Arc<AtomicUsize>,
    cancel: PlaybackCancel,
}
impl Drop for FakeLease {
    fn drop(&mut self) {
        // Match the real native lease: retiring output always invalidates its feed.
        self.cancel.cancel();
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}
#[async_trait]
impl OutputFactory for FakeOutput {
    async fn prepare(&self, cancel: PlaybackCancel) -> Result<Box<dyn PreparedOutput>, TtsError> {
        self.preparing.store(true, Ordering::SeqCst);
        assert!(
            !self.panic.swap(false, Ordering::SeqCst),
            "scripted native worker panic"
        );
        if self.stall.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let error = self.fail.lock().unwrap().take();
        if let Some(error) = error {
            return Err(error);
        }
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        Ok(Box::new(FakeLease {
            active: self.active.clone(),
            started: watch::channel(false).0,
            samples: self.samples.clone(),
            cancel,
        }))
    }
    async fn reap(&self, _: PlaybackCancel) -> Result<(), TtsError> {
        if self.reap_failure.load(Ordering::SeqCst) {
            Err(TtsError::Device)
        } else {
            Ok(())
        }
    }
    async fn shutdown(&self) -> Result<(), TtsError> {
        Ok(())
    }
}
#[async_trait]
impl PreparedOutput for FakeLease {
    async fn push(&mut self, pcm: Zeroizing<Vec<f32>>) -> Result<(), TtsError> {
        self.samples.fetch_add(pcm.len(), Ordering::SeqCst);
        self.started.send_replace(true);
        Ok(())
    }
    fn started(&self) -> watch::Receiver<bool> {
        self.started.subscribe()
    }
    async fn finish(&mut self) -> Result<(), TtsError> {
        Ok(())
    }
    async fn close(self: Box<Self>) -> Result<(), TtsError> {
        Ok(())
    }
}
struct SpeechFixture {
    controller: Arc<SpeechController>,
    provider: Arc<FakeProvider>,
    credits: Arc<FakeProvider>,
    output: Arc<FakeOutput>,
    events: Arc<Mutex<Vec<SpeechEvent>>>,
    visible: Arc<AtomicBool>,
    interlock: Arc<AudioInterlock>,
}
impl SpeechFixture {
    fn ready() -> Self {
        let store = Arc::new(NullSecretStore::new());
        store
            .set(SecretKey::ElevenLabsApiKey, &Secret::new("test-key".into()))
            .unwrap();
        Self::with_store(store)
    }
    fn with_store(store: Arc<dyn SecretStore>) -> Self {
        Self::build(
            store,
            TtsConfig {
                enabled: true,
                voice_id: Some("voice_1".into()),
                voice_name: Some("Voice One".into()),
                disclosure_acknowledged: true,
            },
            true,
        )
    }
    fn build(store: Arc<dyn SecretStore>, config: TtsConfig, with_credits: bool) -> Self {
        let provider = Arc::new(FakeProvider::default());
        let credits = Arc::new(FakeProvider::default());
        let credits_provider: Option<Arc<dyn TtsProvider>> =
            with_credits.then(|| credits.clone() as Arc<dyn TtsProvider>);
        let output = Arc::new(FakeOutput::default());
        let events = Arc::new(Mutex::new(Vec::new()));
        let visible = Arc::new(AtomicBool::new(true));
        let interlock = Arc::new(AudioInterlock::new());
        let visibility = visible.clone();
        let emitted = events.clone();
        let controller = Arc::new(SpeechController::new(
            config,
            store,
            provider.clone(),
            credits_provider,
            output.clone(),
            interlock.clone(),
            Arc::new(move |_| visibility.load(Ordering::SeqCst)),
            Arc::new(move |event| emitted.lock().unwrap().push(event)),
        ));
        Self {
            controller,
            provider,
            credits,
            output,
            events,
            visible,
            interlock,
        }
    }
    fn fail_next(&self, error: TtsError) {
        *self.provider.next.lock().unwrap() = Some(error);
    }
    async fn complete_turn(&self, text: String) {
        let message_id = MessageId::new();
        self.controller.observe(ReplyLifecycle::Started {
            message_id,
            started_at: Instant::now(),
        });
        self.controller
            .observe(ReplyLifecycle::Completed(CompletedReply {
                message_id,
                text,
            }));
        self.wait_idle().await;
    }
    async fn wait_idle(&self) {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if self.controller.status().await.unwrap().active.is_none() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    fn maximum_active_requests(&self) -> usize {
        self.provider.peak.load(Ordering::SeqCst)
    }
    fn maximum_active_outputs(&self) -> usize {
        self.output.peak.load(Ordering::SeqCst)
    }
    fn finished_count(&self) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| event.state == SpeechState::Finished)
            .count()
    }
}

struct BarrierStore {
    store: NullSecretStore,
    delay: AtomicBool,
    entered: AtomicBool,
    release: Mutex<bool>,
    wake: std::sync::Condvar,
    fail_set: AtomicBool,
}
impl BarrierStore {
    fn ready(delay: bool) -> Self {
        let store = NullSecretStore::new();
        store
            .set(SecretKey::ElevenLabsApiKey, &Secret::new("initial".into()))
            .unwrap();
        Self {
            store,
            delay: AtomicBool::new(delay),
            entered: AtomicBool::new(false),
            release: Mutex::new(false),
            wake: std::sync::Condvar::new(),
            fail_set: AtomicBool::new(false),
        }
    }
    fn unblock(&self) {
        *self.release.lock().unwrap() = true;
        self.wake.notify_all();
    }
}
impl SecretStore for BarrierStore {
    fn get(&self, key: SecretKey) -> Result<Option<Secret>, hamnava_secrets::SecretsError> {
        if self.delay.swap(false, Ordering::SeqCst) {
            self.entered.store(true, Ordering::SeqCst);
            let mut released = self.release.lock().unwrap();
            while !*released {
                released = self.wake.wait(released).unwrap();
            }
            drop(released);
        }
        self.store.get(key)
    }
    fn set(&self, key: SecretKey, value: &Secret) -> Result<(), hamnava_secrets::SecretsError> {
        if self.fail_set.load(Ordering::SeqCst) {
            return Err(hamnava_secrets::SecretsError::Unavailable);
        }
        self.store.set(key, value)
    }
    fn delete(&self, key: SecretKey) -> Result<(), hamnava_secrets::SecretsError> {
        self.store.delete(key)
    }
    fn is_available(&self) -> bool {
        self.store.is_available()
    }
}

#[tokio::test]
async fn revoke_during_key_read_has_zero_send_and_next_attempt_succeeds() {
    let store = Arc::new(BarrierStore::ready(true));
    let fixture = SpeechFixture::with_store(store.clone());
    let controller = fixture.controller.clone();
    let preview = tokio::spawn(async move { controller.preview().await });
    while !store.entered.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    settings.acknowledge(false).await.unwrap();
    store.unblock();
    assert_eq!(preview.await.unwrap(), Err(TtsError::Cancelled));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    settings.acknowledge(true).await.unwrap();
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_key_write_requires_explicit_key_repair_not_just_old_consent() {
    let store = Arc::new(BarrierStore::ready(false));
    let fixture = SpeechFixture::with_store(store.clone());
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    store.fail_set.store(true, Ordering::SeqCst);
    assert!(settings.set_key("replacement".into()).await.is_err());
    settings.acknowledge(true).await.unwrap();
    assert!(settings.refresh_voices().await.is_err());
    assert!(fixture.controller.preview().await.is_err());
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    store.fail_set.store(false, Ordering::SeqCst);
    settings.set_key("repaired".into()).await.unwrap();
    settings.acknowledge(true).await.unwrap();
    settings.refresh_voices().await.unwrap();
    settings
        .set_preferences(TtsPreferences {
            enabled: true,
            voice_id: Some("voice_1".into()),
        })
        .await
        .unwrap();
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[test]
fn native_visibility_is_fail_closed_owner_scoped_and_non_dispatching() {
    let visibility = NativeVisibility::default();
    assert!(!visibility.visible("panel".into()));
    assert!(!visibility.visible("settings".into()));
    visibility.observe("panel".into(), true, false);
    assert!(visibility.visible("panel".into()));
    assert!(!visibility.visible("settings".into()));
    visibility.observe("settings".into(), true, false);
    visibility.observe("panel".into(), true, true);
    assert!(!visibility.visible("panel".into()));
    assert!(visibility.visible("settings".into()));
    visibility.observe("settings".into(), false, false);
    assert!(!visibility.visible("settings".into()));
    assert!(!visibility.visible("inspector".into()));
}

#[tokio::test]
async fn native_visibility_callbacks_never_hold_authorization_lock() {
    let store = Arc::new(NullSecretStore::new());
    store
        .set(SecretKey::ElevenLabsApiKey, &Secret::new("fixture".into()))
        .unwrap();
    let slot = Arc::new(Mutex::new(std::sync::Weak::<SpeechController>::new()));
    let probe = slot.clone();
    let controller = Arc::new(SpeechController::new(
        TtsConfig {
            enabled: true,
            voice_id: Some("voice_1".into()),
            voice_name: Some("Voice One".into()),
            disclosure_acknowledged: true,
        },
        store,
        Arc::new(FakeProvider::default()),
        None,
        Arc::new(FakeOutput::default()),
        Arc::new(AudioInterlock::new()),
        Arc::new(move |_| {
            let controller = probe.lock().unwrap().upgrade().unwrap();
            assert!(
                controller.deps.policy.try_lock().is_ok(),
                "native window callbacks cannot run under the authorization lock"
            );
            true
        }),
        Arc::new(|_| {}),
    ));
    *slot.lock().unwrap() = Arc::downgrade(&controller);
    controller.preview().await.unwrap();
    while controller.status().await.unwrap().active.is_some() {
        tokio::task::yield_now().await;
    }
    controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn settings_close_stops_only_its_preview() {
    let fixture = SpeechFixture::ready();
    let id = MessageId::new();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    fixture.controller.owner_hidden("settings".into());
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id: id,
            text: "panel reply".into(),
        }));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    fixture.provider.stall.store(true, Ordering::SeqCst);
    fixture.controller.preview().await.unwrap();
    while fixture.provider.active.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    fixture.controller.owner_hidden("settings".into());
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.active.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn panel_hide_or_destroy_invalidates_reply() {
    let fixture = SpeechFixture::ready();
    let id = MessageId::new();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    fixture.controller.owner_hidden("panel".into());
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id: id,
            text: "hidden old reply".into(),
        }));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn finished_capture_still_invalidates_prior_reply() {
    let fixture = SpeechFixture::ready();
    let id = MessageId::new();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    drop(fixture.controller.before_capture().unwrap());
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id: id,
            text: "old pre-recording reply".into(),
        }));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.complete_turn("fresh reply".into()).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn shutdown_joins_listener_and_speech_jobs() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    let (sender, receiver) = tokio::sync::watch::channel(ReplyLifecycle::Idle);
    let listener = ReplyListener::new(
        receiver,
        tokio::sync::broadcast::channel(1).1,
        fixture.controller.clone(),
    );
    let id = MessageId::new();
    sender.send_replace(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    while fixture.controller.deps.policy().binding.is_none() {
        tokio::task::yield_now().await;
    }
    sender.send_replace(ReplyLifecycle::Completed(CompletedReply {
        message_id: id,
        text: "owned listener reply".into(),
    }));
    while fixture.provider.active.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    listener.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
    assert!(listener.task.lock().unwrap().is_none());
    assert!(fixture.controller.supervisor.lock().unwrap().is_none());
    assert_eq!(fixture.provider.active.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.output.active.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn mounting_native_listener_never_replays_a_completed_snapshot() {
    let fixture = SpeechFixture::ready();
    let (_sender, receiver) =
        tokio::sync::watch::channel(ReplyLifecycle::Completed(CompletedReply {
            message_id: MessageId::new(),
            text: "historical".into(),
        }));
    let listener = ReplyListener::new(
        receiver,
        tokio::sync::broadcast::channel(1).1,
        fixture.controller.clone(),
    );
    tokio::task::yield_now().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    listener.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn stale_error_cannot_clear_newer_generation() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    let old = fixture.controller.preview().await.unwrap();
    let message_id = MessageId::new();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id,
        started_at: Instant::now(),
    });
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id,
            text: "New answer".into(),
        }));
    let active = fixture.controller.status().await.unwrap().active.unwrap();
    assert!(active.generation > old);
    fixture
        .controller
        .deps
        .state(old, SpeechState::Error, Some(TtsError::Auth));
    assert_eq!(
        fixture
            .controller
            .status()
            .await
            .unwrap()
            .active
            .unwrap()
            .generation,
        active.generation
    );
    fixture.controller.new_prompt_attempt();
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.peak.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.output.peak.load(Ordering::SeqCst), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn retained_output_cleanup_retries_without_a_new_paid_job_and_unblocks_capture() {
    let fixture = SpeechFixture::ready();
    fixture.output.reap_failure.store(true, Ordering::SeqCst);
    fixture.complete_turn("First".into()).await;
    assert!(fixture.controller.status().await.unwrap().active.is_none());
    fixture.output.reap_failure.store(false, Ordering::SeqCst);
    let controller = fixture.controller.clone();
    let mic = tokio::task::spawn_blocking(move || controller.before_capture())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    drop(mic);
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_setup_and_unavailable_keystore_skip_without_paid_requests() {
    for store in [NullSecretStore::new(), NullSecretStore::unavailable()] {
        let fixture = SpeechFixture::with_store(Arc::new(store));
        fixture.complete_turn("Unconfigured answer".into()).await;
        assert!(fixture.controller.preview().await.is_err());
        fixture.wait_idle().await;
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.output.peak.load(Ordering::SeqCst), 0);
        fixture.controller.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn device_preflight_failure_and_worker_panic_recover_before_post() {
    let fixture = SpeechFixture::ready();
    *fixture.output.fail.lock().unwrap() = Some(TtsError::Device);
    assert_eq!(fixture.controller.preview().await, Err(TtsError::Device));
    fixture.wait_idle().await;
    fixture.output.panic.store(true, Ordering::SeqCst);
    assert_eq!(fixture.controller.preview().await, Err(TtsError::Worker));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn native_lease_retirement_preserves_provider_errors_and_success() {
    for expected in [None, Some(TtsError::Permission), Some(TtsError::Network)] {
        let fixture = SpeechFixture::ready();
        if let Some(error) = expected {
            fixture.fail_next(error);
        }
        fixture.controller.preview().await.unwrap();
        fixture.wait_idle().await;
        let terminal = fixture.events.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            terminal.state,
            if expected.is_some() {
                SpeechState::Error
            } else {
                SpeechState::Finished
            }
        );
        assert_eq!(
            terminal.code.as_deref(),
            expected.as_ref().map(TtsError::code)
        );
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.output.active.load(Ordering::SeqCst), 0);
        fixture.controller.shutdown().await.unwrap();
    }
}

#[derive(Clone)]
struct MetadataLog(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for MetadataLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn speech_diagnostics_locate_stalls_without_logging_payload_or_credentials() {
    // Subscriber/callsite state is process-global. Isolate this regression from concurrent
    // lifecycle tests, just as native startup regressions isolate their global runtime state.
    const CHILD: &str = "HAMNAVA_SPEECH_DIAGNOSTICS_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "speech::tests::speech_diagnostics_locate_stalls_without_logging_payload_or_credentials", "--nocapture"])
            .env(CHILD, "1")
            .output().unwrap();
        assert!(
            output.status.success(),
            "isolated diagnostics regression failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let writer = MetadataLog(bytes.clone());
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    // One process-wide collector keeps callsite interest stable while other native tests run.
    // This is the only subscriber installed by the library test binary.
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let fixture = SpeechFixture::ready();
    fixture.fail_next(TtsError::Permission);
    fixture
        .complete_turn("private-synthetic-reply".into())
        .await;
    fixture.controller.shutdown().await.unwrap();
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    for stage in ["key_read", "output_prepare", "request_start", "terminal"] {
        assert!(
            log.contains(stage),
            "missing diagnostic stage {stage}: {log}"
        );
    }
    assert!(log.contains("permission"));
    for sensitive in [
        "test-key",
        "private-synthetic-reply",
        "voice_1",
        "xi-api-key",
    ] {
        assert!(
            !log.contains(sensitive),
            "diagnostics leaked sensitive data"
        );
    }
}

#[tokio::test]
async fn stalled_preparation_times_out_and_next_preview_recovers() {
    let fixture = SpeechFixture::ready();
    fixture.output.stall.store(true, Ordering::SeqCst);
    let controller = fixture.controller.clone();
    let task = tokio::spawn(async move { controller.preview().await });
    while !fixture.output.preparing.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(121)).await;
    assert_eq!(task.await.unwrap(), Err(TtsError::Timeout));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.output.stall.store(false, Ordering::SeqCst);
    tokio::time::resume();
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn every_failed_synthesis_releases_busy_and_next_reply_succeeds() {
    for error in [
        TtsError::Auth,
        TtsError::RateLimited,
        TtsError::Rejected,
        TtsError::Network,
        TtsError::Timeout,
        TtsError::Device,
        TtsError::MalformedAudio,
        TtsError::Worker,
    ] {
        let fixture = SpeechFixture::ready();
        fixture.fail_next(error);
        fixture.complete_turn("First answer".into()).await;
        assert!(fixture.controller.status().await.unwrap().active.is_none());
        fixture.complete_turn("Second answer".into()).await;
        assert_eq!(
            fixture.provider.calls.load(Ordering::SeqCst),
            2,
            "only the explicit two completions, never a paid retry"
        );
        assert_eq!(
            *fixture.provider.texts.lock().unwrap(),
            ["First answer", "Second answer"]
        );
        assert!(fixture.controller.status().await.unwrap().active.is_none());
        assert_eq!(fixture.finished_count(), 1);
        assert_eq!(fixture.maximum_active_requests(), 1);
        assert_eq!(fixture.provider.active.load(Ordering::SeqCst), 0);
        assert_eq!(fixture.maximum_active_outputs(), 1);
        assert_eq!(fixture.output.active.load(Ordering::SeqCst), 0);
        fixture.controller.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn unseen_duplicate_hidden_or_invalidated_completions_never_send() {
    let fixture = SpeechFixture::ready();
    let id = MessageId::new();
    let completion = ReplyLifecycle::Completed(CompletedReply {
        message_id: id,
        text: "answer".into(),
    });
    fixture.controller.observe(completion.clone());
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    fixture.controller.observe(completion.clone());
    fixture.wait_idle().await;
    fixture.controller.observe(completion);
    fixture.wait_idle().await;
    assert_eq!(
        fixture.provider.calls.load(Ordering::SeqCst),
        0,
        "even skipped completion is consumed"
    );
    let id = MessageId::new();
    let started_at = Instant::now();
    fixture.controller.new_prompt_attempt();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id: id,
        started_at,
    });
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id: id,
            text: "old".into(),
        }));
    fixture.visible.store(false, Ordering::SeqCst);
    fixture.complete_turn("hidden".into()).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn preview_uses_fixed_phrase_and_debounces_then_cancel_allows_retry() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    fixture.controller.preview().await.unwrap();
    assert_eq!(fixture.controller.preview().await, Err(TtsError::Busy));
    fixture.controller.stop_owner("settings".into());
    fixture.wait_idle().await;
    fixture.provider.stall.store(false, Ordering::SeqCst);
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert!(fixture
        .provider
        .texts
        .lock()
        .unwrap()
        .iter()
        .all(|text| text == "Hello, I'm Hamnava. This is my voice."));
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn microphone_busy_and_missing_setup_have_zero_requests() {
    let fixture = SpeechFixture::ready();
    let mic = fixture.interlock.clone().before_capture().unwrap();
    fixture.complete_turn("during recording".into()).await;
    assert_eq!(fixture.controller.preview().await, Err(TtsError::Busy));
    drop(mic);
    fixture.controller.shutdown().await.unwrap();
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn settings_key_change_clears_authorization_and_persistence_failure_fails_closed() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    settings.set_key("replacement".into()).await.unwrap();
    assert!(!fixture.controller.config().disclosure_acknowledged);
    assert!(fixture.controller.config().voice_id.is_none());
    assert_eq!(
        fixture.controller.preview().await,
        Err(TtsError::DisclosureRequired)
    );
    let invalid = SpeechSettings::new(
        dir.path().to_path_buf(),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    assert!(invalid.acknowledge(true).await.is_err());
    fixture
        .complete_turn("after failed persistence".into())
        .await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn revoke_before_post_and_visibility_loss_cancel_without_sticking() {
    let fixture = SpeechFixture::ready();
    fixture
        .provider
        .wait_before_send
        .store(true, Ordering::SeqCst);
    fixture.controller.preview().await.unwrap();
    while !fixture.provider.entered.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    settings.acknowledge(false).await.unwrap();
    fixture.provider.release.notify_waiters();
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    settings.acknowledge(true).await.unwrap();
    fixture
        .provider
        .wait_before_send
        .store(false, Ordering::SeqCst);
    fixture.provider.stall.store(true, Ordering::SeqCst);
    fixture.controller.preview().await.unwrap();
    fixture.visible.store(false, Ordering::SeqCst);
    fixture.wait_idle().await;
    assert_eq!(fixture.output.active.load(Ordering::SeqCst), 0);
    fixture.visible.store(true, Ordering::SeqCst);
    fixture.provider.stall.store(false, Ordering::SeqCst);
    fixture.complete_turn("After recovery".into()).await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn cancelled_setup_save_leaves_quiet_repairable_authorization() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    let held = gate.clone().lock_owned().await;
    let settings = Arc::new(SpeechSettings::new(
        dir.path().join("config.toml"),
        gate,
        fixture.controller.clone(),
    ));
    let action = settings.clone();
    let task = tokio::spawn(async move { action.acknowledge(true).await });
    while !fixture.controller.deps.policy().blocked {
        tokio::task::yield_now().await;
    }
    task.abort();
    let _ = task.await;
    drop(held);
    assert!(!fixture.controller.config().disclosure_acknowledged);
    assert!(fixture.controller.config().voice_id.is_none());
    assert!(fixture
        .controller
        .status()
        .await
        .unwrap()
        .setup_hint
        .is_some());
    settings.acknowledge(true).await.unwrap();
    settings.refresh_voices().await.unwrap();
    settings
        .set_preferences(TtsPreferences {
            enabled: true,
            voice_id: Some("voice_1".into()),
        })
        .await
        .unwrap();
    fixture.controller.preview().await.unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn stale_generic_settings_save_cannot_restore_tts() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    let path = dir.path().join("config.toml");
    let settings = SpeechSettings::new(path.clone(), gate.clone(), fixture.controller.clone());
    let stale = hamnava_core::Config {
        tts: fixture.controller.config(),
        ..Default::default()
    };
    settings.set_key("changed".into()).await.unwrap();
    settings::update_config(path.clone(), gate, fixture.controller.clone(), move |_| {
        Ok(stale)
    })
    .await
    .unwrap();
    let saved = hamnava_core::load_config(&path).unwrap();
    assert!(!saved.tts.disclosure_acknowledged);
    assert!(saved.tts.voice_id.is_none());
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn cancelled_config_writer_retains_serialization_until_file_work_finishes() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(tokio::sync::Mutex::new(()));
    let path = dir.path().join("config.toml");
    let (release, wait) = std::sync::mpsc::channel();
    let entered = Arc::new(AtomicBool::new(false));
    let flag = entered.clone();
    let task_gate = gate.clone();
    let controller = fixture.controller.clone();
    let task = tokio::spawn(async move {
        settings::update_config(path, task_gate, controller, move |config| {
            flag.store(true, Ordering::SeqCst);
            wait.recv().unwrap();
            Ok(config)
        })
        .await
    });
    while !entered.load(Ordering::SeqCst) {
        tokio::task::yield_now().await;
    }
    task.abort();
    let _ = task.await;
    assert!(
        gate.try_lock().is_err(),
        "a cancelled caller cannot release a live file writer's gate"
    );
    release.send(()).unwrap();
    fixture.controller.shutdown().await.unwrap();
    assert!(gate.try_lock().is_ok());
}

fn catalog_page(start: usize, count: usize, more: bool, token: Option<String>) -> VoicePage {
    VoicePage {
        voices: (start..start + count)
            .map(|id| VoiceChoice {
                voice_id: VoiceId::parse(format!("voice_{id}")).unwrap(),
                name: "<script>untrusted</script>".into(),
            })
            .collect(),
        has_more: more,
        next_page_token: token,
    }
}

#[tokio::test]
async fn rapid_refresh_supersedes_and_reaps_prior_catalogue_without_overlap() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let settings = Arc::new(SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    ));
    fixture.provider.catalog_wait.store(true, Ordering::SeqCst);
    let action = settings.clone();
    let first = tokio::spawn(async move { action.refresh_voices().await });
    while fixture.provider.catalog_entered.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    let action = settings.clone();
    let second = tokio::spawn(async move { action.refresh_voices().await });
    while fixture.provider.catalog_entered.load(Ordering::SeqCst) < 2 {
        tokio::task::yield_now().await;
    }
    assert!(matches!(first.await.unwrap(), Err(TtsError::Cancelled)));
    fixture.provider.catalog_wait.store(false, Ordering::SeqCst);
    fixture.provider.catalog_release.notify_waiters();
    assert_eq!(second.await.unwrap().unwrap().voices.len(), 1);
    assert_eq!(fixture.provider.catalog_peak.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.provider.catalog_active.load(Ordering::SeqCst), 0);
    settings.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn catalogue_deduplicates_caps_and_stops_token_loops() {
    for limit in [20, 1000] {
        let fixture = SpeechFixture::ready();
        let dir = tempfile::tempdir().unwrap();
        let settings = SpeechSettings::new(
            dir.path().join("config.toml"),
            Arc::new(tokio::sync::Mutex::new(())),
            fixture.controller.clone(),
        );
        let count = if limit == 20 { 1 } else { 200 };
        for page in 0..20 {
            fixture
                .provider
                .pages
                .lock()
                .unwrap()
                .push_back(catalog_page(
                    page * count,
                    count,
                    true,
                    Some(format!("cursor_{page}")),
                ));
        }
        let mut status = settings.refresh_voices().await.unwrap();
        for _ in 1..20 {
            if !status.has_more {
                break;
            }
            status = settings.load_more_voices().await.unwrap();
        }
        assert!(status.limit_reached);
        assert!(!status.has_more);
        assert_eq!(status.voices.len(), limit);
        assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
        fixture.controller.shutdown().await.unwrap();
    }
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    fixture
        .provider
        .pages
        .lock()
        .unwrap()
        .push_back(catalog_page(0, 150, true, Some("same".into())));
    fixture
        .provider
        .pages
        .lock()
        .unwrap()
        .push_back(catalog_page(100, 100, true, Some("same".into())));
    assert_eq!(settings.refresh_voices().await.unwrap().voices.len(), 150);
    assert!(matches!(
        settings.load_more_voices().await,
        Err(TtsError::Limit)
    ));
    assert_eq!(settings.load_more_voices().await.unwrap().voices.len(), 200);
    fixture
        .provider
        .pages
        .lock()
        .unwrap()
        .push_back(catalog_page(0, 0, true, Some("empty".into())));
    assert!(matches!(
        settings.refresh_voices().await,
        Err(TtsError::Limit)
    ));
    fixture
        .provider
        .pages
        .lock()
        .unwrap()
        .push_back(catalog_page(0, 2, true, None));
    assert!(matches!(
        settings.refresh_voices().await,
        Err(TtsError::Limit)
    ));
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn completed_catalogue_establishes_missing_voice_but_partial_page_does_not() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    fixture
        .provider
        .pages
        .lock()
        .unwrap()
        .push_back(catalog_page(2, 1, true, Some("next".into())));
    fixture
        .provider
        .pages
        .lock()
        .unwrap()
        .push_back(catalog_page(3, 1, false, None));
    settings.refresh_voices().await.unwrap();
    assert!(fixture
        .controller
        .status()
        .await
        .unwrap()
        .setup_hint
        .is_none());
    settings.load_more_voices().await.unwrap();
    assert!(fixture
        .controller
        .status()
        .await
        .unwrap()
        .setup_hint
        .is_some());
    assert_eq!(
        fixture.controller.config().voice_id.as_deref(),
        Some("voice_1")
    );
    assert_eq!(
        fixture.controller.preview().await,
        Err(TtsError::Unavailable)
    );
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn settings_stop_does_not_invalidate_panel_reply_eligibility() {
    let fixture = SpeechFixture::ready();
    let id = MessageId::new();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    fixture.controller.owner_hidden("settings".into());
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id: id,
            text: "Still allowed".into(),
        }));
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_catalogue_and_selection_never_synthesize() {
    let fixture = SpeechFixture::ready();
    let dir = tempfile::tempdir().unwrap();
    let settings = SpeechSettings::new(
        dir.path().join("config.toml"),
        Arc::new(tokio::sync::Mutex::new(())),
        fixture.controller.clone(),
    );
    let catalog = settings.refresh_voices().await.unwrap();
    assert_eq!(catalog.voices.len(), 1);
    let choose = |voice_id: Option<&str>| {
        settings.set_preferences(TtsPreferences {
            enabled: false,
            voice_id: voice_id.map(Into::into),
        })
    };
    // Clearing the voice clears its name; choosing one keeps the catalogue's name
    // so settings can show it after a restart.
    choose(None).await.unwrap();
    assert_eq!(fixture.controller.config().voice_name, None);
    choose(Some("voice_1")).await.unwrap();
    let saved = fixture.controller.config();
    assert_eq!(saved.voice_id.as_deref(), Some("voice_1"));
    assert_eq!(saved.voice_name.as_deref(), Some("A voice"));
    assert!(
        settings.refresh_voices().await.is_ok(),
        "catalogue does not require output enabled"
    );
    assert_eq!(fixture.controller.preview().await, Err(TtsError::Busy));
    assert!(settings
        .set_preferences(TtsPreferences {
            enabled: false,
            voice_id: Some("not_in_catalogue".into())
        })
        .await
        .is_err());
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    settings.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
}

fn segment(id: MessageId, index: u32, text: &str, last: bool) -> hamnava_core::ReplySegment {
    hamnava_core::ReplySegment {
        message_id: id,
        index,
        text: text.into(),
        last,
        cue: None,
    }
}
impl SpeechFixture {
    fn start(&self) -> MessageId {
        let id = MessageId::new();
        self.controller.observe(ReplyLifecycle::Started {
            message_id: id,
            started_at: Instant::now(),
        });
        id
    }
    async fn wait_calls(&self, calls: usize) {
        tokio::time::timeout(Duration::from_secs(3), async {
            while self.provider.calls.load(Ordering::SeqCst) < calls {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    fn saw(&self, state: SpeechState) -> bool {
        self.events
            .lock()
            .unwrap()
            .iter()
            .any(|event| event.state == state)
    }
}
#[tokio::test]
async fn a_spoken_segments_cue_runs_when_its_audio_plays_and_an_unspoken_one_comes_back() {
    let fixture = SpeechFixture::ready();
    let id = fixture.start();
    let fired = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = fired.clone();
    let cue: super::Cue = Box::new(move || seen.store(true, Ordering::SeqCst));
    let unspoken = fixture
        .controller
        .observe_segment_cued(segment(id, 0, "Hello there. ", true), Some(cue));
    assert!(unspoken.is_none(), "speech took the cue");
    tokio::time::timeout(Duration::from_secs(3), async {
        while !fired.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    // A turn speech never bound hands its cue back for the reading-pace path.
    let stray: super::Cue = Box::new(|| {});
    assert!(fixture
        .controller
        .observe_segment_cued(segment(MessageId::new(), 0, "Hi. ", true), Some(stray))
        .is_some());
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn first_segment_starts_speech_before_completion() {
    let fixture = SpeechFixture::ready();
    let id = fixture.start();
    fixture
        .controller
        .observe_segment(segment(id, 0, "Hello there. ", false));
    fixture.wait_calls(1).await;
    fixture
        .controller
        .observe_segment(segment(id, 1, "Second.", true));
    fixture.wait_calls(2).await;
    // Completed for a streamed id must not enqueue a whole-reply job too.
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id: id,
            text: "Hello there. Second.".into(),
        }));
    fixture.wait_idle().await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        *fixture.provider.texts.lock().unwrap(),
        ["Hello there.", "Second."]
    );
    assert_eq!(fixture.finished_count(), 1);
    assert_eq!(fixture.maximum_active_outputs(), 1);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn segment_gap_fails_closed() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    let id = fixture.start();
    fixture
        .controller
        .observe_segment(segment(id, 0, "One. ", false));
    fixture.wait_calls(1).await;
    fixture
        .controller
        .observe_segment(segment(id, 2, "Three. ", false));
    fixture.wait_idle().await;
    assert!(fixture.saw(SpeechState::Cancelled));
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn idle_without_last_segment_stops_speech() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    let id = fixture.start();
    fixture
        .controller
        .observe_segment(segment(id, 0, "One. ", false));
    fixture.wait_calls(1).await;
    fixture.controller.observe(ReplyLifecycle::Idle);
    fixture.wait_idle().await;
    assert!(fixture.saw(SpeechState::Cancelled));
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn new_capture_drops_streaming_reply() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    let id = fixture.start();
    fixture
        .controller
        .observe_segment(segment(id, 0, "One. ", false));
    fixture.wait_calls(1).await;
    // The lease may be refused while output is live; invalidation happens either way.
    let lease = fixture.controller.before_capture();
    fixture.wait_idle().await;
    fixture
        .controller
        .observe_segment(segment(id, 1, "Two.", true));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    drop(lease);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn empty_streamed_reply_ends_quietly_without_audio_error() {
    let fixture = SpeechFixture::ready();
    let id = fixture.start();
    // An empty answer (or one that is only code) streams one empty `last` segment.
    fixture.controller.observe_segment(segment(id, 0, "", true));
    fixture.wait_idle().await;
    assert!(!fixture.saw(SpeechState::Error));
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn lagged_listener_fails_closed() {
    let fixture = SpeechFixture::ready();
    let (_replies, reply_rx) = tokio::sync::watch::channel(ReplyLifecycle::Idle);
    let (segments, segment_rx) = tokio::sync::broadcast::channel(1);
    let id = fixture.start();
    // Overflow capacity 1 before the listener reads anything: index 0 is lost.
    for index in 0..3 {
        let _ = segments.send(segment(id, index, "Word. ", false));
    }
    let listener = ReplyListener::new(reply_rx, segment_rx, fixture.controller.clone());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    listener.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn listener_speaks_segments_from_the_channel() {
    let fixture = SpeechFixture::ready();
    let (_replies, reply_rx) = tokio::sync::watch::channel(ReplyLifecycle::Idle);
    let (segments, segment_rx) = tokio::sync::broadcast::channel(8);
    let listener = ReplyListener::new(reply_rx, segment_rx, fixture.controller.clone());
    let id = fixture.start();
    segments.send(segment(id, 0, "Hello. ", true)).unwrap();
    fixture.wait_calls(1).await;
    listener.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn segment_racing_its_start_still_streams() {
    let fixture = SpeechFixture::ready();
    let (replies, reply_rx) = tokio::sync::watch::channel(ReplyLifecycle::Idle);
    let (segments, segment_rx) = tokio::sync::broadcast::channel(8);
    let listener = ReplyListener::new(reply_rx, segment_rx, fixture.controller.clone());
    let id = MessageId::new();
    // Both arrive before the listener wakes; the biased select sees the segment first.
    replies.send_replace(ReplyLifecycle::Started {
        message_id: id,
        started_at: Instant::now(),
    });
    segments.send(segment(id, 0, "Hello. ", true)).unwrap();
    fixture.wait_calls(1).await;
    listener.shutdown().await.unwrap();
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn reply_lifecycle_cancels_pending_visual_cues_without_a_new_segment() {
    for ending in ["abort", "new", "completed"] {
        let fixture = SpeechFixture::ready();
        fixture.visible.store(false, Ordering::SeqCst); // Return cues to the reading pacer.
        let shown = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = shown.clone();
        let pointer = Arc::new(crate::pointer::Pointer::new(Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        })));
        let (replies, reply_rx) = tokio::sync::watch::channel(ReplyLifecycle::Idle);
        let (segments, segment_rx) = tokio::sync::broadcast::channel(8);
        let listener = ReplyListener::with_pointer(
            reply_rx,
            segment_rx,
            fixture.controller.clone(),
            Some(pointer),
        );
        let id = MessageId::new();
        replies.send_replace(ReplyLifecycle::Started {
            message_id: id,
            started_at: Instant::now(),
        });
        for index in 0..2 {
            let mut part = segment(id, index, &"x".repeat(300), false);
            part.cue = Some(hamnava_core::PointCue {
                bounds: hamnava_platform::MonitorBounds {
                    x: 0,
                    y: 0,
                    width: 100,
                    height: 100,
                },
                shapes: Vec::new(),
            });
            segments.send(part).unwrap();
        }
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert_eq!(shown.load(Ordering::SeqCst), 1);
        replies.send_replace(match ending {
            "abort" => ReplyLifecycle::Idle,
            "new" => ReplyLifecycle::Started {
                message_id: MessageId::new(),
                started_at: Instant::now(),
            },
            _ => ReplyLifecycle::Completed(CompletedReply {
                message_id: id,
                text: "Complete".into(),
            }),
        });
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(
            shown.load(Ordering::SeqCst),
            if ending == "completed" { 2 } else { 1 },
            "{ending}"
        );
        listener.shutdown().await.unwrap();
        fixture.controller.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn long_reply_streaming_faster_than_speech_is_not_cut() {
    let fixture = SpeechFixture::ready();
    fixture.provider.stall.store(true, Ordering::SeqCst);
    let id = fixture.start();
    for index in 0..40 {
        fixture
            .controller
            .observe_segment(segment(id, index, "Word. ", false));
    }
    fixture.wait_calls(1).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!fixture.saw(SpeechState::Cancelled));
    fixture.controller.shutdown().await.unwrap();
}
#[tokio::test]
async fn unbound_segment_is_ignored() {
    let fixture = SpeechFixture::ready();
    fixture
        .controller
        .observe_segment(segment(MessageId::new(), 0, "Stray. ", false));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}

/// Synthesizes the first text as audio that never ends, and counts requests that answered.
#[derive(Default)]
struct SlowProvider {
    answered: AtomicUsize,
}
#[async_trait]
impl TtsProvider for SlowProvider {
    async fn voices(&self, _: Secret, _: Option<String>) -> Result<VoicePage, TtsError> {
        Err(TtsError::Unavailable)
    }
    async fn synthesize(
        &self,
        _: Secret,
        _: VoiceId,
        _: SpokenText,
    ) -> Result<PcmStream, TtsError> {
        // A response takes a while, so it only arrives if something keeps waiting for it.
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.answered.fetch_add(1, Ordering::SeqCst);
        Ok(Box::pin(futures_util::stream::pending()))
    }
}
#[tokio::test]
async fn the_next_segment_is_fetched_while_the_current_one_still_plays() {
    let fixture = SpeechFixture::ready();
    let provider = Arc::new(SlowProvider::default());
    let route = Arc::new(Route {
        deps: fixture.controller.deps.clone(),
        generation: 1,
        epoch: 0,
        cancel: PlaybackCancel::new(),
        label: "panel",
        key: Secret::new("test-key".into()),
        voice: VoiceId::parse("voice_1".into()).unwrap(),
        provider: provider.clone(),
    });
    let spoken = |text: &str| Spoken {
        text: SpokenText::from_reply(text.into()).unwrap().unwrap(),
        cue: None,
    };
    let (sender, segments) = mpsc::unbounded_channel();
    let mut audio = requests(route, vec![spoken("One.")], segments).try_flatten();
    let playing = tokio::spawn(async move { audio.next().await.is_some() });
    // The second sentence is only written once the first is already being heard.
    tokio::time::sleep(Duration::from_millis(80)).await;
    for text in ["Two.", "Three."] {
        assert!(sender.send(spoken(text)).is_ok());
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    // One ahead is ready; a third waits, so at most two requests are ever open.
    assert_eq!(provider.answered.load(Ordering::SeqCst), 2);
    playing.abort();
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_answer_too_long_for_one_request_is_still_spoken_whole() {
    let fixture = SpeechFixture::ready();
    let sentence = "Every word of a long answer should be heard by the listener. ";
    let answer = sentence.repeat(100);
    fixture.controller.say(answer.clone());
    fixture.wait_calls(1).await;
    fixture.wait_idle().await;
    let texts = fixture.provider.texts.lock().unwrap().clone();
    assert_eq!(texts.join(" "), answer.trim());
    assert!(texts.iter().all(|text| text.chars().count() <= 4000));
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

fn unconfigured() -> TtsConfig {
    TtsConfig {
        enabled: false,
        voice_id: None,
        voice_name: None,
        disclosure_acknowledged: false,
    }
}

impl SpeechFixture {
    fn last_event(&self) -> SpeechEvent {
        self.events.lock().unwrap().last().cloned().unwrap()
    }
}

#[tokio::test]
async fn credits_on_speaks_through_credits_without_key_or_disclosure() {
    let fixture = SpeechFixture::build(Arc::new(NullSecretStore::new()), unconfigured(), true);
    fixture.controller.set_credits(true);
    fixture.complete_turn("Hello from credits.".into()).await;
    assert_eq!(fixture.credits.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        *fixture.credits.voices.lock().unwrap(),
        vec![hamnava_audio::tts::CREDITS_VOICE_ID.to_owned()]
    );
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn credits_on_never_uses_the_own_provider_even_with_a_key() {
    let fixture = SpeechFixture::ready();
    fixture.controller.set_credits(true);
    fixture.complete_turn("Hello again.".into()).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.credits.calls.load(Ordering::SeqCst), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn turning_credits_off_mid_speech_cancels_and_restores_own_setup() {
    let fixture = SpeechFixture::ready();
    fixture.controller.set_credits(true);
    fixture.credits.stall.store(true, Ordering::SeqCst);
    let message_id = MessageId::new();
    fixture.controller.observe(ReplyLifecycle::Started {
        message_id,
        started_at: Instant::now(),
    });
    fixture
        .controller
        .observe(ReplyLifecycle::Completed(CompletedReply {
            message_id,
            text: "A long credits reply.".into(),
        }));
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.credits.calls.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    fixture.controller.set_credits(false);
    fixture.wait_idle().await;
    assert_eq!(fixture.last_event().state, SpeechState::Cancelled);

    fixture.complete_turn("Back on my own key.".into()).await;
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        *fixture.provider.voices.lock().unwrap(),
        vec!["voice_1".to_owned()]
    );
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn credits_signed_out_surfaces_error_without_fallback() {
    let fixture = SpeechFixture::ready();
    fixture.controller.set_credits(true);
    *fixture.credits.next.lock().unwrap() = Some(TtsError::CreditsSignedOut);
    fixture.complete_turn("Signed out reply.".into()).await;
    let event = fixture.last_event();
    assert_eq!(event.state, SpeechState::Error);
    assert_eq!(event.code.as_deref(), Some("credits_signed_out"));
    assert_eq!(fixture.provider.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn status_reports_credits_and_no_setup_hint() {
    let fixture = SpeechFixture::build(Arc::new(NullSecretStore::new()), unconfigured(), true);
    assert!(!fixture.controller.status().await.unwrap().credits);
    fixture.controller.set_credits(true);
    let status = fixture.controller.status().await.unwrap();
    assert!(status.credits);
    assert_eq!(status.setup_hint, None);
    assert_eq!(fixture.controller.config(), unconfigured());
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn set_credits_without_a_credits_provider_is_a_no_op() {
    let fixture = SpeechFixture::build(Arc::new(NullSecretStore::new()), unconfigured(), false);
    fixture.controller.set_credits(true);
    assert!(!fixture.controller.status().await.unwrap().credits);
    fixture.complete_turn("Nothing to say.".into()).await;
    assert_eq!(fixture.credits.calls.load(Ordering::SeqCst), 0);
    fixture.controller.shutdown().await.unwrap();
}

#[path = "socket_tests.rs"]
mod socket_tests;
