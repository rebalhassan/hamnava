//! Owns bounded local voice sessions independently of provider submission.
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, PoisonError, TryLockError,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::voice_models::VoiceModels;
use hamnava_audio::{
    models::{ModelStatus, ModelStore},
    AudioError, Capture, ChunkEngine, ModelId, RollingTranscript, SensitivePcm, Transcript,
    VoiceConfig, VoiceMode,
};
use hamnava_platform::HotkeyEdge;
use serde::Serialize;
use thiserror::Error;
use tokio::sync::{mpsc as async_mpsc, oneshot};

/// Sanitized control failures; stale requests are distinguishable in the UI.
#[derive(Debug, Error)]
pub enum VoiceError {
    /// The chord was released or its acknowledgment expired.
    #[error("Voice shortcut released or expired.")]
    Expired,
    /// A prior job is still cleaning up or running.
    #[error("Finish or cancel the current voice request first.")]
    Busy,
    /// Voice was disabled in Settings.
    #[error("Enable voice input in Voice settings first.")]
    Disabled,
    /// No model is installed yet, but one is on its way; holds the percentage.
    #[error("The voice model is still downloading ({0:.0}%). You can type until it's ready.")]
    Downloading(f32),
    /// Local capture or inference failed.
    #[error(transparent)]
    Audio(#[from] AudioError),
}

/// Panel-targeted voice event, including a generation identifier.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceEvent {
    /// Monotonic capture identity.
    pub session_id: u64,
    #[serde(flatten)]
    /// Current stage or completed draft.
    pub event: VoiceEventKind,
}

/// No PCM is included in events; only the panel receives transcript text.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceEventKind {
    /// Real audio level and capture time.
    Recording {
        #[serde(rename = "elapsedMs")]
        elapsed_ms: u32,
        level: f32,
    },
    /// Microphone is stopped; local transcription running.
    Transcribing,
    /// Editable text, never an automatic provider request.
    Transcript { text: String, confidence: f32 },
    /// No usable speech.
    Silence,
    /// User/session cancellation.
    Cancelled,
    /// One-sentence failure.
    Error { message: String },
}

/// Narrow readiness/status DTO for panel and Settings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    /// Physical release detection supported.
    pub hold_supported: bool,
    /// Current voice config.
    pub config: VoiceConfig,
    /// Base English model setup state.
    pub base: ModelStatus,
    /// Small English model setup state.
    pub small: ModelStatus,
    /// Transcribe 2 Nano setup state; `None` where it can't run.
    pub nano: Option<ModelStatus>,
    /// The model a recording would use now, if any.
    pub in_use: Option<ModelId>,
    /// The first-launch download is waiting for a yes on a metered connection.
    pub ask_first: bool,
    /// Active capture/transcription identity.
    pub active_session: Option<u64>,
}

#[derive(Default)]
struct RequestGate {
    next: u64,
    pending: Option<(u64, Instant)>,
}
impl RequestGate {
    fn request(&mut self, now: Instant) -> Result<u64, VoiceError> {
        self.next = self.next.checked_add(1).ok_or(VoiceError::Busy)?;
        self.pending = Some((self.next, now));
        Ok(self.next)
    }
    fn accept(&mut self, id: u64, now: Instant) -> bool {
        if self.pending.is_some_and(|(pending, at)| {
            pending == id && now.saturating_duration_since(at) <= Duration::from_millis(500)
        }) {
            self.pending = None;
            true
        } else {
            false
        }
    }
    fn reject(&mut self, id: u64) -> bool {
        if self.pending.is_some_and(|(pending, _)| pending == id) {
            self.pending = None;
            true
        } else {
            false
        }
    }
    fn release(&mut self) {
        self.pending = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Recording,
    Transcribing,
}
struct Machine {
    gate: RequestGate,
    active: Option<u64>,
    phase: Phase,
    busy: bool,
    held: bool,
    config: VoiceConfig,
    cancel: Arc<AtomicBool>,
}

type EventSink = Arc<dyn Fn(VoiceEvent) + Send + Sync>;
type RequestSink = Arc<dyn Fn(u64) + Send + Sync>;
type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

trait Recording: Send {
    fn is_finished(&self) -> bool;
    /// Copies the samples recorded so far from index `from` on.
    fn tail(&self, from: usize) -> Result<SensitivePcm, AudioError>;
    fn stop(self: Box<Self>) -> Result<SensitivePcm, AudioError>;
}
impl Recording for Capture {
    fn is_finished(&self) -> bool {
        Self::is_finished(self)
    }
    fn tail(&self, from: usize) -> Result<SensitivePcm, AudioError> {
        Self::tail(self, from)
    }
    fn stop(self: Box<Self>) -> Result<SensitivePcm, AudioError> {
        (*self).stop()
    }
}
trait Backend: Send {
    fn begin(
        &mut self,
        model: ModelId,
        levels: async_mpsc::Sender<f32>,
    ) -> Result<Box<dyn Recording>, AudioError>;
    fn transcribe(
        &mut self,
        model: ModelId,
        pcm: SensitivePcm,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError>;
    /// Loads models and starts decoding while the user speaks; failures resurface at transcription.
    fn preload(&mut self, _model: ModelId, _cancel: &Arc<AtomicBool>) {}
    /// Hands over what was recorded since the last call, without waiting for any decoding.
    fn roll(&mut self, _recording: &dyn Recording) {}
    /// Discards a started decode the turn will not finish. Set its cancel flag first,
    /// or this waits for the chunk in progress.
    fn abandon(&mut self) {}
    fn idle(&mut self, now: Instant);
    fn unload(&mut self);
}
/// Decodes each turn while it is spoken, or whole at the end when that is not possible.
struct RollingTurns<E> {
    engine: Arc<Mutex<E>>,
    session: Option<RollingTranscript>,
    /// A session given up mid-recording, kept until dropping it may wait for its decode.
    retired: Option<RollingTranscript>,
}
impl<E: ChunkEngine + 'static> RollingTurns<E> {
    fn new(engine: E) -> Self {
        Self {
            engine: Arc::new(Mutex::new(engine)),
            session: None,
            retired: None,
        }
    }
    /// Starts decoding a new recording on its own thread, which also loads the models.
    fn start(&mut self, model: ModelId, cancel: &Arc<AtomicBool>) {
        self.abandon();
        match RollingTranscript::start(self.engine.clone(), model, cancel.clone()) {
            Ok(session) => self.session = Some(session),
            Err(err) => tracing::warn!(%err, "rolling transcription did not start"),
        }
    }
    fn roll(&mut self, recording: &dyn Recording) {
        let Some(session) = &mut self.session else {
            return;
        };
        match recording.tail(session.fed()) {
            Ok(tail) => session.feed(tail),
            Err(err) => {
                tracing::warn!(%err, "rolling transcription stopped early");
                self.retired = self.session.take();
            }
        }
    }
    fn abandon(&mut self) {
        self.session = None;
        self.retired = None;
    }
    fn transcribe(
        &mut self,
        model: ModelId,
        pcm: &SensitivePcm,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        self.retired = None;
        if let Some(session) = self.session.take() {
            match finish_session(session, pcm) {
                Err(err) if !matches!(err, AudioError::Cancelled) => {
                    tracing::warn!(%err, "rolling transcription failed; decoding the whole recording");
                }
                settled => return settled,
            }
        }
        self.engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .decode(model, pcm.samples(), "", false, cancel)
    }
}
/// Finishes `session` with whatever part of the recording it has not been fed.
fn finish_session(
    session: RollingTranscript,
    pcm: &SensitivePcm,
) -> Result<Option<Transcript>, AudioError> {
    let recorded = pcm.samples();
    let rest = recorded.get(session.fed()..).ok_or(AudioError::Worker)?;
    let rest = SensitivePcm::from_samples(rest);
    let decoded = session.decoded();
    let began = Instant::now();
    let result = session.finish(rest);
    // Counts and timing only: how much of the wait after a release was already paid for.
    tracing::info!(
        stage = "rolling_finish",
        decoded_samples = decoded,
        remaining_samples = recorded.len().saturating_sub(decoded),
        elapsed_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
        "voice progress"
    );
    result
}
/// The model a recording would decode with: `picked`, or Whisper base in place of a missing Nano.
pub fn usable_model(store: &ModelStore, nano_present: bool, picked: ModelId) -> Option<ModelId> {
    if picked == ModelId::CohereNano && nano_present {
        return Some(picked);
    }
    let whisper = picked.whisper();
    store.status(whisper).installed.then_some(whisper)
}
/// Decodes Ask turns: Cohere Transcribe where its runtime is built, Whisper elsewhere.
#[cfg(windows)]
type AskEngine = hamnava_audio::cohere::CohereChunkEngine;
#[cfg(not(windows))]
type AskEngine = hamnava_audio::Transcriber;

struct LocalBackend {
    store: Arc<ModelStore>,
    /// Transcribe 2 Nano, which dictation uses too.
    #[cfg(windows)]
    cohere: hamnava_audio::cohere::CohereAssets,
    /// Where the spoken language is saved; dictation shares it.
    #[cfg(windows)]
    language: PathBuf,
    turns: RollingTurns<AskEngine>,
}
impl LocalBackend {
    #[cfg(windows)]
    fn new(store: Arc<ModelStore>, dictation_model: PathBuf, language: PathBuf) -> Self {
        use hamnava_audio::cohere::CohereAssets;
        let engine = AskEngine::new(CohereAssets::new(dictation_model.clone()), store.clone());
        Self {
            turns: RollingTurns::new(engine),
            cohere: CohereAssets::new(dictation_model),
            language,
            store,
        }
    }

    #[cfg(not(windows))]
    fn new(store: Arc<ModelStore>, dictation_model: PathBuf, language: PathBuf) -> Self {
        // The Cohere runtime is only built for Windows, and Whisper is English only.
        drop((dictation_model, language));
        Self {
            turns: RollingTurns::new(AskEngine::new(store.clone())),
            store,
        }
    }

    /// Whether a turn with `model` can be decoded. Cached by size/mtime: a full hash
    /// here delayed every press (3 s+ in dev builds). Loading for transcription
    /// still runs the full integrity check.
    fn can_decode(&self, model: ModelId) -> bool {
        #[cfg(windows)]
        let nano_present = self.cohere.is_present();
        #[cfg(not(windows))]
        let nano_present = false;
        usable_model(&self.store, nano_present, model).is_some()
    }
}
impl Backend for LocalBackend {
    fn begin(
        &mut self,
        model: ModelId,
        levels: async_mpsc::Sender<f32>,
    ) -> Result<Box<dyn Recording>, AudioError> {
        if !self.can_decode(model) {
            return Err(AudioError::ModelMissing);
        }
        Ok(Box::new(Capture::start(levels)?))
    }
    fn transcribe(
        &mut self,
        model: ModelId,
        pcm: SensitivePcm,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        // `pcm` is wiped on return, after any fallback has read it.
        self.turns.transcribe(model, &pcm, &cancel)
    }
    fn preload(&mut self, model: ModelId, cancel: &Arc<AtomicBool>) {
        // Ends the last turn first, so nothing else holds the engine.
        self.turns.abandon();
        #[cfg(windows)]
        {
            let language = crate::dictation::spoken_language(&self.language);
            match self.turns.engine.try_lock() {
                Ok(mut engine) => engine.set_language(language),
                Err(TryLockError::Poisoned(poisoned)) => {
                    poisoned.into_inner().set_language(language);
                }
                Err(TryLockError::WouldBlock) => {
                    tracing::warn!("voice engine busy; keeping the previous language");
                }
            }
        }
        self.turns.start(model, cancel);
    }
    fn roll(&mut self, recording: &dyn Recording) {
        self.turns.roll(recording);
    }
    fn abandon(&mut self) {
        self.turns.abandon();
    }
    fn idle(&mut self, now: Instant) {
        // Never wait here: this runs on the loop that reports microphone levels.
        match self.turns.engine.try_lock() {
            Ok(mut transcriber) => transcriber.unload_if_idle(now),
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().unload_if_idle(now),
            Err(TryLockError::WouldBlock) => {}
        }
    }
    fn unload(&mut self) {
        self.abandon();
        self.turns
            .engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .unload();
    }
}

/// Owned microphone/transcription exclusivity retained until native work ends.
pub trait CaptureLease: Send {}
/// Native admission hook; no device opens until prior speech cleanup is acknowledged.
pub type BeforeCapture = Arc<dyn Fn() -> Result<Box<dyn CaptureLease>, AudioError> + Send + Sync>;
type AdmittedCapture = (Box<dyn Recording>, Box<dyn CaptureLease>);

enum Command {
    Start {
        id: u64,
        model: ModelId,
        cancel: Arc<AtomicBool>,
        require_hold: bool,
        reply: oneshot::Sender<Result<(), AudioError>>,
    },
    Stop(u64),
    Cancel,
    Reset,
    Shutdown,
}
struct Active {
    id: u64,
    model: ModelId,
    cancel: Arc<AtomicBool>,
    began: Instant,
    recording: Box<dyn Recording>,
    _lease: Box<dyn CaptureLease>,
}

/// Owned microphone/inference worker and session-generation gate.
pub struct VoiceController {
    machine: Arc<Mutex<Machine>>,
    commands: mpsc::SyncSender<Command>,
    thread: Mutex<Option<JoinHandle<()>>>,
    emit: EventSink,
    request: RequestSink,
    clock: Clock,
    hold_supported: AtomicBool,
    /// Shared model files.
    pub store: Arc<ModelStore>,
    models: Arc<VoiceModels>,
}

impl VoiceController {
    /// Creates one owned local worker without recording or downloading.
    ///
    /// `dictation_model` is the folder Transcribe 2 Nano is installed into; turns
    /// decode with it when it is picked, and fall back to Whisper. `language` is the
    /// file its spoken language is saved in.
    ///
    /// # Errors
    /// Returns a worker-thread creation failure.
    pub fn new(
        models: Arc<VoiceModels>,
        dictation_model: PathBuf,
        language: PathBuf,
        config: VoiceConfig,
        emit: EventSink,
        request: RequestSink,
        before_capture: BeforeCapture,
    ) -> Result<Self, AudioError> {
        let backend = Box::new(LocalBackend::new(
            models.store().clone(),
            dictation_model,
            language,
        ));
        Self::with_backend(
            models,
            config,
            emit,
            request,
            Arc::new(Instant::now),
            backend,
            before_capture,
        )
    }

    fn with_backend(
        models: Arc<VoiceModels>,
        config: VoiceConfig,
        emit: EventSink,
        request: RequestSink,
        clock: Clock,
        backend: Box<dyn Backend>,
        before_capture: BeforeCapture,
    ) -> Result<Self, AudioError> {
        let machine = Arc::new(Mutex::new(Machine {
            gate: RequestGate::default(),
            active: None,
            phase: Phase::Idle,
            busy: false,
            held: false,
            config,
            cancel: Arc::new(AtomicBool::new(false)),
        }));
        let (commands, receiver) = mpsc::sync_channel(32);
        let worker_machine = machine.clone();
        let worker_emit = emit.clone();
        let worker_clock = clock.clone();
        let thread = std::thread::Builder::new()
            .name("hamnava-voice".into())
            .spawn(move || {
                worker(
                    &receiver,
                    backend,
                    &worker_machine,
                    &worker_emit,
                    &worker_clock,
                    &before_capture,
                );
            })?;
        Ok(Self {
            machine,
            commands,
            thread: Mutex::new(Some(thread)),
            emit,
            request,
            clock,
            hold_supported: AtomicBool::new(false),
            store: models.store().clone(),
            models,
        })
    }

    /// Receives physical shortcut edges without ever requesting input focus.
    pub fn edge(&self, edge: HotkeyEdge) {
        let mut state = self.machine.lock().unwrap_or_else(PoisonError::into_inner);
        match edge {
            HotkeyEdge::Released => {
                state.held = false;
                if state.config.mode == VoiceMode::Hold {
                    state.gate.release();
                    if state.phase == Phase::Recording {
                        if let Some(id) = state.active {
                            let _ = self.commands.try_send(Command::Stop(id));
                        }
                    }
                }
            }
            HotkeyEdge::Pressed => {
                if state.held || !state.config.enabled {
                    return;
                }
                state.held = true;
                if state.config.mode == VoiceMode::Toggle && state.phase == Phase::Recording {
                    if let Some(id) = state.active {
                        let _ = self.commands.try_send(Command::Stop(id));
                    }
                    return;
                }
                if state.busy {
                    return;
                }
                let Ok(id) = state.gate.request((self.clock)()) else {
                    return;
                };
                drop(state);
                (self.request)(id);
            }
        }
    }

    /// Accepts a current UI-approved request, or an explicit fallback control.
    ///
    /// # Errors
    /// Returns stale-request, disabled, busy or microphone failures.
    pub async fn start(&self, request_id: Option<u64>) -> Result<u64, VoiceError> {
        let (id, model, cancel, require_hold) = {
            let mut state = self.machine.lock().unwrap_or_else(PoisonError::into_inner);
            if !state.config.enabled {
                return Err(VoiceError::Disabled);
            }
            if state.busy {
                return Err(VoiceError::Busy);
            }
            let id = if let Some(id) = request_id {
                if !state.gate.accept(id, (self.clock)()) {
                    return Err(VoiceError::Expired);
                }
                id
            } else {
                let id = state.gate.request((self.clock)())?;
                state.gate.release();
                id
            };
            state.active = Some(id);
            state.busy = true;
            state.phase = Phase::Recording;
            state.cancel = Arc::new(AtomicBool::new(false));
            (
                id,
                state.config.model,
                state.cancel.clone(),
                request_id.is_some() && state.config.mode == VoiceMode::Hold,
            )
        };
        let (reply, ack) = oneshot::channel();
        if self
            .commands
            .try_send(Command::Start {
                id,
                model,
                cancel: cancel.clone(),
                require_hold,
                reply,
            })
            .is_err()
        {
            cancel.store(true, Ordering::Release);
            finish(&self.machine, id);
            return Err(VoiceError::Busy);
        }
        match ack.await {
            Ok(Ok(())) => Ok(id),
            Ok(Err(AudioError::ModelMissing)) => Err(self.models.downloading().map_or_else(
                || AudioError::ModelMissing.into(),
                |fraction| VoiceError::Downloading(fraction * 100.0),
            )),
            Ok(Err(error)) => Err(error.into()),
            Err(_) => {
                cancel.store(true, Ordering::Release);
                finish(&self.machine, id);
                Err(AudioError::Worker.into())
            }
        }
    }

    /// Stops only the matching session, never a newer recording.
    ///
    /// # Errors
    /// Returns a stopped-worker failure.
    // Keep the bridge's stable async controller interface. The lint was renamed in
    // clippy 1.99; `unknown_lints` keeps older toolchains quiet about the new name.
    #[allow(unknown_lints, clippy::unused_async, clippy::unused_async_trait_impl)]
    pub async fn stop(&self, session_id: u64) -> Result<(), VoiceError> {
        self.commands
            .try_send(Command::Stop(session_id))
            .map_err(|_| VoiceError::Busy)
    }

    /// Invalidates pending results immediately and schedules microphone disposal.
    ///
    /// # Errors
    /// Returns a worker-channel failure.
    // Keep the bridge's stable async controller interface. The lint was renamed in
    // clippy 1.99; `unknown_lints` keeps older toolchains quiet about the new name.
    #[allow(unknown_lints, clippy::unused_async, clippy::unused_async_trait_impl)]
    pub async fn cancel(&self) -> Result<(), VoiceError> {
        self.cancel_now();
        Ok(())
    }

    /// Synchronous lifecycle cancellation for window destruction/rebinding.
    pub fn cancel_now(&self) {
        let mut state = self.machine.lock().unwrap_or_else(PoisonError::into_inner);
        state.cancel.store(true, Ordering::Release);
        state.gate.release();
        state.held = false;
        let id = state.active.take();
        state.phase = Phase::Idle;
        let _ = self.commands.try_send(Command::Cancel);
        drop(state);
        if let Some(session_id) = id {
            (self.emit)(VoiceEvent {
                session_id,
                event: VoiceEventKind::Cancelled,
            });
        }
    }

    /// Applies live config and unloads the previous model on changes.
    pub fn configure(&self, config: VoiceConfig) {
        self.cancel_now();
        self.machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .config = config;
        let _ = self.commands.try_send(Command::Reset);
    }

    /// Records the platform's actual release capability.
    pub fn set_hold_supported(&self, supported: bool) {
        self.hold_supported.store(supported, Ordering::Release);
    }

    /// Returns non-sensitive setup/current-session state.
    #[must_use]
    pub fn status(&self) -> VoiceStatus {
        // Hashing on first status must never hold up physical release/cancel edges.
        let (config, active_session) = {
            let state = self.machine.lock().unwrap_or_else(PoisonError::into_inner);
            (state.config.clone(), state.active)
        };
        VoiceStatus {
            hold_supported: self.hold_supported.load(Ordering::Acquire),
            base: self.models.status(ModelId::BaseEnQ5),
            small: self.models.status(ModelId::SmallEnQ5),
            nano: cfg!(windows).then(|| self.models.status(ModelId::CohereNano)),
            in_use: self.models.in_use(config.model),
            ask_first: self.models.ask_first(),
            config,
            active_session,
        }
    }

    /// Rejects only the matching pending request without affecting an active capture.
    #[must_use]
    pub fn reject(&self, request_id: u64) -> bool {
        self.machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .gate
            .reject(request_id)
    }

    /// Cancels and joins the sole inference/capture worker.
    ///
    /// # Errors
    /// Returns a worker-panic failure.
    pub async fn shutdown(&self) -> Result<(), VoiceError> {
        self.cancel_now();
        let sender = self.commands.clone();
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = sender.send(Command::Shutdown);
            if let Some(handle) = handle {
                handle.join().map_err(|_| AudioError::Worker)?;
            }
            Ok::<(), AudioError>(())
        })
        .await
        .map_err(|_| AudioError::Worker)??;
        Ok(())
    }
}
impl Drop for VoiceController {
    fn drop(&mut self) {
        self.machine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cancel
            .store(true, Ordering::Release);
        let _ = self.commands.send(Command::Shutdown);
        if let Some(thread) = self
            .thread
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = thread.join();
        }
    }
}

fn finish(machine: &Mutex<Machine>, id: u64) -> bool {
    let mut state = machine.lock().unwrap_or_else(PoisonError::into_inner);
    let current = state.active == Some(id);
    if current {
        state.active = None;
        state.phase = Phase::Idle;
    }
    state.busy = false;
    current
}
fn current(machine: &Mutex<Machine>, id: u64) -> bool {
    machine
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .active
        == Some(id)
}

fn complete(active: Active, backend: &mut dyn Backend, machine: &Mutex<Machine>, emit: &EventSink) {
    let id = active.id;
    if current(machine, id) {
        machine.lock().unwrap_or_else(PoisonError::into_inner).phase = Phase::Transcribing;
        emit(VoiceEvent {
            session_id: id,
            event: VoiceEventKind::Transcribing,
        });
    }
    let result = active.recording.stop().and_then(|pcm| {
        if active.cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        backend.transcribe(active.model, pcm, active.cancel.clone())
    });
    let publish = finish(machine, id) && !active.cancel.load(Ordering::Acquire);
    // A turn that never reached `transcribe` still has a session. Its outcome is settled.
    abandon(&active.cancel, backend);
    if !publish {
        return;
    }
    let event = match result {
        Ok(Some(transcript)) => VoiceEventKind::Transcript {
            text: transcript.text,
            confidence: transcript.confidence,
        },
        Ok(None) => VoiceEventKind::Silence,
        Err(AudioError::Cancelled) => VoiceEventKind::Cancelled,
        Err(error) => {
            crate::telemetry::audio_failed(&error);
            VoiceEventKind::Error {
                message: error.to_string(),
            }
        }
    };
    // Timing only, never the transcript: pairs with `prompt_received` to split UI lag from backend lag.
    tracing::info!(
        session_id = id,
        stage = "voice_result_emitted",
        "voice progress"
    );
    emit(VoiceEvent {
        session_id: id,
        event,
    });
}

/// Drops the turn's rolling session, aborting any decode in progress rather than waiting for it.
fn abandon(cancel: &AtomicBool, backend: &mut dyn Backend) {
    cancel.store(true, Ordering::Release);
    backend.abandon();
}
/// Ends a recording whose turn was cancelled or cut off by shutdown.
fn discard(active: Active, backend: &mut dyn Backend, machine: &Mutex<Machine>) {
    abandon(&active.cancel, backend);
    let _ = active.recording.stop();
    finish(machine, active.id);
}
fn current_capture(machine: &Mutex<Machine>, request: (u64, bool)) -> bool {
    let state = machine.lock().unwrap_or_else(PoisonError::into_inner);
    state.active == Some(request.0) && (!request.1 || state.held)
}

fn begin_capture(
    machine: &Mutex<Machine>,
    request: (u64, bool),
    model: ModelId,
    cancel: &AtomicBool,
    backend: &mut dyn Backend,
    levels: async_mpsc::Sender<f32>,
    before_capture: &BeforeCapture,
) -> Result<AdmittedCapture, AudioError> {
    if cancel.load(Ordering::Acquire) || !current_capture(machine, request) {
        return Err(AudioError::Cancelled);
    }
    let lease = before_capture()?;
    if cancel.load(Ordering::Acquire) || !current_capture(machine, request) {
        return Err(AudioError::Cancelled);
    }
    Ok((backend.begin(model, levels)?, lease))
}

fn worker(
    receiver: &mpsc::Receiver<Command>,
    mut backend: Box<dyn Backend>,
    machine: &Mutex<Machine>,
    emit: &EventSink,
    clock: &Clock,
    before_capture: &BeforeCapture,
) {
    let mut active: Option<Active> = None;
    let (levels, mut level_rx) = async_mpsc::channel(2);
    let mut last_level = 0.0;
    loop {
        match receiver.recv_timeout(Duration::from_millis(34)) {
            Ok(Command::Start {
                id,
                model,
                cancel,
                require_hold,
                reply,
            }) => {
                let result = begin_capture(
                    machine,
                    (id, require_hold),
                    model,
                    &cancel,
                    backend.as_mut(),
                    levels.clone(),
                    before_capture,
                );
                match result {
                    Ok((recording, lease))
                        if !cancel.load(Ordering::Acquire)
                            && current_capture(machine, (id, require_hold)) =>
                    {
                        active = Some(Active {
                            id,
                            model,
                            cancel: cancel.clone(),
                            began: clock(),
                            recording,
                            _lease: lease,
                        });
                        last_level = 0.0;
                        emit(VoiceEvent {
                            session_id: id,
                            event: VoiceEventKind::Recording {
                                elapsed_ms: 0,
                                level: 0.0,
                            },
                        });
                        let _ = reply.send(Ok(()));
                        // Hashing, loading and decoding overlap with speech instead of following release.
                        backend.preload(model, &cancel);
                    }
                    Ok((recording, _lease)) => {
                        let _ = recording.stop();
                        finish(machine, id);
                        let _ = reply.send(Err(AudioError::Cancelled));
                    }
                    Err(error) => {
                        finish(machine, id);
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Ok(Command::Stop(id)) => {
                if let Some(recording) = active.take_if(|a| a.id == id) {
                    complete(recording, backend.as_mut(), machine, emit);
                }
            }
            Ok(command @ (Command::Cancel | Command::Reset)) => {
                if let Some(recording) = active.take() {
                    discard(recording, backend.as_mut(), machine);
                }
                // The panel cancels whenever it closes, so the model stays for the next turn;
                // `idle` releases it once unused.
                if matches!(command, Command::Reset) {
                    backend.unload();
                }
            }
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        while let Ok(level) = level_rx.try_recv() {
            last_level = level;
        }
        if let Some(recording) = active.as_ref() {
            let elapsed = clock().saturating_duration_since(recording.began);
            if elapsed >= Duration::from_secs(60) || recording.recording.is_finished() {
                if let Some(recording) = active.take() {
                    complete(recording, backend.as_mut(), machine, emit);
                }
            } else if current(machine, recording.id) {
                emit(VoiceEvent {
                    session_id: recording.id,
                    event: VoiceEventKind::Recording {
                        elapsed_ms: u32::try_from(elapsed.as_millis()).unwrap_or(60_000),
                        level: last_level,
                    },
                });
                backend.roll(recording.recording.as_ref());
            }
        } else {
            backend.idle(clock());
        }
    }
    if let Some(recording) = active {
        discard(recording, backend.as_mut(), machine);
    }
    backend.unload();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn models(store: Arc<ModelStore>) -> Arc<VoiceModels> {
        Arc::new(VoiceModels::new(store, "no-nano".into(), "no-state".into()))
    }
    struct TestCaptureLease;
    impl CaptureLease for TestCaptureLease {}
    struct FakeRecording {
        stops: Arc<std::sync::atomic::AtomicUsize>,
        disconnected: bool,
    }
    impl Recording for FakeRecording {
        fn is_finished(&self) -> bool {
            self.disconnected
        }
        fn tail(&self, _: usize) -> Result<SensitivePcm, AudioError> {
            Ok(SensitivePcm::new(0))
        }
        fn stop(self: Box<Self>) -> Result<SensitivePcm, AudioError> {
            self.stops.fetch_add(1, Ordering::SeqCst);
            if self.disconnected {
                Err(AudioError::Disconnected)
            } else {
                Ok(SensitivePcm::new(0))
            }
        }
    }
    struct FakeBackend {
        stops: Arc<std::sync::atomic::AtomicUsize>,
        disconnected: bool,
        waiting: Option<Arc<AtomicBool>>,
        trace: Option<Arc<Mutex<Vec<&'static str>>>>,
        fail_begin: bool,
        unloads: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl Backend for FakeBackend {
        fn begin(
            &mut self,
            _: ModelId,
            _: async_mpsc::Sender<f32>,
        ) -> Result<Box<dyn Recording>, AudioError> {
            if let Some(trace) = &self.trace {
                trace.lock().unwrap().push("microphone_begin");
            }
            if self.fail_begin {
                return Err(AudioError::Microphone);
            }
            Ok(Box::new(FakeRecording {
                stops: self.stops.clone(),
                disconnected: self.disconnected,
            }))
        }
        fn transcribe(
            &mut self,
            _: ModelId,
            _: SensitivePcm,
            cancel: Arc<AtomicBool>,
        ) -> Result<Option<Transcript>, AudioError> {
            if let Some(waiting) = &self.waiting {
                while !waiting.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            Ok(Some(Transcript {
                text: "fixture".into(),
                confidence: 0.9,
            }))
        }
        fn idle(&mut self, _: Instant) {}
        fn unload(&mut self) {
            self.unloads.fetch_add(1, Ordering::SeqCst);
        }
    }
    #[tokio::test]
    async fn cancelling_keeps_the_loaded_model_and_changing_settings_drops_it() {
        let dir = tempfile::tempdir().unwrap();
        let client = hamnava_net::NetClient::shared().unwrap();
        let store = Arc::new(ModelStore::new(dir.path().to_owned(), client).unwrap());
        let unloads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let controller = VoiceController::with_backend(
            models(store),
            VoiceConfig::default(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(Instant::now),
            Box::new(FakeBackend {
                stops: Arc::default(),
                disconnected: false,
                waiting: None,
                trace: None,
                fail_begin: false,
                unloads: unloads.clone(),
            }),
            Arc::new(|| Ok(Box::new(TestCaptureLease))),
        )
        .unwrap();
        // Closing the panel cancels after every turn, whether or not one is recording.
        controller.start(None).await.unwrap();
        controller.cancel_now();
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(unloads.load(Ordering::SeqCst), 0);
        controller.configure(VoiceConfig::default());
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(unloads.load(Ordering::SeqCst), 1);
        controller.shutdown().await.unwrap();
    }
    fn fixture(
        disconnected: bool,
        waiting: Option<Arc<AtomicBool>>,
    ) -> (
        VoiceController,
        Arc<std::sync::atomic::AtomicU64>,
        Arc<std::sync::atomic::AtomicUsize>,
        mpsc::Receiver<VoiceEvent>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            ModelStore::new(
                dir.path().to_owned(),
                hamnava_net::NetClient::shared().unwrap(),
            )
            .unwrap(),
        );
        let millis = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let ticks = millis.clone();
        let base = Instant::now();
        let stops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let controller = VoiceController::with_backend(
            models(store),
            VoiceConfig::default(),
            Arc::new(move |e| {
                let _ = tx.send(e);
            }),
            Arc::new(|_| {}),
            Arc::new(move || base + Duration::from_millis(ticks.load(Ordering::Acquire))),
            Box::new(FakeBackend {
                stops: stops.clone(),
                disconnected,
                waiting,
                trace: None,
                fail_begin: false,
                unloads: Arc::default(),
            }),
            Arc::new(|| Ok(Box::new(TestCaptureLease))),
        )
        .unwrap();
        (controller, millis, stops, rx)
    }
    fn capture_fixture(
        trace: Arc<Mutex<Vec<&'static str>>>,
        before: BeforeCapture,
        fail_begin: bool,
    ) -> VoiceController {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            ModelStore::new(
                dir.path().to_owned(),
                hamnava_net::NetClient::shared().unwrap(),
            )
            .unwrap(),
        );
        VoiceController::with_backend(
            models(store),
            VoiceConfig::default(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(Instant::now),
            Box::new(FakeBackend {
                stops: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
                disconnected: false,
                waiting: None,
                trace: Some(trace),
                fail_begin,
                unloads: Arc::default(),
            }),
            before,
        )
        .unwrap()
    }
    fn capture_hook(
        trace: Arc<Mutex<Vec<&'static str>>>,
        interlock: Arc<crate::speech::AudioInterlock>,
    ) -> BeforeCapture {
        let cancel = hamnava_audio::output::PlaybackCancel::new();
        let output = Mutex::new(Some(interlock.clone().try_output(cancel.clone()).unwrap()));
        Arc::new(move || {
            trace.lock().unwrap().push("invalidate_speech");
            cancel.cancel();
            drop(output.lock().unwrap().take());
            trace.lock().unwrap().push("output_stopped");
            Ok(Box::new(interlock.clone().before_capture()?))
        })
    }
    #[tokio::test]
    async fn accepted_mic_start_orders_stop_before_begin() {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let interlock = Arc::new(crate::speech::AudioInterlock::new());
        let voice = capture_fixture(
            trace.clone(),
            capture_hook(trace.clone(), interlock.clone()),
            false,
        );
        voice.start(None).await.unwrap();
        assert_eq!(
            *trace.lock().unwrap(),
            ["invalidate_speech", "output_stopped", "microphone_begin"]
        );
        assert!(interlock.capture_busy());
        voice.shutdown().await.unwrap();
        assert!(!interlock.capture_busy());
    }
    #[tokio::test]
    async fn rejected_or_stale_voice_start_preserves_output() {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let interlock = Arc::new(crate::speech::AudioInterlock::new());
        let voice = capture_fixture(trace.clone(), capture_hook(trace.clone(), interlock), false);
        assert!(matches!(
            voice.start(Some(9999)).await,
            Err(VoiceError::Expired)
        ));
        assert!(trace.lock().unwrap().is_empty());
        voice.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn mic_start_failure_does_not_resume_speech() {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let interlock = Arc::new(crate::speech::AudioInterlock::new());
        let voice = capture_fixture(
            trace.clone(),
            capture_hook(trace.clone(), interlock.clone()),
            true,
        );
        assert!(voice.start(None).await.is_err());
        assert_eq!(
            *trace.lock().unwrap(),
            ["invalidate_speech", "output_stopped", "microphone_begin"]
        );
        assert!(!interlock.capture_busy());
        voice.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn cancelled_waiting_capture_never_opens_mic() {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let entered = Arc::new(AtomicBool::new(false));
        let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let gate = release.clone();
        let ready = entered.clone();
        let events = trace.clone();
        let interlock = Arc::new(crate::speech::AudioInterlock::new());
        let before: BeforeCapture = Arc::new(move || {
            events.lock().unwrap().push("invalidate_speech");
            ready.store(true, Ordering::Release);
            let (lock, notify) = &*gate;
            let mut done = lock.lock().unwrap();
            while !*done {
                done = notify.wait(done).unwrap();
            }
            drop(done);
            events.lock().unwrap().push("output_stopped");
            Ok(Box::new(interlock.clone().before_capture()?))
        });
        let voice = Arc::new(capture_fixture(trace.clone(), before, false));
        let input = voice.clone();
        let start = tokio::spawn(async move { input.start(None).await });
        while !entered.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
        voice.cancel().await.unwrap();
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        assert!(start.await.unwrap().is_err());
        assert_eq!(
            *trace.lock().unwrap(),
            ["invalidate_speech", "output_stopped"]
        );
        voice.shutdown().await.unwrap();
    }
    #[tokio::test]
    async fn hold_release_while_waiting_capture_never_opens_microphone() {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let entered = Arc::new(AtomicBool::new(false));
        let ready = entered.clone();
        let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let gate = release.clone();
        let interlock = Arc::new(crate::speech::AudioInterlock::new());
        let before: BeforeCapture = Arc::new(move || {
            ready.store(true, Ordering::Release);
            let (lock, notify) = &*gate;
            let mut done = lock.lock().unwrap();
            while !*done {
                done = notify.wait(done).unwrap();
            }
            drop(done);
            Ok(Box::new(interlock.clone().before_capture()?))
        });
        let voice = Arc::new(capture_fixture(trace.clone(), before, false));
        let request = {
            let mut machine = voice.machine.lock().unwrap();
            machine.held = true;
            machine.config.mode = VoiceMode::Hold;
            machine.gate.request(Instant::now()).unwrap()
        };
        let input = voice.clone();
        let start = tokio::spawn(async move { input.start(Some(request)).await });
        while !entered.load(Ordering::Acquire) {
            tokio::task::yield_now().await;
        }
        voice.edge(HotkeyEdge::Released);
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        let result = start.await.unwrap();
        voice.shutdown().await.unwrap();
        assert!(result.is_err());
        assert!(trace.lock().unwrap().is_empty());
    }

    fn wait_for(rx: &mpsc::Receiver<VoiceEvent>, matching: impl Fn(&VoiceEventKind) -> bool) {
        for _ in 0..100 {
            if matching(&rx.recv_timeout(Duration::from_secs(2)).unwrap().event) {
                return;
            }
        }
        panic!("voice event did not arrive");
    }
    #[tokio::test]
    async fn cap_stops_once_and_shutdown_joins_worker() {
        let (voice, ticks, stops, events) = fixture(false, None);
        let id = voice.start(None).await.unwrap();
        ticks.store(60_000, Ordering::Release);
        wait_for(&events, |e| matches!(e, VoiceEventKind::Transcript { .. }));
        voice.stop(id).await.unwrap();
        voice.shutdown().await.unwrap();
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        assert!(voice.thread.lock().unwrap().is_none());
    }
    #[tokio::test]
    async fn cancelled_transcription_does_not_resurrect_draft() {
        let waiting = Arc::new(AtomicBool::new(false));
        let (voice, _, stops, events) = fixture(false, Some(waiting));
        let id = voice.start(None).await.unwrap();
        voice.stop(id).await.unwrap();
        wait_for(&events, |e| matches!(e, VoiceEventKind::Transcribing));
        voice.cancel().await.unwrap();
        voice.shutdown().await.unwrap();
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        assert!(!events
            .try_iter()
            .any(|e| matches!(e.event, VoiceEventKind::Transcript { .. })));
    }
    #[tokio::test]
    async fn mic_disconnect_cleans_up_without_transcription() {
        let (voice, _, stops, events) = fixture(true, None);
        voice.start(None).await.unwrap();
        wait_for(&events, |e| matches!(e, VoiceEventKind::Error { .. }));
        voice.shutdown().await.unwrap();
        assert_eq!(stops.load(Ordering::SeqCst), 1);
    }
    #[tokio::test]
    async fn rebind_cancels_hold() {
        let (voice, _, stops, events) = fixture(false, None);
        voice.start(None).await.unwrap();
        voice.configure(VoiceConfig::default());
        wait_for(&events, |e| matches!(e, VoiceEventKind::Cancelled));
        voice.shutdown().await.unwrap();
        assert_eq!(stops.load(Ordering::SeqCst), 1);
    }

    const FRAME: usize = 512;
    /// More decodes than any turn here can need, so a runaway loop fails instead of allocating.
    const MAX_DECODES: usize = 16;

    /// Speech, a pause, speech: one cut, so two chunks when decoded while recording.
    fn paused_speech() -> Vec<f32> {
        [(0.9, 100), (0.1, 20), (0.9, 30)]
            .into_iter()
            .flat_map(|(score, frames)| std::iter::repeat(score).take(frames * FRAME))
            .collect()
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FirstDecode {
        Succeeds,
        Fails,
        /// Runs until its cancel flag is set, as a long Whisper decode would.
        AwaitsCancel,
    }
    #[derive(Default)]
    struct Shared {
        chunks: Mutex<Vec<Vec<f32>>>,
        aborted: AtomicBool,
        /// Offsets asked of `tail`; `None` marks the stop.
        reads: Mutex<Vec<Option<usize>>>,
        disconnected: AtomicBool,
    }
    /// Scores a frame by its first sample.
    struct FakeEngine {
        shared: Arc<Shared>,
        first: FirstDecode,
    }
    impl ChunkEngine for FakeEngine {
        fn prepare(&mut self, _: ModelId) -> Result<(), AudioError> {
            Ok(())
        }
        fn speech_probability(
            &mut self,
            _: &mut hamnava_audio::VadState,
            frame: &[f32],
        ) -> Result<f32, AudioError> {
            Ok(frame[0])
        }
        fn decode(
            &mut self,
            _: ModelId,
            samples: &[f32],
            _: &str,
            _: bool,
            cancel: &Arc<AtomicBool>,
        ) -> Result<Option<Transcript>, AudioError> {
            let index = {
                let mut chunks = self.shared.chunks.lock().unwrap();
                assert!(chunks.len() < MAX_DECODES, "runaway decoding");
                chunks.push(samples.to_vec());
                chunks.len() - 1
            };
            if index == 0 && self.first == FirstDecode::Fails {
                return Err(AudioError::Transcription);
            }
            if index == 0 && self.first == FirstDecode::AwaitsCancel {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let aborted = cancel.load(Ordering::Acquire);
                self.shared.aborted.store(aborted, Ordering::Release);
            }
            Ok(Some(Transcript {
                text: format!("c{index}"),
                confidence: 0.9,
            }))
        }
    }
    /// Reveals more of `audio` on every read, like a microphone between ticks.
    struct GrowingRecording {
        shared: Arc<Shared>,
        audio: Vec<f32>,
        available: std::sync::atomic::AtomicUsize,
        fail_tail: bool,
    }
    impl Recording for GrowingRecording {
        fn is_finished(&self) -> bool {
            self.shared.disconnected.load(Ordering::Acquire)
        }
        fn tail(&self, from: usize) -> Result<SensitivePcm, AudioError> {
            self.shared.reads.lock().unwrap().push(Some(from));
            if self.fail_tail {
                return Err(AudioError::Worker);
            }
            let end = self.available.fetch_add(20_000, Ordering::SeqCst) + 20_000;
            let end = end.min(self.audio.len());
            Ok(SensitivePcm::from_samples(
                self.audio.get(from..end).unwrap_or_default(),
            ))
        }
        fn stop(self: Box<Self>) -> Result<SensitivePcm, AudioError> {
            self.shared.reads.lock().unwrap().push(None);
            if self.is_finished() {
                return Err(AudioError::Disconnected);
            }
            Ok(SensitivePcm::from_samples(&self.audio))
        }
    }
    struct RollingBackend {
        turns: RollingTurns<FakeEngine>,
        shared: Arc<Shared>,
        fail_tail: bool,
    }
    impl Backend for RollingBackend {
        fn begin(
            &mut self,
            _: ModelId,
            _: async_mpsc::Sender<f32>,
        ) -> Result<Box<dyn Recording>, AudioError> {
            Ok(Box::new(GrowingRecording {
                shared: self.shared.clone(),
                audio: paused_speech(),
                available: std::sync::atomic::AtomicUsize::new(0),
                fail_tail: self.fail_tail,
            }))
        }
        fn transcribe(
            &mut self,
            model: ModelId,
            pcm: SensitivePcm,
            cancel: Arc<AtomicBool>,
        ) -> Result<Option<Transcript>, AudioError> {
            self.turns.transcribe(model, &pcm, &cancel)
        }
        fn preload(&mut self, model: ModelId, cancel: &Arc<AtomicBool>) {
            self.turns.start(model, cancel);
        }
        fn roll(&mut self, recording: &dyn Recording) {
            self.turns.roll(recording);
        }
        fn abandon(&mut self) {
            self.turns.abandon();
        }
        fn idle(&mut self, _: Instant) {}
        fn unload(&mut self) {
            self.turns.abandon();
        }
    }
    struct RollingFixture {
        voice: VoiceController,
        shared: Arc<Shared>,
        millis: Arc<std::sync::atomic::AtomicU64>,
        events: mpsc::Receiver<VoiceEvent>,
    }
    fn rolling_fixture(first: FirstDecode, fail_tail: bool) -> RollingFixture {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(
            dir.path().to_owned(),
            hamnava_net::NetClient::shared().unwrap(),
        );
        let shared = Arc::new(Shared::default());
        let engine = FakeEngine {
            shared: shared.clone(),
            first,
        };
        let millis = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (ticks, base) = (millis.clone(), Instant::now());
        let (tx, events) = mpsc::channel();
        let voice = VoiceController::with_backend(
            models(Arc::new(store.unwrap())),
            VoiceConfig::default(),
            Arc::new(move |event| {
                let _ = tx.send(event);
            }),
            Arc::new(|_| {}),
            Arc::new(move || base + Duration::from_millis(ticks.load(Ordering::Acquire))),
            Box::new(RollingBackend {
                turns: RollingTurns::new(engine),
                shared: shared.clone(),
                fail_tail,
            }),
            Arc::new(|| Ok(Box::new(TestCaptureLease))),
        )
        .unwrap();
        RollingFixture {
            voice,
            shared,
            millis,
            events,
        }
    }
    /// Waits for a decode to begin while the recording is still running.
    async fn first_chunk(shared: &Shared) {
        for _ in 0..500 {
            if !shared.chunks.lock().unwrap().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nothing was decoded during the recording");
    }
    impl RollingFixture {
        fn transcript(&self) -> String {
            for _ in 0..500 {
                let event = self.events.recv_timeout(Duration::from_secs(5)).unwrap();
                if let VoiceEventKind::Transcript { text, .. } = event.event {
                    return text;
                }
            }
            panic!("no transcript arrived");
        }
    }

    #[tokio::test]
    async fn speech_before_a_pause_is_decoded_before_the_stop() {
        let turn = rolling_fixture(FirstDecode::Succeeds, false);
        let id = turn.voice.start(None).await.unwrap();
        first_chunk(&turn.shared).await;
        turn.voice.stop(id).await.unwrap();
        assert_eq!(turn.transcript(), "c0 c1");
        // Idle ticks after the stop must not read the microphone again.
        tokio::time::sleep(Duration::from_millis(120)).await;
        turn.voice.shutdown().await.unwrap();
        assert_eq!(turn.shared.chunks.lock().unwrap().concat(), paused_speech());
        let reads = turn.shared.reads.lock().unwrap().clone();
        let (stop, offsets) = reads.split_last().unwrap();
        assert_eq!(*stop, None);
        assert!(offsets.iter().all(Option::is_some));
        assert!(offsets.is_sorted());
    }
    #[tokio::test]
    async fn the_safety_cap_finishes_the_rolling_session() {
        let turn = rolling_fixture(FirstDecode::Succeeds, false);
        turn.voice.start(None).await.unwrap();
        first_chunk(&turn.shared).await;
        turn.millis.store(60_000, Ordering::Release);
        assert_eq!(turn.transcript(), "c0 c1");
        turn.voice.shutdown().await.unwrap();
        assert_eq!(turn.shared.chunks.lock().unwrap().concat(), paused_speech());
    }
    #[tokio::test]
    async fn a_failed_rolling_decode_falls_back_to_the_whole_utterance() {
        let turn = rolling_fixture(FirstDecode::Fails, false);
        let id = turn.voice.start(None).await.unwrap();
        first_chunk(&turn.shared).await;
        turn.voice.stop(id).await.unwrap();
        assert_eq!(turn.transcript(), "c1");
        turn.voice.shutdown().await.unwrap();
        let chunks = turn.shared.chunks.lock().unwrap();
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1], paused_speech());
    }
    #[tokio::test]
    async fn an_unreadable_recording_becomes_a_whole_utterance_turn() {
        let turn = rolling_fixture(FirstDecode::Succeeds, true);
        let id = turn.voice.start(None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        turn.voice.stop(id).await.unwrap();
        assert_eq!(turn.transcript(), "c0");
        turn.voice.shutdown().await.unwrap();
        assert_eq!(*turn.shared.chunks.lock().unwrap(), [paused_speech()]);
        // One failed read gives up for the turn rather than retrying every tick.
        assert_eq!(*turn.shared.reads.lock().unwrap(), [Some(0), None]);
    }
    #[tokio::test]
    async fn abandoning_a_turn_aborts_its_decode_and_emits_no_transcript() {
        for way in ["cancel", "reconfigure", "shutdown", "disconnect"] {
            let turn = rolling_fixture(FirstDecode::AwaitsCancel, false);
            turn.voice.start(None).await.unwrap();
            first_chunk(&turn.shared).await;
            match way {
                "cancel" => turn.voice.cancel().await.unwrap(),
                "reconfigure" => turn.voice.configure(VoiceConfig::default()),
                "disconnect" => {
                    // Nothing sets the flag for this one but the worker itself.
                    turn.shared.disconnected.store(true, Ordering::Release);
                    wait_for(&turn.events, |e| matches!(e, VoiceEventKind::Error { .. }));
                }
                _ => {}
            }
            turn.voice.shutdown().await.unwrap();
            assert!(turn.shared.aborted.load(Ordering::Acquire), "{way}");
            assert_eq!(turn.shared.chunks.lock().unwrap().len(), 1, "{way}");
            assert!(
                !turn
                    .events
                    .try_iter()
                    .any(|e| matches!(e.event, VoiceEventKind::Transcript { .. })),
                "{way}"
            );
        }
    }
    #[test]
    fn recording_ticks_never_wait_for_the_transcriber() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(
            dir.path().to_owned(),
            hamnava_net::NetClient::shared().unwrap(),
        );
        let mut backend = LocalBackend::new(
            Arc::new(store.unwrap()),
            dir.path().join("cohere"),
            dir.path().join("language"),
        );
        let engine = backend.turns.engine.clone();
        let decoding = engine.lock().unwrap();
        let (done, finished) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let shared = Arc::new(Shared::default());
            let recording = GrowingRecording {
                shared: shared.clone(),
                audio: vec![0.0; 60_000],
                available: std::sync::atomic::AtomicUsize::new(0),
                fail_tail: false,
            };
            let cancel = Arc::new(AtomicBool::new(false));
            backend.preload(ModelId::BaseEnQ5, &cancel);
            for _ in 0..4 {
                backend.roll(&recording);
            }
            backend.idle(Instant::now());
            let _ = done.send(());
            let pcm = Box::new(recording).stop().unwrap();
            let result = backend.transcribe(ModelId::BaseEnQ5, pcm, cancel);
            let reads = shared.reads.lock().unwrap().clone();
            (result, reads)
        });
        let waited = finished.recv_timeout(Duration::from_secs(5));
        drop(decoding);
        assert!(waited.is_ok(), "a tick waited for the engine");
        // No models are installed, and silence still needs none.
        let (result, reads) = worker.join().unwrap();
        assert!(matches!(result, Ok(None)));
        let offsets = [Some(0), Some(20_000), Some(40_000), Some(60_000), None];
        assert_eq!(reads, offsets);
    }

    #[cfg(windows)]
    #[test]
    fn a_new_recording_uses_the_saved_language() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(
            dir.path().join("voice"),
            hamnava_net::NetClient::shared().unwrap(),
        );
        let language = dir.path().join("language");
        let mut backend = LocalBackend::new(
            Arc::new(store.unwrap()),
            dir.path().join("cohere"),
            language.clone(),
        );
        for (saved, spoken) in [("fr", Some("fr")), ("auto", None)] {
            std::fs::write(&language, saved).unwrap();
            backend.preload(ModelId::CohereNano, &Arc::default());
            backend.abandon();
            let engine = backend.turns.engine.lock().unwrap();
            assert_eq!(engine.language(), spoken);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_recording_uses_only_the_picked_model_or_its_stand_in() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(
            dir.path().join("voice"),
            hamnava_net::NetClient::shared().unwrap(),
        );
        let nano = dir.path().join("cohere");
        let backend = LocalBackend::new(
            Arc::new(store.unwrap()),
            nano.clone(),
            dir.path().join("language"),
        );
        assert!(!backend.can_decode(ModelId::CohereNano));
        let pinned = hamnava_audio::cohere::CohereArtifact::pinned().unwrap();
        std::fs::create_dir(&nano).unwrap();
        std::fs::File::create(nano.join(pinned.name))
            .unwrap()
            .set_len(pinned.bytes)
            .unwrap();
        assert!(backend.can_decode(ModelId::CohereNano));
        assert!(!backend.can_decode(ModelId::SmallEnQ5));
    }

    #[tokio::test]
    async fn recording_during_a_download_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(
            dir.path().join("voice"),
            hamnava_net::NetClient::shared().unwrap(),
        );
        let models = models(Arc::new(store.unwrap()));
        let voice = VoiceController::new(
            models.clone(),
            dir.path().join("cohere"),
            dir.path().join("language"),
            VoiceConfig::default(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|| Ok(Box::new(TestCaptureLease))),
        )
        .unwrap();
        let missing = voice.start(None).await.unwrap_err();
        assert!(matches!(
            missing,
            VoiceError::Audio(AudioError::ModelMissing)
        ));
        models.pretend_download(ModelId::recommended(), 0.42);
        let waiting = voice.start(None).await.unwrap_err();
        assert_eq!(
            waiting.to_string(),
            "The voice model is still downloading (42%). You can type until it's ready."
        );
        voice.shutdown().await.unwrap();
    }

    #[test]
    fn explicitly_rejected_request_never_starts() {
        let mut gate = RequestGate::default();
        let now = Instant::now();
        let id = gate.request(now).unwrap();
        assert!(gate.reject(id));
        assert!(!gate.accept(id, now));
    }

    #[test]
    fn ready_request_is_accepted_once() {
        let mut gate = RequestGate::default();
        let now = Instant::now();
        let id = gate.request(now).unwrap();
        assert!(gate.accept(id, now));
        assert!(!gate.accept(id, now));
    }
    #[test]
    fn released_or_expired_request_never_starts() {
        let now = Instant::now();
        let mut gate = RequestGate::default();
        let id = gate.request(now).unwrap();
        gate.release();
        assert!(!gate.accept(id, now));
        let id = gate.request(now).unwrap();
        assert!(!gate.accept(id, now + Duration::from_millis(501)));
    }
    #[test]
    fn old_session_cannot_publish() {
        let now = Instant::now();
        let mut gate = RequestGate::default();
        let old = gate.request(now).unwrap();
        let new = gate.request(now).unwrap();
        assert!(!gate.reject(old));
        assert!(!gate.accept(old, now));
        assert!(gate.accept(new, now));
    }
}
