use std::ops::Range;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc, Mutex, MutexGuard, PoisonError,
};
use std::thread::JoinHandle;
use std::time::Instant;

use super::pause::PauseTracker;
use crate::{
    vad::{FRAME, SPEECH_THRESHOLD},
    AudioError, ModelId, SensitivePcm, Transcript, VadState, MAX_SAMPLES,
};

/// Characters of earlier text given to each decode as context.
const PROMPT_CHARS: usize = 200;
/// Longest open stretch decoded before the recording ends (20 s): a wasted
/// decode of more would itself delay the transcript.
const DRAFT_SAMPLES: usize = 320_000;
/// Audio kept on either side of the speech in a stretch (300 ms).
const SPEECH_MARGIN: usize = 4_800;
/// Audio waiting to be scored from which the thread is behind (128 ms).
const BEHIND_SAMPLES: usize = 4 * FRAME;

/// How eagerly a recording is decoded before it ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pace {
    /// Decode up to each clear pause.
    #[default]
    Pauses,
    /// Also cut long stretches at shorter pauses, trim silence, and decode the open stretch
    /// as soon as the speaker falls quiet, in case nothing more follows.
    Eager,
    /// Never cut, but still trim silence and decode the whole when the speaker falls quiet.
    Whole,
}

/// What the rolling thread needs from the models; faked in tests.
pub trait ChunkEngine: Send {
    /// Loads what [`Self::speech_probability`] and [`Self::decode`] need.
    ///
    /// # Errors
    /// Returns integrity, missing-model or backend load failures.
    fn prepare(&mut self, model: ModelId) -> Result<(), AudioError>;

    /// How eagerly to decode; asked once per recording, after [`Self::prepare`].
    fn pace(&self) -> Pace {
        Pace::Pauses
    }

    /// Scores the next frame of at most 512 samples, given the memory of earlier ones.
    ///
    /// # Errors
    /// Returns model load or sanitized backend failures.
    fn speech_probability(
        &mut self,
        state: &mut VadState,
        frame: &[f32],
    ) -> Result<f32, AudioError>;

    /// Decodes one stretch of audio that follows `prompt`; returns None for silence.
    ///
    /// `continuation` marks every chunk after a recording's first, whose `prompt` is
    /// still empty when nothing before it held words.
    ///
    /// # Errors
    /// Returns cancellation, integrity, missing-model or sanitized backend failures.
    fn decode(
        &mut self,
        model: ModelId,
        samples: &[f32],
        prompt: &str,
        continuation: bool,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError>;
}

/// Text of the open stretch, decoded while the speaker was quiet; valid until they speak.
struct Draft(Option<Transcript>);

enum Message {
    Samples(SensitivePcm),
    Finish(SensitivePcm),
}

/// One recording being transcribed on its own thread while it is still spoken.
///
/// Audio up to each pause is decoded during the recording, so [`Self::finish`]
/// only waits for what follows the last pause. Dropping it unfinished discards
/// all audio and text, waiting for a decode already in progress; set the cancel
/// flag first to abort that decode.
pub struct RollingTranscript {
    sender: Option<mpsc::Sender<Message>>,
    thread: Option<JoinHandle<Result<Option<Transcript>, AudioError>>>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    decoded: Arc<AtomicUsize>,
    fed: usize,
    /// What the thread knows of `fed`; `usize::MAX` once the recording ended.
    announced: Arc<AtomicUsize>,
}

impl RollingTranscript {
    /// Starts the decode thread, which locks `engine` for one operation at a time.
    ///
    /// # Errors
    /// Returns an error when the thread cannot be started.
    ///
    /// # Examples
    /// ```no_run
    /// # use std::sync::{atomic::AtomicBool, Arc, Mutex};
    /// # use hamnava_audio::{AudioError, ModelId, RollingTranscript, SensitivePcm, Transcriber};
    /// # fn run(engine: Arc<Mutex<Transcriber>>, slice: SensitivePcm, rest: SensitivePcm) -> Result<(), AudioError> {
    /// let cancel = Arc::new(AtomicBool::new(false));
    /// let mut rolling = RollingTranscript::start(engine, ModelId::BaseEnQ5, cancel)?;
    /// rolling.feed(slice);
    /// let _transcript = rolling.finish(rest)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn start<E: ChunkEngine + 'static>(
        engine: Arc<Mutex<E>>,
        model: ModelId,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, AudioError> {
        Self::spawn(engine, model, cancel, SensitivePcm::new(MAX_SAMPLES))
    }

    /// Starts like [`Self::start`], with the thread's own buffer counted by `probe`.
    ///
    /// # Errors
    /// Returns an error when the thread cannot be started.
    ///
    /// # Examples
    /// See [`Self::start`].
    #[cfg(feature = "test-observers")]
    pub fn start_with_probe<E: ChunkEngine + 'static>(
        engine: Arc<Mutex<E>>,
        model: ModelId,
        cancel: Arc<AtomicBool>,
        probe: crate::PcmProbe,
    ) -> Result<Self, AudioError> {
        let open = SensitivePcm::with_probe(MAX_SAMPLES, probe);
        Self::spawn(engine, model, cancel, open)
    }

    fn spawn<E: ChunkEngine + 'static>(
        engine: Arc<Mutex<E>>,
        model: ModelId,
        cancel: Arc<AtomicBool>,
        open: SensitivePcm,
    ) -> Result<Self, AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let decoded = Arc::new(AtomicUsize::new(0));
        let announced = Arc::new(AtomicUsize::new(0));
        let (sender, receiver) = mpsc::channel();
        let worker = Decoder {
            engine,
            model,
            cancel: cancel.clone(),
            stop: stop.clone(),
            decoded: decoded.clone(),
            announced: announced.clone(),
            open,
            open_start: 0,
            scored: 0,
            voice: Some(VadState::new()),
            pauses: PauseTracker::new(false),
            pace: Pace::Pauses,
            draft: None,
            spoken: None,
            text: String::new(),
            confidence: None,
        };
        let thread = std::thread::Builder::new()
            .name("hamnava-rolling-stt".into())
            .spawn(move || worker.run(&receiver))?;
        Ok(Self {
            sender: Some(sender),
            thread: Some(thread),
            cancel,
            stop,
            decoded,
            fed: 0,
            announced,
        })
    }

    /// Number of samples handed over so far.
    #[must_use]
    pub const fn fed(&self) -> usize {
        self.fed
    }

    /// Number of samples whose text is already settled.
    #[must_use]
    pub fn decoded(&self) -> usize {
        self.decoded.load(Ordering::Acquire)
    }

    /// Hands over the next samples without waiting for any decoding.
    ///
    /// A failure inside the thread is reported by [`Self::finish`].
    pub fn feed(&mut self, samples: SensitivePcm) {
        self.fed = self.fed.saturating_add(samples.samples().len());
        self.announced.store(self.fed, Ordering::Release);
        self.send(Message::Samples(samples));
    }

    /// Hands over the last samples and waits for the whole transcript; None for silence.
    ///
    /// # Errors
    /// Returns cancellation, the first chunk's failure, or a worker failure.
    ///
    /// # Examples
    /// See [`Self::start`].
    pub fn finish(mut self, rest: SensitivePcm) -> Result<Option<Transcript>, AudioError> {
        // The end is known now, so no more decoding ahead of it.
        self.announced.store(usize::MAX, Ordering::Release);
        self.send(Message::Finish(rest));
        let thread = self.thread.take().ok_or(AudioError::Worker)?;
        let result = thread.join().map_err(|_| AudioError::Worker)?;
        if self.cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        result
    }

    fn send(&self, message: Message) {
        if let Some(sender) = &self.sender {
            // A thread that already failed refuses the message, which wipes its samples here.
            let _ = sender.send(message);
        }
    }
}

impl Drop for RollingTranscript {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.sender = None; // wakes a thread waiting for samples.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The thread's side: the only place samples are cut, decoded and released.
struct Decoder<E> {
    engine: Arc<Mutex<E>>,
    model: ModelId,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    decoded: Arc<AtomicUsize>,
    announced: Arc<AtomicUsize>,
    /// Samples not decoded yet, starting at absolute offset `open_start`.
    open: SensitivePcm,
    open_start: usize,
    /// Absolute offset of the next frame to score.
    scored: usize,
    /// None once scoring failed: no more cuts, everything left is one last chunk.
    voice: Option<VadState>,
    pauses: PauseTracker,
    pace: Pace,
    draft: Option<Draft>,
    /// Absolute offsets of the first and last speech frames in the open stretch.
    spoken: Option<(usize, usize)>,
    text: String,
    confidence: Option<f32>,
}

impl<E: ChunkEngine> Decoder<E> {
    fn run(mut self, receiver: &mpsc::Receiver<Message>) -> Result<Option<Transcript>, AudioError> {
        self.check_wanted()?;
        // Like a failed preload today: `decode` retries the load and reports what persists.
        let prepared = {
            let mut engine = lock(&self.engine);
            let prepared = engine.prepare(self.model);
            self.pace = engine.pace();
            prepared
        };
        self.pauses = PauseTracker::new(self.pace == Pace::Eager);
        if prepared.is_err() {
            self.stop_cutting();
        }
        while let Ok(message) = receiver.recv() {
            match message {
                Message::Samples(samples) => {
                    self.append(samples)?;
                    self.decode_closed_chunks(false)?;
                }
                Message::Finish(rest) => {
                    self.append(rest)?;
                    self.decode_closed_chunks(true)?;
                    self.decode_until(self.open_end())?;
                    let Self {
                        text, confidence, ..
                    } = self;
                    return Ok(confidence.map(|confidence| Transcript { text, confidence }));
                }
            }
        }
        // Dropped without a finish message.
        Err(AudioError::Cancelled)
    }

    fn check_wanted(&self) -> Result<(), AudioError> {
        if self.stop.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        Ok(())
    }

    fn stop_cutting(&mut self) {
        tracing::warn!("voice activity unavailable; transcribing after the recording instead");
        self.voice = None;
        self.draft = None; // later speech would go unnoticed.
    }

    fn open_end(&self) -> usize {
        self.open_start.saturating_add(self.open.samples().len())
    }

    fn append(&mut self, samples: SensitivePcm) -> Result<(), AudioError> {
        self.check_wanted()?;
        // A whole recording fits even undecoded, so a shortfall is a caller's bug, not speech
        // to drop quietly.
        if self.open.push(samples.samples()) < samples.samples().len() {
            return Err(AudioError::Worker);
        }
        drop(samples); // wiped now rather than after the decodes this may trigger.
        Ok(())
    }

    /// Scores the frames that arrived, decoding up to each pause they complete.
    fn decode_closed_chunks(&mut self, last: bool) -> Result<(), AudioError> {
        while let Some(voice) = &mut self.voice {
            let from = self.scored.saturating_sub(self.open_start);
            let waiting = self.open.samples().get(from..).unwrap_or_default();
            if waiting.is_empty() || (waiting.len() < FRAME && !last) {
                break;
            }
            let frame = &waiting[..waiting.len().min(FRAME)];
            let next = self.scored.saturating_add(frame.len());
            let score = lock(&self.engine).speech_probability(voice, frame);
            self.scored = next;
            self.check_wanted()?;
            let Ok(probability) = score else {
                self.stop_cutting();
                break;
            };
            if probability >= SPEECH_THRESHOLD {
                self.draft = None;
                let first = self
                    .spoken
                    .map_or_else(|| next.saturating_sub(FRAME), |(first, _)| first);
                self.spoken = Some((first, next));
            }
            match self.pauses.push(probability) {
                Some(cut) if self.pace != Pace::Whole => self.decode_until(cut)?,
                _ => self.draft_open_stretch()?,
            }
        }
        Ok(())
    }

    /// Decodes what was scored so far if the speaker has just fallen quiet.
    ///
    /// If nothing more is said, the recording ends with its text already there.
    fn draft_open_stretch(&mut self) -> Result<(), AudioError> {
        let count = self.scored.saturating_sub(self.open_start);
        let waiting = self
            .announced
            .load(Ordering::Acquire)
            .saturating_sub(self.scored);
        if self.pace == Pace::Pauses
            || self.draft.is_some()
            || !self.pauses.fell_quiet()
            || waiting >= BEHIND_SAMPLES
            || count > DRAFT_SAMPLES
        {
            return Ok(());
        }
        self.draft = Some(Draft(self.decode_open(count)?));
        Ok(())
    }

    /// The part of the first `count` open samples worth decoding; None when nothing was said.
    ///
    /// At the plain pace the engine finds the speech itself.
    fn speech_in(&self, count: usize) -> Option<Range<usize>> {
        if self.pace == Pace::Pauses || self.voice.is_none() {
            return Some(0..count);
        }
        let (first, last) = self.spoken?;
        let from = first
            .saturating_sub(self.open_start)
            .saturating_sub(SPEECH_MARGIN);
        let to = last
            .saturating_sub(self.open_start)
            .saturating_add(SPEECH_MARGIN)
            .min(count);
        Some(from..to)
    }

    /// Decodes the speech in the first `count` open samples without releasing them.
    fn decode_open(&self, count: usize) -> Result<Option<Transcript>, AudioError> {
        let Some(range) = self.speech_in(count) else {
            return Ok(None);
        };
        let chunk = self.open.samples().get(range).ok_or(AudioError::Worker)?;
        let began = Instant::now();
        let decoded = lock(&self.engine).decode(
            self.model,
            chunk,
            last_chars(&self.text),
            self.open_start > 0,
            &self.cancel,
        );
        self.check_wanted()?;
        let decoded = decoded?;
        tracing::info!(
            stage = "chunk_decoded",
            samples = chunk.len(),
            elapsed_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
        );
        Ok(decoded)
    }

    /// Decodes and releases the open samples before absolute offset `cut`.
    fn decode_until(&mut self, cut: usize) -> Result<(), AudioError> {
        let count = cut.saturating_sub(self.open_start);
        if count == 0 {
            return Ok(());
        }
        // A draft that still stands covers every word before the cut.
        let decoded = match self.draft.take() {
            Some(Draft(decoded)) => decoded,
            None => self.decode_open(count)?,
        };
        self.open.release_prefix(count);
        self.open_start = cut;
        self.spoken = None;
        self.decoded.store(cut, Ordering::Release);
        if let Some(chunk) = decoded {
            if !self.text.is_empty() {
                self.text.push(' ');
            }
            self.text.push_str(&chunk.text);
            self.confidence = Some(
                self.confidence
                    .map_or(chunk.confidence, |lowest| lowest.min(chunk.confidence)),
            );
        }
        Ok(())
    }
}

fn lock<E>(engine: &Mutex<E>) -> MutexGuard<'_, E> {
    engine.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The last [`PROMPT_CHARS`] characters of `text`.
fn last_chars(text: &str) -> &str {
    text.char_indices()
        .rev()
        .nth(PROMPT_CHARS - 1)
        .map_or(text, |(start, _)| &text[start..])
}
