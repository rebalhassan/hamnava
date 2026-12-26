use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, MutexGuard, PoisonError,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use tokio::sync::{mpsc::Sender, oneshot};

use super::{CohereAssets, CohereChunkEngine};
use crate::{
    models::ModelStore, AudioError, CaptureStop, ChunkEngine, ModelId, PcmEvent, RollingTranscript,
    SensitivePcm, StreamingCapture, Transcript, MAX_SAMPLES,
};

const IDLE: Duration = Duration::from_secs(120);
/// Ten seconds of 16 kHz audio; typical takes fit without reallocating.
const BUFFER_HINT: usize = 160_000;
/// Names a Whisper model to the shared engine interface; dictation never loads it.
const UNUSED_WHISPER: ModelId = ModelId::BaseEnQ5;

type Completion = Result<Option<String>, AudioError>;

#[derive(Clone, Default)]
struct Control {
    stop: CaptureStop,
    cancelled: Arc<AtomicBool>,
}

impl Control {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.stop.request();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

struct Request {
    control: Control,
    levels: Sender<f32>,
    language: Option<String>,
    result: oneshot::Sender<Completion>,
}

/// Owns one reusable Cohere Transcribe inference thread, separate from the microphone thread.
///
/// The caller is responsible for acquiring Hamnava's shared microphone lease and
/// for cancelling or joining this worker away from the UI thread.
pub struct CohereMicWorker {
    requests: Option<mpsc::SyncSender<Request>>,
    active: Arc<Mutex<Option<Control>>>,
    owner: Option<JoinHandle<()>>,
}

impl CohereMicWorker {
    /// Starts the inference worker and attempts to warm the installed model off-thread.
    ///
    /// `store` provides the voice-activity model that finds pauses. Without it a
    /// recording is decoded once, after it ends.
    ///
    /// # Errors
    /// Returns an error if the worker thread cannot start.
    ///
    /// # Examples
    /// ```no_run
    /// # use hamnava_audio::{cohere::{CohereAssets, CohereMicWorker}, models::ModelStore, AudioError};
    /// # fn demo(store: std::sync::Arc<ModelStore>) -> Result<(), AudioError> {
    /// let _worker = CohereMicWorker::spawn(CohereAssets::new("models".into()), store)?;
    /// # Ok(()) }
    /// ```
    pub fn spawn(assets: CohereAssets, store: Arc<ModelStore>) -> Result<Self, AudioError> {
        let engine = CohereChunkEngine::without_fallback(assets, store);
        let engine = Arc::new(Mutex::new(engine));
        let (requests, receiver) = mpsc::sync_channel(1);
        let active = Arc::new(Mutex::new(None));
        let worker_active = Arc::clone(&active);
        let owner = thread::Builder::new()
            .name("hamnava-cohere".into())
            .spawn(move || run(&engine, &receiver, &worker_active))?;
        Ok(Self {
            requests: Some(requests),
            active,
            owner: Some(owner),
        })
    }

    /// Queues dictation without opening the device on the calling thread.
    ///
    /// `language` is an ISO 639-1 code, or `None` to detect it.
    ///
    /// # Errors
    /// Returns busy if an earlier session is still active or an error if the worker stopped.
    /// Model and device errors are returned when awaiting the session result.
    ///
    /// # Examples
    /// ```no_run
    /// # fn example(worker: &hamnava_audio::cohere::CohereMicWorker) -> Result<(), hamnava_audio::AudioError> {
    /// let (levels, _meter) = tokio::sync::mpsc::channel(1);
    /// let session = worker.start(levels, Some("en".to_owned()))?;
    /// session.stop();
    /// # Ok(()) }
    /// ```
    pub fn start(
        &self,
        levels: Sender<f32>,
        language: Option<String>,
    ) -> Result<CohereMicSession, AudioError> {
        let sender = self.requests.as_ref().ok_or(AudioError::Worker)?;
        let mut active = self.active.lock().map_err(|_| AudioError::Worker)?;
        if active.is_some() {
            return Err(AudioError::DictationBusy);
        }
        let control = Control::default();
        let (result, receiver) = oneshot::channel();
        sender
            .try_send(Request {
                control: control.clone(),
                levels,
                language,
                result,
            })
            .map_err(|_| AudioError::Worker)?;
        *active = Some(control.clone());
        drop(active);
        Ok(CohereMicSession {
            control,
            result: receiver,
        })
    }
}

impl Drop for CohereMicWorker {
    fn drop(&mut self) {
        if let Ok(active) = self.active.lock() {
            if let Some(control) = active.as_ref() {
                control.cancel();
            }
        }
        drop(self.requests.take());
        if let Some(owner) = self.owner.take() {
            let _ = owner.join();
        }
    }
}

/// Controls a single microphone session and owns its one-shot final result.
pub struct CohereMicSession {
    control: Control,
    result: oneshot::Receiver<Completion>,
}

impl CohereMicSession {
    /// Signals the mic to stop even if native inference is still busy.
    ///
    /// # Examples
    /// ```
    /// # fn example(session: &hamnava_audio::cohere::CohereMicSession) {
    /// session.stop();
    /// # }
    /// ```
    pub fn stop(&self) {
        self.control.stop.request();
    }

    /// Discards the result and requests microphone shutdown without blocking.
    ///
    /// # Examples
    /// ```
    /// # fn example(session: &hamnava_audio::cohere::CohereMicSession) {
    /// session.cancel();
    /// # }
    /// ```
    pub fn cancel(&self) {
        self.control.cancel();
    }

    /// Stops capture and waits for the complete transcript, if speech was detected.
    ///
    /// Await this after cancellation too, before releasing the shared microphone lease.
    ///
    /// # Errors
    /// Returns a model, microphone, cancellation, or worker failure.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(session: hamnava_audio::cohere::CohereMicSession) -> Result<(), hamnava_audio::AudioError> {
    /// let _text = session.finish().await?;
    /// # Ok(()) }
    /// ```
    pub async fn finish(mut self) -> Result<Option<String>, AudioError> {
        self.stop();
        let result = (&mut self.result).await;
        if self.control.is_cancelled() {
            return Err(AudioError::Cancelled);
        }
        result.map_err(|_| AudioError::Worker)?
    }
}

impl Drop for CohereMicSession {
    fn drop(&mut self) {
        self.cancel();
    }
}

type SharedEngine = Arc<Mutex<CohereChunkEngine>>;

fn lock(engine: &SharedEngine) -> MutexGuard<'_, CohereChunkEngine> {
    engine.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(engine: &SharedEngine, requests: &mpsc::Receiver<Request>, active: &Mutex<Option<Control>>) {
    // A failure here resurfaces when a recording needs the model.
    let _ = lock(engine).prepare(UNUSED_WHISPER);
    loop {
        match requests.recv_timeout(IDLE) {
            Ok(request) => {
                let result = record(engine, request.levels, request.language, &request.control);
                if let Ok(mut active) = active.lock() {
                    *active = None;
                }
                let _ = request.result.send(result);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => lock(engine).unload(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn record(
    engine: &SharedEngine,
    levels: Sender<f32>,
    language: Option<String>,
    control: &Control,
) -> Completion {
    if control.stop.is_requested() {
        return Err(AudioError::Cancelled);
    }
    {
        let mut engine = lock(engine);
        // Never open the microphone for a take that can't be transcribed.
        engine.check_ready()?;
        engine.set_language(language);
    }
    // Loads the model on its own thread, so a cold start overlaps the speech.
    let mut rolling =
        RollingTranscript::start(engine.clone(), UNUSED_WHISPER, control.cancelled.clone())?;
    let mut take = Vec::with_capacity(BUFFER_HINT);
    {
        let (_capture, mut audio) = StreamingCapture::start(levels, control.stop.clone())?;
        pump(
            || audio.receive(),
            |block| {
                buffer(&mut take, block)?;
                rolling.feed(SensitivePcm::from_samples(block));
                Ok(())
            },
            &control.cancelled,
        )?;
        // The capture guard drops here so the microphone closes before the wait.
    }
    let text = settle(engine, rolling, &take, control)?.map(|transcript| transcript.text);
    if control.is_cancelled() {
        return Err(AudioError::Cancelled);
    }
    Ok(text)
}

/// Waits for the rolling transcript, or decodes the whole take if it failed.
fn settle(
    engine: &SharedEngine,
    rolling: RollingTranscript,
    take: &[f32],
    control: &Control,
) -> Result<Option<Transcript>, AudioError> {
    let decoded = rolling.decoded();
    let began = Instant::now();
    let result = rolling.finish(SensitivePcm::new(0));
    // Counts and timing only, never the transcript.
    tracing::info!(
        stage = "dictation_finish",
        decoded_samples = decoded,
        remaining_samples = take.len().saturating_sub(decoded),
        elapsed_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
        "voice progress"
    );
    match result {
        Err(err) if !matches!(err, AudioError::Cancelled) => {
            tracing::warn!(%err, "rolling dictation failed; decoding the whole take");
            lock(engine).decode(UNUSED_WHISPER, take, "", false, &control.cancelled)
        }
        // Whispered speech can escape the voice-activity model. The recognizer
        // settles a truly silent take by its loudness, without a decode.
        Ok(None) => lock(engine).decode(UNUSED_WHISPER, take, "", false, &control.cancelled),
        settled => settled,
    }
}

fn buffer(take: &mut Vec<f32>, block: &[f32]) -> Result<(), AudioError> {
    if take.len().saturating_add(block.len()) > MAX_SAMPLES {
        return Err(AudioError::Format);
    }
    take.extend_from_slice(block);
    Ok(())
}

fn pump(
    mut receive: impl FnMut() -> Result<PcmEvent, AudioError>,
    mut feed: impl FnMut(&[f32]) -> Result<(), AudioError>,
    cancelled: &AtomicBool,
) -> Result<(), AudioError> {
    let mut cursor = 0_usize;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        let event = receive();
        if cancelled.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        match event? {
            PcmEvent::Block(block) if block.start_sample() == cursor => {
                let samples = block.samples();
                cursor = cursor.saturating_add(samples.len());
                feed(samples)?;
            }
            PcmEvent::Sealed { end_sample } if end_sample == cursor => return Ok(()),
            _ => return Err(AudioError::CaptureOverrun),
        }
    }
}

#[cfg(test)]
mod tests;
