//! Native-only speech authorization and recoverable operation ownership.
mod credits_auth;
mod interlock;
mod settings;
mod socket;
pub use credits_auth::{AccountCreditsAuth, AccountSearchAuth};
pub use interlock::{AudioInterlock, MicLease};
pub(crate) use settings::update_config;
pub use settings::{CatalogStatus, SpeechSettings, TtsPreferences};

use futures_util::{stream, Stream, StreamExt as _, TryStreamExt as _};
use hamnava_audio::{
    output::{play_stream, OutputFactory, PlaybackCancel},
    tts::{PcmStream, SpeechSocket, SpokenText, TtsProvider, VoiceId},
    AudioError, TtsConfig, TtsError,
};
use hamnava_core::{MessageId, ReplyLifecycle, ReplySegment};
use hamnava_secrets::{Secret, SecretKey, SecretStore};
use serde::Serialize;
use std::{
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
use tracing::instrument::WithSubscriber;

/// Main-thread native metadata mirrored for nonblocking worker admission.
/// Background Tauri property getters synchronously wait for the UI loop and
/// can deadlock when that loop is joining shutdown; workers only read these bits.
#[derive(Default)]
pub(crate) struct NativeVisibility {
    panel: AtomicBool,
    settings: AtomicBool,
}
impl NativeVisibility {
    #[allow(clippy::needless_pass_by_value)] // Native boundaries use owned labels, matching admission callbacks.
    pub(crate) fn observe(&self, label: String, visible: bool, minimized: bool) {
        if let Some(slot) = self.slot(&label) {
            slot.store(visible && !minimized, Ordering::Release);
        }
    }
    #[allow(clippy::needless_pass_by_value)] // Same owned-label boundary as the injected visibility callback.
    pub(crate) fn visible(&self, label: String) -> bool {
        self.slot(&label)
            .is_some_and(|slot| slot.load(Ordering::Acquire))
    }
    fn slot(&self, label: &str) -> Option<&AtomicBool> {
        match label {
            "panel" => Some(&self.panel),
            "settings" => Some(&self.settings),
            _ => None,
        }
    }
}

/// Schedules native metadata collection on the UI loop; never blocks a speech worker.
pub(crate) fn publish_window_visibility(window: tauri::WebviewWindow) {
    use tauri::Manager;
    let dispatcher = window.clone();
    let app = window.app_handle().clone();
    let visibility = app.state::<Arc<NativeVisibility>>().inner().clone();
    let fallback = visibility.clone();
    let label = window.label().to_owned();
    let fallback_label = label.clone();
    if dispatcher
        .run_on_main_thread(move || {
            let visible = window.is_visible().unwrap_or(false);
            let minimized = window.is_minimized().unwrap_or(true);
            visibility.observe(label.clone(), visible, minimized);
            if !visible || minimized {
                app.state::<Arc<SpeechController>>().owner_hidden(label);
            }
        })
        .is_err()
    {
        fallback.observe(fallback_label, false, false);
    }
}

/// The sole native owner of an operation; never supplied by a webview.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SpeechOwner {
    /// An authoritative assistant answer, shown only in the panel.
    Reply {
        /// The core-owned completed answer identity.
        #[serde(rename = "messageId")]
        message_id: MessageId,
    },
    /// Fixed backend text requested explicitly from Settings.
    Preview,
}
impl SpeechOwner {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Reply { .. } => "panel",
            Self::Preview => "settings",
        }
    }
}
/// Metadata state independent of the text-chat finite-state machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechState {
    /// No active work.
    Idle,
    /// Authorized preparation is in progress.
    Preparing,
    /// Valid samples have actually started playing.
    Speaking,
    /// Output drained successfully.
    Finished,
    /// The owner invalidated the operation.
    Cancelled,
    /// Curated failure; text chat remains usable.
    Error,
}
/// Owner-targeted metadata; contains no credentials, reply text or audio.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechEvent {
    /// Monotonic process-local operation identity.
    pub generation: u64,
    /// Native window/answer ownership.
    pub owner: SpeechOwner,
    /// Current or terminal state.
    pub state: SpeechState,
    /// Stable curated failure code.
    pub code: Option<String>,
    /// Fixed curated failure copy.
    pub message: Option<String>,
}
/// Settings readiness and optional active owner metadata, never secret read-back.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechStatus {
    /// Authoritative independent persisted preferences.
    pub config: TtsConfig,
    /// A nonempty key exists in the secret service.
    pub key_present: bool,
    /// The secret service answered the metadata check.
    pub keystore_available: bool,
    /// Only one locally active operation can exist.
    pub active: Option<SpeechEvent>,
    /// Quiet repair guidance for unconfigured output.
    pub setup_hint: Option<String>,
    /// Replies are spoken on starter credits, not the user's own setup.
    pub credits: bool,
}
#[derive(Clone)]
struct Active {
    event: SpeechEvent,
    cancel: PlaybackCancel,
}
// Lifecycle, persistence, account repair and voice readiness are independent gates.
#[allow(clippy::struct_excessive_bools)]
struct Policy {
    config: TtsConfig,
    epoch: u64,
    /// Changes only with the key, voice, consent or route, never with a new prompt.
    setup: u64,
    generation: u64,
    blocked: bool,
    closed: bool,
    invalidated: Instant,
    binding: Option<(MessageId, u64)>,
    consumed: Option<MessageId>,
    last_started: Option<Instant>,
    voice_missing: bool,
    key_repair_required: bool,
    /// Starter credits are on and a credits provider exists.
    credits: bool,
    active: Option<Active>,
    streaming: Option<Streaming>,
    /// Prepared for a reply that has not started speaking; carries no authority to speak.
    ready: Option<socket::Ready>,
}
impl Policy {
    /// Credits speak every reply; otherwise the user's preference decides.
    const fn speaking_enabled(&self) -> bool {
        self.credits || self.config.enabled
    }
    /// The voice to prepare for, if a reply could be spoken on the user's own key now.
    fn may_prepare(&self) -> Result<VoiceId, TtsError> {
        Dependencies::authorized(self, self.epoch)?;
        if self.credits || !self.config.enabled {
            return Err(TtsError::Busy);
        }
        self.voice()
    }
    /// Under credits the server holds the voice; the user's choice is untouched.
    fn voice(&self) -> Result<VoiceId, TtsError> {
        if self.credits {
            return VoiceId::parse(hamnava_audio::tts::CREDITS_VOICE_ID.into());
        }
        if self.voice_missing {
            return Err(TtsError::Unavailable);
        }
        VoiceId::parse(self.config.voice_id.clone().ok_or(TtsError::InvalidVoice)?)
    }
}
/// Runs once, when its segment's audio starts playing.
pub(crate) type Cue = Box<dyn FnOnce() + Send>;

/// One segment's text and the cue to run as it starts playing.
struct Spoken {
    text: SpokenText,
    cue: Option<Cue>,
}

/// What one speech job synthesizes.
enum SpeechSource {
    /// A completed reply or the Settings preview.
    Whole(SpokenText),
    /// A completed reply longer than one request may carry, in order.
    Parts(Vec<SpokenText>),
    /// Segments of one streaming reply, closed after its `last` segment.
    Segments(mpsc::UnboundedReceiver<Spoken>),
}
/// The open segment feed of the reply currently being spoken.
struct Streaming {
    message_id: MessageId,
    next: u32,
    sender: mpsc::UnboundedSender<Spoken>,
}
struct Dependencies {
    policy: Mutex<Policy>,
    secrets: Arc<dyn SecretStore>,
    provider: Arc<dyn TtsProvider>,
    credits_provider: Option<Arc<dyn TtsProvider>>,
    output: Arc<dyn OutputFactory>,
    interlock: Arc<AudioInterlock>,
    visibility: Arc<dyn Fn(String) -> bool + Send + Sync>,
    emit: Arc<dyn Fn(SpeechEvent) + Send + Sync>,
    stop: PlaybackCancel,
    blocking: BlockingJobs,
    retained_output: Mutex<Option<(PlaybackCancel, interlock::OutputPermit)>>,
    key_read: Arc<tokio::sync::Mutex<()>>,
    runtime: tokio::runtime::Handle,
}
impl Dependencies {
    fn policy(&self) -> MutexGuard<'_, Policy> {
        self.policy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    const fn authorized(policy: &Policy, epoch: u64) -> Result<(), TtsError> {
        if policy.closed || policy.blocked || policy.epoch != epoch {
            return Err(TtsError::Cancelled);
        }
        if !policy.credits && !policy.config.disclosure_acknowledged {
            return Err(TtsError::DisclosureRequired);
        }
        Ok(())
    }
    /// The provider for one job, fixed when the job starts.
    fn provider_for(&self, credits: bool) -> Arc<dyn TtsProvider> {
        match (&self.credits_provider, credits) {
            (Some(provider), true) => provider.clone(),
            _ => self.provider.clone(),
        }
    }
    /// The user's key, or an empty placeholder when credits authenticate instead.
    async fn key_for(&self, credits: bool) -> Result<Secret, TtsError> {
        if credits {
            Ok(Secret::new(String::new()))
        } else {
            self.key().await
        }
    }
    // Poll admission and provider work under the same short lock as revocation. A revoked
    // operation never polls the transport again, even if it yielded during preparation.
    async fn authorized_future<T>(
        &self,
        epoch: u64,
        cancel: &PlaybackCancel,
        owner: Option<&str>,
        future: impl Future<Output = Result<T, TtsError>>,
    ) -> Result<T, TtsError> {
        tokio::pin!(future);
        std::future::poll_fn(|context| {
            let visible = owner.map_or(true, |label| (self.visibility)(label.into()));
            let policy = self.policy();
            if cancel.is_cancelled() || !visible {
                return std::task::Poll::Ready(Err(TtsError::Cancelled));
            }
            if let Err(error) = Self::authorized(&policy, epoch) {
                return std::task::Poll::Ready(Err(error));
            }
            future.as_mut().poll(context)
        })
        .await
    }
    /// Polls connection setup only while the setup it was started for may still speak.
    async fn setup_future<T>(
        &self,
        setup: u64,
        future: impl Future<Output = Result<T, TtsError>>,
    ) -> Result<T, TtsError> {
        tokio::pin!(future);
        std::future::poll_fn(|context| {
            let policy = self.policy();
            if policy.setup != setup || policy.may_prepare().is_err() {
                return std::task::Poll::Ready(Err(TtsError::Cancelled));
            }
            let polled = future.as_mut().poll(context);
            drop(policy); // Held through the poll, so no change lands in between.
            polled
        })
        .await
    }
    /// Takes what was prepared early, or prepares it now for a reply nothing announced.
    async fn claim_ready(self: &Arc<Self>, epoch: u64) -> Option<socket::Prepared> {
        let ready = {
            let mut policy = self.policy();
            if policy.epoch != epoch {
                return None;
            }
            policy
                .ready
                .take()
                .filter(|ready| ready.usable(&policy))
                .or_else(|| socket::Ready::start(self, &policy))?
        };
        ready.claim().await
    }
    /// The key, and for a streamed reply on the user's own key a socket if one can be had.
    async fn connect(
        self: &Arc<Self>,
        epoch: u64,
        credits: bool,
        streamed: bool,
    ) -> Result<(Secret, Option<Box<dyn SpeechSocket>>), TtsError> {
        if streamed && !credits {
            if let Some(prepared) = self.claim_ready(epoch).await {
                return Ok((prepared.key, prepared.socket));
            }
        }
        Ok((self.key_for(credits).await?, None))
    }
    async fn key(&self) -> Result<Secret, TtsError> {
        let secrets = self.secrets.clone();
        let gate = self.key_read.clone().lock_owned().await;
        self.blocking
            .run(move || {
                let _gate = gate;
                if !secrets.is_available() {
                    return Err(TtsError::KeystoreUnavailable);
                }
                secrets
                    .get(SecretKey::ElevenLabsApiKey)
                    .map_err(|_| TtsError::KeystoreUnavailable)?
                    .filter(|secret| !secret.expose().trim().is_empty())
                    .ok_or(TtsError::MissingKey)
            })
            .await?
    }
    fn state(&self, generation: u64, state: SpeechState, error: Option<TtsError>) {
        let event = {
            let mut policy = self.policy();
            let Some(active) = policy
                .active
                .as_mut()
                .filter(|active| active.event.generation == generation)
            else {
                return;
            };
            let mut event = active.event.clone();
            event.state = state;
            event.code = error.map(|error| error.code().into());
            event.message = error.map(|error| error.to_string());
            if matches!(state, SpeechState::Preparing | SpeechState::Speaking) {
                active.event = event.clone();
            } else {
                policy.active = None;
            }
            event
        };
        (self.emit)(event);
    }
}
// A cancelled async admission may outlive an uninterruptible OS keystore call. Keep its
// blocking handle owned; the oneshot drops any late Secret rather than exposing it.
#[derive(Default)]
struct BlockingJobs(Mutex<Vec<JoinHandle<()>>>);
impl BlockingJobs {
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, TtsError> {
        let _ = self.reap(false).await;
        let (sender, receiver) = oneshot::channel();
        let handle = tokio::task::spawn_blocking(move || {
            let _ = sender.send(work());
        });
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(handle);
        receiver.await.map_err(|_| TtsError::Worker)
    }
    async fn reap(&self, all: bool) -> Result<(), TtsError> {
        let handles = {
            let mut registry = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut handles = Vec::new();
            let mut pending = Vec::new();
            for handle in registry.drain(..) {
                if all || handle.is_finished() {
                    handles.push(handle);
                } else {
                    pending.push(handle);
                }
            }
            *registry = pending;
            handles
        };
        let mut result = Ok(());
        for mut handle in handles {
            match tokio::time::timeout(Duration::from_secs(1), &mut handle).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => result = Err(TtsError::Worker),
                Err(_) => {
                    self.0
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(handle);
                    result = Err(TtsError::Worker);
                }
            }
        }
        result
    }
}
struct Admission(Mutex<Option<oneshot::Sender<Result<u64, TtsError>>>>);
fn answer(admission: Option<&Arc<Admission>>, result: Result<u64, TtsError>) {
    if let Some(admission) = admission {
        let sender = admission
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(sender) = sender {
            let _ = sender.send(result);
        }
    }
}
struct Job {
    generation: u64,
    epoch: u64,
    owner: SpeechOwner,
    source: SpeechSource,
    // Owner revocation is independent of native feed retirement. Closing/dropping an output
    // lease cancels its feed even on success or provider failure, not the owner's operation.
    cancel: PlaybackCancel,
    output_cancel: PlaybackCancel,
    admitted: Option<Arc<Admission>>,
}
/// One owned supervisor controlling native synthesis, authorization and cleanup.
pub struct SpeechController {
    deps: Arc<Dependencies>,
    jobs: mpsc::Sender<Job>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
}
impl SpeechController {
    /// Constructs the supervisor inside the caller's Tokio runtime; opens no hardware.
    /// # Panics
    /// Panics if called outside a Tokio runtime; desktop setup explicitly enters its runtime.
    #[must_use]
    // Each argument is an injected seam the speech tests replace independently.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: TtsConfig,
        secrets: Arc<dyn SecretStore>,
        provider: Arc<dyn TtsProvider>,
        credits_provider: Option<Arc<dyn TtsProvider>>,
        output: Arc<dyn OutputFactory>,
        interlock: Arc<AudioInterlock>,
        visibility: Arc<dyn Fn(String) -> bool + Send + Sync>,
        emit: Arc<dyn Fn(SpeechEvent) + Send + Sync>,
    ) -> Self {
        let deps = Arc::new(Dependencies {
            policy: Mutex::new(Policy {
                config,
                epoch: 0,
                setup: 0,
                generation: 0,
                blocked: false,
                closed: false,
                invalidated: Instant::now(),
                binding: None,
                consumed: None,
                last_started: None,
                voice_missing: false,
                key_repair_required: false,
                credits: false,
                active: None,
                streaming: None,
                ready: None,
            }),
            secrets,
            provider,
            credits_provider,
            output,
            interlock,
            visibility,
            emit,
            stop: PlaybackCancel::new(),
            blocking: BlockingJobs::default(),
            retained_output: Mutex::new(None),
            key_read: Arc::new(tokio::sync::Mutex::new(())),
            runtime: tokio::runtime::Handle::current(),
        });
        let (jobs, receiver) = mpsc::channel(1);
        let supervisor = tokio::spawn(supervise(deps.clone(), receiver).with_current_subscriber());
        Self {
            deps,
            jobs,
            supervisor: Mutex::new(Some(supervisor)),
        }
    }
    /// Switches replies to starter credits (or back) and cancels speech in flight.
    ///
    /// A no-op when this build has no credits provider. The user's own
    /// preferences, key and disclosure state are never modified.
    pub fn set_credits(&self, on: bool) {
        let on = on && self.deps.credits_provider.is_some();
        let mut policy = self.deps.policy();
        if policy.credits != on {
            policy.credits = on;
            Self::change_setup(&mut policy);
        }
        drop(policy);
    }
    /// Reads authoritative preferences without network or keystore work.
    #[must_use]
    pub fn config(&self) -> TtsConfig {
        self.deps.policy().config.clone()
    }
    fn invalidate(&self) -> u64 {
        Self::invalidate_policy(&mut self.deps.policy())
    }
    /// Invalidates speech and whatever was prepared under the old key, voice or consent.
    fn change_setup(policy: &mut Policy) -> u64 {
        policy.setup = policy.setup.wrapping_add(1);
        policy.ready = None;
        Self::invalidate_policy(policy)
    }
    fn invalidate_policy(policy: &mut Policy) -> u64 {
        if let Some(epoch) = policy.epoch.checked_add(1) {
            policy.epoch = epoch;
        } else {
            policy.closed = true;
        }
        policy.invalidated = Instant::now();
        policy.binding = None;
        policy.streaming = None;
        if let Some(active) = &policy.active {
            active.cancel.cancel();
        }
        policy.epoch
    }
    /// Reads the key and opens the speech socket for a reply that is likely coming.
    ///
    /// Sends no text and leaves the output device alone: this is called while the
    /// microphone records, and capture and output are exclusive. A no-op unless replies are
    /// spoken on the user's own key. Everything is released if no reply claims it in time.
    pub fn reply_coming(&self) {
        let mut policy = self.deps.policy();
        // Replacing an older preparation restarts its time limit.
        policy.ready = None;
        policy.ready = socket::Ready::start(&self.deps, &policy);
    }
    /// Observes native starts/completions; missing or invalidated starts fail closed.
    pub fn observe(&self, lifecycle: ReplyLifecycle) {
        match lifecycle {
            ReplyLifecycle::Idle => self.stop_owner("panel".into()),
            ReplyLifecycle::Started {
                message_id,
                started_at,
            } => {
                // Native callbacks never run under the policy lock.
                let visible = (self.deps.visibility)("panel".into());
                let mut policy = self.deps.policy();
                if !policy.closed
                    && started_at > policy.invalidated
                    && policy.consumed != Some(message_id)
                    && policy
                        .last_started
                        .map_or(true, |latest| started_at > latest)
                {
                    policy.last_started = Some(started_at);
                    policy.binding = Some((message_id, policy.epoch));
                    // Typed prompts are not announced; the model's own delay is the head start.
                    if visible && !policy.ready.as_ref().is_some_and(|r| r.usable(&policy)) {
                        policy.ready = None;
                        policy.ready = socket::Ready::start(&self.deps, &policy);
                    }
                }
            }
            ReplyLifecycle::Completed(reply) => {
                let eligible = {
                    let mut policy = self.deps.policy();
                    if policy.consumed == Some(reply.message_id) {
                        return;
                    }
                    policy.consumed = Some(reply.message_id);
                    let eligible = policy.binding == Some((reply.message_id, policy.epoch));
                    policy.binding = None;
                    if eligible {
                        policy.ready = None; // Never streamed, so nothing will claim it.
                    }
                    eligible
                };
                if !eligible {
                    return;
                }
                let owner = SpeechOwner::Reply {
                    message_id: reply.message_id,
                };
                match SpokenText::from_reply(reply.into_text()) {
                    Ok(Some(text)) => {
                        let _ = self.enqueue(owner, SpeechSource::Whole(text), None);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let mut policy = self.deps.policy();
                        policy.generation = policy.generation.saturating_add(1);
                        let generation = policy.generation;
                        drop(policy);
                        (self.deps.emit)(SpeechEvent {
                            generation,
                            owner,
                            state: SpeechState::Error,
                            code: Some(error.code().into()),
                            message: Some(error.to_string()),
                        });
                    }
                }
            }
        }
    }
    fn enqueue(
        &self,
        owner: SpeechOwner,
        source: SpeechSource,
        admitted: Option<oneshot::Sender<Result<u64, TtsError>>>,
    ) -> Result<u64, TtsError> {
        let visible = (self.deps.visibility)(owner.label().into());
        let mut policy = self.deps.policy();
        Dependencies::authorized(&policy, policy.epoch)?;
        if !policy.speaking_enabled() || self.deps.interlock.capture_busy() || !visible {
            return Err(TtsError::Busy);
        }
        policy.voice()?;
        if owner == SpeechOwner::Preview && policy.active.is_some() {
            return Err(TtsError::Busy);
        }
        if let Some(active) = &policy.active {
            active.cancel.cancel();
        }
        policy.generation = policy.generation.checked_add(1).ok_or(TtsError::Limit)?;
        let generation = policy.generation;
        let cancel = PlaybackCancel::new();
        let event = SpeechEvent {
            generation,
            owner: owner.clone(),
            state: SpeechState::Preparing,
            code: None,
            message: None,
        };
        let job = Job {
            generation,
            epoch: policy.epoch,
            owner,
            source,
            cancel: cancel.clone(),
            output_cancel: PlaybackCancel::new(),
            admitted: admitted.map(|sender| Arc::new(Admission(Mutex::new(Some(sender))))),
        };
        if self.jobs.try_send(job).is_err() {
            return Err(TtsError::Busy);
        }
        policy.active = Some(Active {
            event: event.clone(),
            cancel,
        });
        drop(policy);
        (self.deps.emit)(event);
        Ok(generation)
    }
    /// Feeds one streaming reply segment; unbound segments are ignored, gaps fail closed.
    pub fn observe_segment(&self, segment: ReplySegment) {
        drop(self.observe_segment_cued(segment, None));
    }

    /// Like [`Self::observe_segment`], with a cue to run as the segment starts
    /// playing. Returns the cue when this segment won't be spoken.
    pub(crate) fn observe_segment_cued(
        &self,
        mut segment: ReplySegment,
        cue: Option<Cue>,
    ) -> Option<Cue> {
        let (message_id, index, last) = (segment.message_id, segment.index, segment.last);
        // `take` leaves an empty string for the segment's own zeroizing drop.
        let spoken = SpokenText::from_reply(std::mem::take(&mut segment.text));
        if index == 0 && !self.open_streaming(message_id) {
            return cue;
        }
        let mut policy = self.deps.policy();
        let Some(streaming) = policy.streaming.as_mut() else {
            return cue;
        };
        if streaming.message_id != message_id {
            return cue; // A stray segment from an older turn.
        }
        if streaming.next != index {
            drop(policy);
            self.drop_streaming(); // A gap: never skip words.
            return cue;
        }
        streaming.next = streaming.next.saturating_add(1);
        let (sent, unspoken) = match spoken {
            Ok(Some(text)) => (streaming.sender.send(Spoken { text, cue }).is_ok(), None),
            Ok(None) => (true, cue), // e.g. a code-only segment
            Err(_) => (false, cue),
        };
        if !sent {
            drop(policy);
            self.drop_streaming();
            return unspoken;
        }
        if last {
            // Dropping the sender ends the PCM stream normally.
            policy.streaming = None;
        }
        unspoken
    }
    /// Binds the first segment of the bound reply to a new streaming job.
    fn open_streaming(&self, message_id: MessageId) -> bool {
        let receiver = {
            let mut policy = self.deps.policy();
            if policy.binding != Some((message_id, policy.epoch)) {
                return false;
            }
            policy.binding = None;
            // Completed for this id is now a no-op.
            policy.consumed = Some(message_id);
            let (sender, receiver) = mpsc::unbounded_channel();
            policy.streaming = Some(Streaming {
                message_id,
                next: 0,
                sender,
            });
            receiver
        };
        let owner = SpeechOwner::Reply { message_id };
        if self
            .enqueue(owner, SpeechSource::Segments(receiver), None)
            .is_err()
        {
            self.deps.policy().streaming = None;
            return false;
        }
        true
    }
    /// Stops the streaming reply after the listener lost segments.
    pub fn segments_lost(&self) {
        self.drop_streaming();
    }
    fn drop_streaming(&self) {
        let mut policy = self.deps.policy();
        if policy.streaming.take().is_some() {
            if let Some(active) = &policy.active {
                active.cancel.cancel();
            }
        }
    }
    /// Stops output before any prompt validation, disclosure or dispatch.
    pub fn new_prompt_attempt(&self) {
        self.invalidate();
    }
    /// Stops only the invoking owner's operation; Settings never invalidates panel eligibility.
    // Owned label is the explicit public/IPC contract; comparison borrows it internally.
    #[allow(clippy::needless_pass_by_value)]
    pub fn stop_owner(&self, owner_label: String) {
        if owner_label == "panel" {
            let mut policy = self.deps.policy();
            policy.binding = None;
            policy.streaming = None;
            policy.invalidated = Instant::now();
        }
        let policy = self.deps.policy();
        if let Some(active) = policy
            .active
            .as_ref()
            .filter(|active| active.event.owner.label() == owner_label)
        {
            active.cancel.cancel();
        }
    }
    /// Invalidates hidden owner output without retaining anything for replay.
    pub fn owner_hidden(&self, owner_label: String) {
        if owner_label == "panel" {
            self.deps.policy().ready = None;
        }
        self.stop_owner(owner_label);
    }
    /// Invalidates old reply eligibility, then waits for cleanup before microphone admission.
    /// # Errors
    /// Returns `OutputStopping` if capture cannot safely acquire exclusivity.
    pub fn before_capture(&self) -> Result<MicLease, AudioError> {
        self.invalidate();
        self.deps.interlock.clone().before_capture()
    }
    /// Speaks one line of agent narration, replacing whatever is playing.
    /// Skipped quietly when output is off, busy or not set up.
    pub fn say(&self, text: String) {
        let Ok(mut parts) = SpokenText::parts_from_reply(text) else {
            return;
        };
        let source = match parts.len() {
            0 => return,
            1 => SpeechSource::Whole(parts.remove(0)),
            _ => SpeechSource::Parts(parts),
        };
        let owner = SpeechOwner::Reply {
            message_id: MessageId::new(),
        };
        let _ = self.enqueue(owner, source, None);
    }
    /// Requests the fixed preview phrase once; simultaneous previews return Busy.
    /// # Errors
    /// Returns curated setup, device or admission failures.
    pub async fn preview(&self) -> Result<u64, TtsError> {
        let (sender, receiver) = oneshot::channel();
        self.enqueue(
            SpeechOwner::Preview,
            SpeechSource::Whole(SpokenText::preview()),
            Some(sender),
        )?;
        receiver.await.map_err(|_| TtsError::Worker)?
    }
    /// Reads secret-presence metadata only; never starts speech/catalogue work.
    /// # Errors
    /// Returns Worker only if metadata infrastructure fails unexpectedly.
    pub async fn status(&self) -> Result<SpeechStatus, TtsError> {
        let key = tokio::time::timeout(Duration::from_secs(1), self.deps.key())
            .await
            .unwrap_or(Err(TtsError::KeystoreUnavailable));
        let key_present = key.is_ok();
        let keystore_available = !matches!(key, Err(TtsError::KeystoreUnavailable));
        drop(key);
        let policy = self.deps.policy();
        let setup_hint = if policy.credits {
            None
        } else if !keystore_available {
            Some(TtsError::KeystoreUnavailable.to_string())
        } else if !key_present {
            Some(TtsError::MissingKey.to_string())
        } else if policy.key_repair_required {
            Some("Save or delete the ElevenLabs key again in Settings.".into())
        } else if !policy.config.disclosure_acknowledged {
            Some(TtsError::DisclosureRequired.to_string())
        } else if policy.config.voice_id.is_none() {
            Some(TtsError::InvalidVoice.to_string())
        } else if policy.voice_missing {
            Some(TtsError::Unavailable.to_string())
        } else {
            None
        };
        Ok(SpeechStatus {
            config: policy.config.clone(),
            key_present,
            keystore_available,
            active: policy.active.as_ref().map(|active| active.event.clone()),
            setup_hint,
            credits: policy.credits,
        })
    }
    /// Cancels and joins owned speech/output work; blocked keystore handles stay owned on failure.
    /// # Errors
    /// Returns curated worker/device cleanup failures.
    pub async fn shutdown(&self) -> Result<(), TtsError> {
        self.invalidate();
        let ready = {
            let mut policy = self.deps.policy();
            policy.closed = true;
            policy.ready.take()
        };
        if let Some(ready) = ready {
            ready.release().await;
        }
        self.deps.stop.cancel();
        let task = self
            .supervisor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            task.await.map_err(|_| TtsError::Worker)?;
        }
        let output = self.deps.output.shutdown().await;
        if output.is_ok() {
            self.deps
                .retained_output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
        let blocking = self.deps.blocking.reap(true).await;
        output.and(blocking)
    }
}
impl Drop for SpeechController {
    fn drop(&mut self) {
        self.deps.stop.cancel();
        let mut policy = self.deps.policy();
        policy.ready = None;
        if let Some(active) = &policy.active {
            active.cancel.cancel();
        }
    }
}

async fn operation(deps: Arc<Dependencies>, job: Job) -> Result<(), TtsError> {
    let preparation = async {
        tracing::info!(
            generation = job.generation,
            stage = "key_read",
            "speech progress"
        );
        let credits = deps.policy().credits;
        let streamed = matches!(job.source, SpeechSource::Segments(_));
        let (key, socket) = deps.connect(job.epoch, credits, streamed).await?;
        let visible = (deps.visibility)(job.owner.label().into());
        let voice = {
            let policy = deps.policy();
            Dependencies::authorized(&policy, job.epoch)?;
            // set_credits bumps the epoch, so a matching epoch also pins the route.
            if job.cancel.is_cancelled() || !policy.speaking_enabled() || !visible {
                return Err(TtsError::Cancelled);
            }
            policy.voice()?
        };
        tracing::info!(
            generation = job.generation,
            stage = "output_prepare",
            "speech progress"
        );
        let output = deps.output.prepare(job.output_cancel.clone()).await?;
        tracing::info!(
            generation = job.generation,
            stage = "output_ready",
            "speech progress"
        );
        let visible = (deps.visibility)(job.owner.label().into());
        {
            let policy = deps.policy();
            Dependencies::authorized(&policy, job.epoch)?;
            if job.cancel.is_cancelled() || deps.interlock.capture_busy() || !visible {
                return Err(TtsError::Cancelled);
            }
        }
        Ok((key, socket, voice, output, deps.provider_for(credits)))
    }
    .await;
    let (key, socket, voice, output, provider) = match preparation {
        Ok(prepared) => prepared,
        Err(error) => {
            answer(job.admitted.as_ref(), Err(error));
            return Err(error);
        }
    };
    answer(job.admitted.as_ref(), Ok(job.generation));
    tracing::info!(
        generation = job.generation,
        stage = "request_start",
        "speech progress"
    );
    let (stream, relay): (PcmStream, Beside) = match job.source {
        SpeechSource::Whole(text) => {
            let stream = deps
                .authorized_future(
                    job.epoch,
                    &job.cancel,
                    Some(job.owner.label()),
                    provider.synthesize(key, voice, text),
                )
                .await?;
            (stream, Box::pin(async {}))
        }
        source => {
            let route = Arc::new(Route {
                deps: deps.clone(),
                generation: job.generation,
                epoch: job.epoch,
                cancel: job.cancel.clone(),
                label: job.owner.label(),
                key,
                voice,
                provider,
            });
            match speak_in_order(route, socket, source).await? {
                Some(speech) => speech,
                None => return Ok(()),
            }
        }
    };
    let generation = job.generation;
    tracing::info!(generation, stage = "response_received", "speech progress");
    let callback = deps.clone();
    let playing = play_stream(
        stream,
        output,
        job.output_cancel,
        Arc::new(move || {
            tracing::info!(generation, stage = "playback_started", "speech progress");
            callback.state(generation, SpeechState::Speaking, None);
        }),
    );
    // The socket is served beside playback, so text goes out while earlier audio plays.
    // It ends with playback: nothing is sent for a reply that stopped being heard.
    tokio::select! { biased;
        result = playing => result,
        () = async { relay.await; std::future::pending().await } => Err(TtsError::Worker),
    }
}

/// The pinned authority, identity and provider one streamed reply speaks with.
struct Route {
    deps: Arc<Dependencies>,
    generation: u64,
    epoch: u64,
    cancel: PlaybackCancel,
    label: &'static str,
    key: Secret,
    voice: VoiceId,
    provider: Arc<dyn TtsProvider>,
}
impl Route {
    async fn authorized<T>(
        &self,
        future: impl Future<Output = Result<T, TtsError>>,
    ) -> Result<T, TtsError> {
        self.deps
            .authorized_future(self.epoch, &self.cancel, Some(self.label), future)
            .await
    }
}

/// Work that must run for as long as its stream plays.
type Beside = Pin<Box<dyn Future<Output = ()> + Send>>;

/// The audio of a source spoken over more than one request.
async fn speak_in_order(
    route: Arc<Route>,
    socket: Option<Box<dyn SpeechSocket>>,
    source: SpeechSource,
) -> Result<Option<(PcmStream, Beside)>, TtsError> {
    let parts = match source {
        SpeechSource::Segments(segments) => return speak_segments(route, socket, segments).await,
        SpeechSource::Parts(parts) => parts,
        SpeechSource::Whole(text) => vec![text],
    };
    let spoken = parts.into_iter().map(|text| Spoken { text, cue: None });
    let (_, none) = mpsc::unbounded_channel();
    let stream = requests(route, spoken.collect(), none).try_flatten();
    Ok(Some((Box::pin(stream), Box::pin(async {}))))
}

/// The audio of a reply's segments; `None` when it has nothing to say.
async fn speak_segments(
    route: Arc<Route>,
    socket: Option<Box<dyn SpeechSocket>>,
    mut segments: mpsc::UnboundedReceiver<Spoken>,
) -> Result<Option<(PcmStream, Beside)>, TtsError> {
    // An empty or code-only reply sends nothing speakable: end quietly, no audio.
    let first = tokio::select! {
        first = segments.recv() => first,
        () = route.cancel.cancelled() => return Err(TtsError::Cancelled),
    };
    let Some(first) = first else {
        return Ok(None);
    };
    Ok(Some(if let Some(socket) = socket {
        let (stream, work) = socket::speak(route, socket, first, segments);
        (stream, Box::pin(work))
    } else {
        let stream = requests(route, vec![first], segments).try_flatten();
        (Box::pin(stream), Box::pin(async {}))
    }))
}

/// One HTTP request per segment, `texts` first; the next opens while the current plays.
fn requests(
    route: Arc<Route>,
    texts: Vec<Spoken>,
    segments: mpsc::UnboundedReceiver<Spoken>,
) -> impl Stream<Item = Result<PcmStream, TtsError>> + Send + Unpin {
    // Its own task: playback does not poll this stream while a segment plays, and a request
    // left unpolled does not open.
    let (sender, receiver) = mpsc::channel(1);
    let fetching = tokio::spawn(fetch(route, texts, segments, sender).with_current_subscriber());
    let ahead = (receiver, AbortOnDrop(fetching));
    Box::pin(stream::unfold(
        ahead,
        |(mut receiver, fetching)| async move {
            let next = receiver.recv().await?;
            Some((next, (receiver, fetching)))
        },
    ))
}

/// Stops the task it owns once nothing is waiting for it.
struct AbortOnDrop(JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Requests one segment after another, never more than one ahead of the one being played.
async fn fetch(
    route: Arc<Route>,
    texts: Vec<Spoken>,
    mut segments: mpsc::UnboundedReceiver<Spoken>,
    ready: mpsc::Sender<Result<PcmStream, TtsError>>,
) {
    let mut texts = texts.into_iter();
    while let Ok(slot) = ready.reserve().await {
        let next = match texts.next() {
            Some(next) => Some(next),
            None => segments.recv().await,
        };
        let Some(next) = next else {
            return;
        };
        let pcm = synthesize(&route, next).await;
        let failed = pcm.is_err();
        slot.send(pcm);
        if failed {
            return;
        }
    }
}

async fn synthesize(route: &Route, Spoken { text, cue }: Spoken) -> Result<PcmStream, TtsError> {
    let key = Secret::new(route.key.expose().to_owned());
    let request = route.provider.synthesize(key, route.voice.clone(), text);
    let pcm = route.authorized(request).await?;
    let Some(cue) = cue else {
        return Ok(pcm);
    };
    // Flattening pulls this stream only once the previous segment is
    // done, so its first chunk is when it starts playing.
    let mut cue = Some(cue);
    Ok(Box::pin(pcm.inspect(move |_| {
        if let Some(cue) = cue.take() {
            cue();
        }
    })))
}

async fn supervise(deps: Arc<Dependencies>, mut jobs: mpsc::Receiver<Job>) {
    let mut retained: Option<(PlaybackCancel, interlock::OutputPermit)> = None;
    let mut retirement = tokio::time::interval(Duration::from_millis(50));
    loop {
        let job = tokio::select! { biased;
            () = deps.stop.cancelled() => break,
            job = jobs.recv() => { let Some(job) = job else { break; }; job },
            _ = retirement.tick(), if retained.is_some() => {
                if let Some((cancel, permit)) = retained.take() {
                    if deps.output.reap(cancel.clone()).await.is_err() { retained = Some((cancel, permit)); }
                }
                continue;
            }
        };
        if job.cancel.is_cancelled() {
            answer(job.admitted.as_ref(), Err(TtsError::Cancelled));
            deps.state(job.generation, SpeechState::Cancelled, None);
            continue;
        }
        if let Some((cancel, permit)) = retained.take() {
            if deps.output.reap(cancel.clone()).await.is_err() {
                retained = Some((cancel, permit));
                answer(job.admitted.as_ref(), Err(TtsError::Device));
                deps.state(job.generation, SpeechState::Error, Some(TtsError::Device));
                continue;
            }
        }
        let permit = match deps.interlock.clone().try_output(job.cancel.clone()) {
            Ok(permit) => permit,
            Err(error) => {
                answer(job.admitted.as_ref(), Err(error));
                deps.state(job.generation, SpeechState::Error, Some(error));
                continue;
            }
        };
        let generation = job.generation;
        let epoch = job.epoch;
        let cancel = job.cancel.clone();
        let output_cancel = job.output_cancel.clone();
        let label = job.owner.label();
        let admitted = job.admitted.clone();
        let mut task = tokio::spawn(operation(deps.clone(), job).with_current_subscriber());
        let deadline =
            tokio::time::sleep(Duration::from_secs(hamnava_audio::output::MAX_SPEECH_SECS));
        tokio::pin!(deadline);
        let mut visibility = tokio::time::interval(Duration::from_millis(50));
        let mut joined = false;
        let result = loop {
            tokio::select! { biased;
                () = deps.stop.cancelled() => break Err(TtsError::Cancelled),
                () = cancel.cancelled() => break Err(TtsError::Cancelled),
                () = &mut deadline => break Err(TtsError::Timeout),
                _ = visibility.tick() => { if !(deps.visibility)(label.into()) { cancel.cancel(); } },
                result = &mut task => { joined = true; break result.unwrap_or(Err(TtsError::Worker)); },
            }
        };
        if let Err(error) = result {
            answer(admitted.as_ref(), Err(error));
        }
        cancel.cancel();
        output_cancel.cancel();
        if !joined {
            task.abort();
            let _ = task.await;
        }
        let cleanup = deps.output.reap(output_cancel.clone()).await;
        if cleanup.is_err() {
            retained = Some((output_cancel, permit));
        } else {
            drop(permit);
        }
        terminal(&deps, generation, epoch, result.and(cleanup));
        let _ = deps.blocking.reap(false).await;
    }
    while let Ok(job) = jobs.try_recv() {
        job.cancel.cancel();
        answer(job.admitted.as_ref(), Err(TtsError::Cancelled));
        deps.state(job.generation, SpeechState::Cancelled, None);
    }
    // shutdown() closes the factory before controller/interlock destruction.
    if let Some((cancel, permit)) = retained {
        if deps.output.reap(cancel.clone()).await.is_ok() {
            drop(permit);
        } else {
            *deps
                .retained_output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((cancel, permit));
        }
    }
}

/// Owned latest-value listener; initial/history snapshots never arm speech.
pub(crate) struct ReplyListener {
    cancel: PlaybackCancel,
    task: Mutex<Option<JoinHandle<()>>>,
}
impl ReplyListener {
    #[cfg(test)]
    pub(crate) fn new(
        replies: tokio::sync::watch::Receiver<ReplyLifecycle>,
        segments: tokio::sync::broadcast::Receiver<ReplySegment>,
        controller: Arc<SpeechController>,
    ) -> Self {
        Self::with_pointer(replies, segments, controller, None)
    }

    /// Like [`Self::new`], also showing each segment's pointer cue in time with it.
    pub(crate) fn with_pointer(
        mut replies: tokio::sync::watch::Receiver<ReplyLifecycle>,
        mut segments: tokio::sync::broadcast::Receiver<ReplySegment>,
        controller: Arc<SpeechController>,
        pointer: Option<Arc<crate::pointer::Pointer>>,
    ) -> Self {
        if let Some(pointer) = &pointer {
            pointer.observe(&replies.borrow_and_update());
        } else {
            replies.borrow_and_update();
        }
        let cancel = PlaybackCancel::new();
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            let mut segments_open = true;
            loop {
                // Segments first, so a `last` segment is handled before the
                // `Completed` it happens-before.
                tokio::select! { biased;
                    () = stop.cancelled() => break,
                    segment = segments.recv(), if segments_open => match segment {
                        Ok(mut segment) => {
                            // A turn's `Started` is published before its first
                            // segment; apply it first so segment 0 can bind.
                            if replies.has_changed().unwrap_or(false) {
                                let lifecycle = replies.borrow_and_update().clone();
                                if let Some(pointer) = &pointer {
                                    pointer.observe(&lifecycle);
                                }
                                controller.observe(lifecycle);
                            }
                            let Some(pointer) = &pointer else {
                                controller.observe_segment(segment);
                                continue;
                            };
                            let (message, chars) = (segment.message_id, segment.text.chars().count());
                            let cue = segment.cue.take().map(|cue| pointer.cue(message, cue));
                            let unspoken = controller.observe_segment_cued(segment, cue);
                            pointer.after_segment(message, chars, unspoken);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            controller.segments_lost();
                        }
                        // Speech still follows whole replies without segments.
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            segments_open = false;
                        }
                    },
                    change = replies.changed() => {
                        if change.is_err() { break; }
                        let lifecycle = replies.borrow_and_update().clone();
                        if let Some(pointer) = &pointer {
                            pointer.observe(&lifecycle);
                        }
                        controller.observe(lifecycle);
                    }
                }
            }
            if let Some(pointer) = &pointer {
                pointer.observe(&ReplyLifecycle::Idle);
            }
        });
        Self {
            cancel,
            task: Mutex::new(Some(task)),
        }
    }
    pub(crate) async fn shutdown(&self) -> Result<(), TtsError> {
        self.cancel.cancel();
        let task = self
            .task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            task.await.map_err(|_| TtsError::Worker)?;
        }
        Ok(())
    }
}
type NativeSpeechServices = (
    Arc<SpeechController>,
    Arc<SpeechSettings>,
    Arc<ReplyListener>,
);
/// Retains startup ownership until Tauri has successfully built its managed state.
#[derive(Default)]
pub(crate) struct SpeechBootstrap(Mutex<Option<NativeSpeechServices>>);
impl SpeechBootstrap {
    pub(crate) fn install(&self, services: NativeSpeechServices) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(services);
    }
    pub(crate) fn release(&self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }
    pub(crate) async fn shutdown(&self) -> Result<(), TtsError> {
        let services = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some((controller, settings, listener)) = services {
            controller.invalidate();
            let listener = listener.shutdown().await;
            let settings = settings.shutdown().await;
            let controller = controller.shutdown().await;
            listener.and(settings).and(controller)?;
        }
        Ok(())
    }
}

fn terminal(deps: &Dependencies, generation: u64, epoch: u64, result: Result<(), TtsError>) {
    // Only fixed stage/category metadata: never log credentials, text, voice IDs or raw errors.
    tracing::info!(
        generation,
        stage = "terminal",
        code = result
            .as_ref()
            .err()
            .map_or("finished", |error| error.code()),
        "speech progress"
    );
    match result {
        Ok(()) => deps.state(generation, SpeechState::Finished, None),
        Err(TtsError::Cancelled | TtsError::MissingKey | TtsError::KeystoreUnavailable) => {
            deps.state(generation, SpeechState::Cancelled, None);
        }
        Err(error) => {
            if error == TtsError::Unavailable {
                let mut policy = deps.policy();
                if policy.epoch == epoch
                    && policy
                        .active
                        .as_ref()
                        .is_some_and(|active| active.event.generation == generation)
                {
                    policy.voice_missing = true;
                }
            }
            deps.state(generation, SpeechState::Error, Some(error));
        }
    }
}

#[cfg(test)]
mod tests;
