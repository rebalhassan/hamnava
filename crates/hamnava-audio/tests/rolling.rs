//! Rolling transcription against a scripted engine: ordering, exactly-once decoding, release.
#![cfg(all(feature = "inference", feature = "test-observers"))]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Barrier, Mutex,
};
use std::time::{Duration, Instant};

use hamnava_audio::{
    AudioError, ChunkEngine, ModelId, Pace, PcmProbe, RollingTranscript, SensitivePcm, Transcript,
    VadState, MAX_SAMPLES,
};
use proptest::prelude::*;

const FRAME: usize = 512;
const SPEECH: f32 = 0.9;
const SILENCE: f32 = 0.1;
/// More decodes than any test here can legitimately need.
const MAX_DECODES: usize = 32;

/// What one scripted decode does; decodes past the script return `c{n}` at 0.9.
enum Reply {
    Text(&'static str, f32),
    Nothing,
    Fail,
    Panic,
}

#[derive(Default)]
struct Seen {
    chunks: Vec<Vec<f32>>,
    prompts: Vec<String>,
    continuations: Vec<bool>,
}

/// Scores a frame by its first sample, so the audio itself is the probability script.
#[derive(Default)]
struct FakeEngine {
    replies: Vec<Reply>,
    seen: Arc<Mutex<Seen>>,
    /// Met twice by the first decode: on entry, then to be let go.
    hold: Option<Arc<Barrier>>,
    fail_prepare: bool,
    fail_scoring: bool,
    pace: Pace,
}

impl ChunkEngine for FakeEngine {
    fn prepare(&mut self, _: ModelId) -> Result<(), AudioError> {
        if self.fail_prepare {
            return Err(AudioError::ModelMissing);
        }
        Ok(())
    }
    fn pace(&self) -> Pace {
        self.pace
    }
    fn speech_probability(&mut self, _: &mut VadState, frame: &[f32]) -> Result<f32, AudioError> {
        assert!(!frame.is_empty() && frame.len() <= FRAME);
        if self.fail_scoring {
            return Err(AudioError::Transcription);
        }
        Ok(frame[0])
    }
    fn decode(
        &mut self,
        _: ModelId,
        samples: &[f32],
        prompt: &str,
        continuation: bool,
        _: &Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        let index = {
            let mut seen = self.seen.lock().unwrap();
            // A decoder that stopped releasing audio would loop here, copying it forever.
            assert!(seen.chunks.len() < MAX_DECODES, "runaway decoding");
            seen.chunks.push(samples.to_vec());
            seen.prompts.push(prompt.to_owned());
            seen.continuations.push(continuation);
            seen.chunks.len() - 1
        };
        if let Some(hold) = self.hold.take() {
            hold.wait();
            hold.wait();
        }
        let (text, confidence) = match self.replies.get(index) {
            Some(Reply::Nothing) => return Ok(None),
            Some(Reply::Fail) => return Err(AudioError::Transcription),
            Some(Reply::Panic) => panic!("scripted engine panic"),
            Some(Reply::Text(text, confidence)) => ((*text).to_owned(), *confidence),
            None => (format!("c{index}"), 0.9),
        };
        Ok(Some(Transcript { text, confidence }))
    }
}

struct Fixture {
    engine: Arc<Mutex<FakeEngine>>,
    seen: Arc<Mutex<Seen>>,
    cancel: Arc<AtomicBool>,
    probe: PcmProbe,
    rolling: RollingTranscript,
}

impl Fixture {
    fn new(engine: FakeEngine) -> Self {
        let seen = engine.seen.clone();
        let engine = Arc::new(Mutex::new(engine));
        let cancel = Arc::new(AtomicBool::new(false));
        let probe = PcmProbe::default();
        let rolling = RollingTranscript::start_with_probe(
            engine.clone(),
            ModelId::BaseEnQ5,
            cancel.clone(),
            probe.clone(),
        )
        .unwrap();
        Self {
            engine,
            seen,
            cancel,
            probe,
            rolling,
        }
    }
    fn scripted(replies: Vec<Reply>) -> Self {
        Self::new(FakeEngine {
            replies,
            ..FakeEngine::default()
        })
    }
    fn paced(pace: Pace) -> Self {
        Self::new(FakeEngine {
            pace,
            ..FakeEngine::default()
        })
    }
    /// Waits until the thread has decoded `count` times.
    fn await_decodes(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.seen.lock().unwrap().chunks.len() < count {
            assert!(Instant::now() < deadline, "no decode happened");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn pcm(&self, samples: &[f32]) -> SensitivePcm {
        let mut pcm = SensitivePcm::with_probe(samples.len(), self.probe.clone());
        assert_eq!(pcm.push(samples), samples.len());
        pcm
    }
    /// Feeds in uneven slices, as the 34 ms worker loop does.
    fn feed(&mut self, samples: &[f32]) {
        for slice in samples.chunks(543) {
            let pcm = self.pcm(slice);
            self.rolling.feed(pcm);
        }
    }
    fn finish(self, rest: &[f32]) -> Outcome {
        let rest = self.pcm(rest);
        let result = self.rolling.finish(rest);
        assert_eq!(self.probe.retained_samples(), 0);
        // The joined thread holds the only other reference.
        assert_eq!(Arc::strong_count(&self.engine), 1);
        let seen = std::mem::take(&mut *self.seen.lock().unwrap());
        Outcome { result, seen }
    }
}

struct Outcome {
    result: Result<Option<Transcript>, AudioError>,
    seen: Seen,
}
impl Outcome {
    fn text(&self) -> &str {
        &self.result.as_ref().unwrap().as_ref().unwrap().text
    }
}

/// Expands `(score, frames)` runs into audio whose every sample is distinguishable.
fn audio(runs: &[(f32, usize)]) -> Vec<f32> {
    runs.iter()
        .flat_map(|&(score, frames)| std::iter::repeat(score).take(frames * FRAME))
        .zip((0u16..1000).cycle())
        .map(|(score, step)| f32::from(step).mul_add(0.000_01, score))
        .collect()
}
const UTTERANCE: (f32, usize) = (SPEECH, 100);
const PAUSE: (f32, usize) = (SILENCE, 20);

#[test]
fn an_utterance_without_a_pause_is_one_decode_of_everything() {
    let samples = audio(&[UTTERANCE]);
    let (hold, rest) = samples.split_at(40_000);
    let mut fixture = Fixture::scripted(vec![]);
    fixture.feed(hold);
    assert_eq!(fixture.rolling.fed(), hold.len());
    let outcome = fixture.finish(rest);
    assert_eq!(outcome.text(), "c0");
    assert_eq!(outcome.seen.chunks, [samples]);
    assert_eq!(outcome.seen.prompts, [""]);
    assert_eq!(outcome.seen.continuations, [false]);
}

#[test]
fn nothing_recorded_is_no_transcript() {
    let outcome = Fixture::scripted(vec![]).finish(&[]);
    assert!(matches!(outcome.result, Ok(None)));
    assert!(outcome.seen.chunks.is_empty());
}

#[test]
fn pauses_split_the_utterance_and_the_weakest_chunk_sets_confidence() {
    let samples = audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE, (SPEECH, 10)]);
    let mut fixture = Fixture::scripted(vec![
        Reply::Text("c0", 0.8),
        Reply::Text("c1", 0.4),
        Reply::Text("c2", 0.7),
    ]);
    fixture.feed(&samples);
    let outcome = fixture.finish(&[]);
    assert_eq!(outcome.text(), "c0 c1 c2");
    let confidence = outcome
        .result
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .confidence;
    assert!((confidence - 0.4).abs() < f32::EPSILON);
    let lengths: Vec<_> = outcome.seen.chunks.iter().map(Vec::len).collect();
    assert_eq!(lengths, [107 * FRAME, 120 * FRAME, 23 * FRAME]);
    assert_eq!(outcome.seen.chunks.concat(), samples);
    assert_eq!(outcome.seen.prompts, ["", "c0", "c0 c1"]);
}

#[test]
fn the_prompt_is_the_last_two_hundred_characters() {
    // Two-byte characters: a byte count would halve the prompt or split one.
    let long: &'static str = Box::leak("é".repeat(300).into_boxed_str());
    let mut fixture = Fixture::scripted(vec![Reply::Text(long, 0.9)]);
    fixture.feed(&audio(&[UTTERANCE, PAUSE]));
    let outcome = fixture.finish(&audio(&[UTTERANCE]));
    assert_eq!(outcome.seen.prompts[1], "é".repeat(200));
}

#[test]
fn silent_chunks_add_nothing_to_the_text() {
    let samples = audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE, UTTERANCE]);
    let mut fixture = Fixture::scripted(vec![
        Reply::Text("one", 0.9),
        Reply::Nothing,
        Reply::Text("three", 0.9),
    ]);
    fixture.feed(&samples);
    assert_eq!(fixture.finish(&[]).text(), "one three");

    let mut fixture = Fixture::scripted(vec![Reply::Nothing, Reply::Nothing, Reply::Nothing]);
    fixture.feed(&samples);
    assert!(matches!(fixture.finish(&[]).result, Ok(None)));
}

#[test]
fn chunks_after_the_first_are_continuations_even_without_earlier_text() {
    let mut fixture = Fixture::scripted(vec![Reply::Nothing]);
    fixture.feed(&audio(&[UTTERANCE, PAUSE]));
    let outcome = fixture.finish(&audio(&[(SPEECH, 10)]));
    assert_eq!(outcome.text(), "c1");
    assert_eq!(outcome.seen.prompts, ["", ""]);
    assert_eq!(outcome.seen.continuations, [false, true]);
}

#[test]
fn decoded_reports_how_much_is_settled_before_the_finish() {
    let mut fixture = Fixture::scripted(vec![]);
    fixture.feed(&audio(&[UTTERANCE, PAUSE, UTTERANCE]));
    let deadline = Instant::now() + Duration::from_secs(5);
    while fixture.rolling.decoded() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(fixture.rolling.decoded(), 107 * FRAME);
    fixture.finish(&[]);
}

#[test]
fn finishing_during_a_decode_keeps_that_chunk_once_and_in_order() {
    let hold = Arc::new(Barrier::new(2));
    let mut fixture = Fixture::new(FakeEngine {
        hold: Some(hold.clone()),
        ..FakeEngine::default()
    });
    let samples = audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE, UTTERANCE]);
    let (spoken, rest) = samples.split_at(230 * FRAME + 77);
    let first = 120 * FRAME;
    fixture.feed(&spoken[..first]);
    hold.wait(); // the first chunk is now mid-decode
    assert_eq!(fixture.rolling.decoded(), 0);
    fixture.feed(&spoken[first..]);
    let outcome = std::thread::scope(|scope| {
        let finishing = scope.spawn(|| fixture.finish(rest));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!finishing.is_finished());
        hold.wait();
        finishing.join().unwrap()
    });
    assert_eq!(outcome.text(), "c0 c1 c2");
    assert_eq!(outcome.seen.chunks.concat(), samples);
}

/// Quiet enough to decode ahead, too short to be a pause.
const LULL: (f32, usize) = (SILENCE, 8);

#[test]
fn falling_quiet_decodes_the_end_before_the_recording_ends() {
    for pace in [Pace::Eager, Pace::Whole] {
        let mut fixture = Fixture::paced(pace);
        fixture.feed(&audio(&[UTTERANCE, LULL]));
        fixture.await_decodes(1);
        let outcome = fixture.finish(&audio(&[(SILENCE, 3)]));
        assert_eq!(outcome.text(), "c0");
        assert_eq!(
            outcome.seen.chunks.len(),
            1,
            "the early decode is the only one"
        );
    }
}

#[test]
fn speech_after_a_lull_replaces_the_early_decode() {
    let mut fixture = Fixture::paced(Pace::Eager);
    let (lull, rest) = (audio(&[UTTERANCE, LULL]), audio(&[(SPEECH, 10)]));
    fixture.feed(&lull);
    fixture.await_decodes(1);
    let outcome = fixture.finish(&rest);
    assert_eq!(outcome.text(), "c1");
    assert_eq!(outcome.seen.chunks[1], [lull, rest].concat());
    assert_eq!(outcome.seen.chunks.len(), 2);
}

#[test]
fn a_lull_that_becomes_a_pause_is_not_decoded_again() {
    let mut fixture = Fixture::paced(Pace::Eager);
    fixture.feed(&audio(&[UTTERANCE, LULL]));
    fixture.await_decodes(1);
    fixture.feed(&audio(&[(SILENCE, 12)]));
    let outcome = fixture.finish(&audio(&[(SPEECH, 10)]));
    assert_eq!(outcome.text(), "c0 c1");
    assert_eq!(outcome.seen.chunks.len(), 2);
    // Of the silence left in front of the second chunk, only 300 ms is decoded.
    assert_eq!(outcome.seen.chunks[1].len(), 4_800 + 10 * FRAME);
}

#[test]
fn silence_alone_is_never_decoded_ahead_or_at_the_end() {
    let mut fixture = Fixture::paced(Pace::Eager);
    fixture.feed(&audio(&[(SILENCE, 100)]));
    let outcome = fixture.finish(&[]);
    assert!(matches!(outcome.result, Ok(None)));
    assert!(outcome.seen.chunks.is_empty());
}

#[test]
fn a_whole_pace_never_cuts() {
    let samples = audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE, (SPEECH, 10)]);
    let mut fixture = Fixture::paced(Pace::Whole);
    fixture.feed(&samples);
    let outcome = fixture.finish(&[]);
    assert_eq!(outcome.seen.chunks.last(), Some(&samples));
    assert!(!outcome.text().contains(' '));
}

#[test]
fn a_decode_error_surfaces_from_finish() {
    let mut fixture = Fixture::scripted(vec![Reply::Fail]);
    fixture.feed(&audio(&[UTTERANCE, PAUSE, UTTERANCE]));
    let outcome = fixture.finish(&audio(&[UTTERANCE]));
    assert!(matches!(outcome.result, Err(AudioError::Transcription)));
    assert_eq!(outcome.seen.chunks.len(), 1);
}

#[test]
fn a_panicking_engine_is_a_worker_error() {
    let mut fixture = Fixture::scripted(vec![Reply::Panic]);
    fixture.feed(&audio(&[UTTERANCE, PAUSE, UTTERANCE]));
    let outcome = fixture.finish(&[]);
    assert!(matches!(outcome.result, Err(AudioError::Worker)));
}

#[test]
fn cancelling_during_a_decode_discards_its_text_and_audio() {
    let hold = Arc::new(Barrier::new(2));
    let mut fixture = Fixture::new(FakeEngine {
        hold: Some(hold.clone()),
        ..FakeEngine::default()
    });
    fixture.feed(&audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE, UTTERANCE]));
    hold.wait();
    fixture.cancel.store(true, Ordering::Release);
    hold.wait();
    // The scripted decode itself succeeds, so only the thread can discard it.
    let outcome = fixture.finish(&audio(&[UTTERANCE]));
    assert!(matches!(outcome.result, Err(AudioError::Cancelled)));
    assert_eq!(outcome.seen.chunks.len(), 1);
}

#[test]
fn dropping_unfinished_joins_and_releases_without_working_the_backlog() {
    let hold = Arc::new(Barrier::new(2));
    let mut fixture = Fixture::new(FakeEngine {
        hold: Some(hold.clone()),
        ..FakeEngine::default()
    });
    fixture.feed(&audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE, UTTERANCE]));
    hold.wait();
    let Fixture {
        engine,
        seen,
        cancel,
        probe,
        rolling,
    } = fixture;
    std::thread::scope(|scope| {
        let dropping = scope.spawn(move || drop(rolling));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!dropping.is_finished());
        hold.wait();
    });
    assert_eq!(probe.retained_samples(), 0);
    assert_eq!(Arc::strong_count(&engine), 1);
    assert_eq!(seen.lock().unwrap().chunks.len(), 1);
    // The caller's flag is not ours to set: it may still fall back to a full decode.
    assert!(!cancel.load(Ordering::Acquire));
}

#[test]
fn without_voice_activity_everything_is_decoded_at_the_end() {
    let samples = audio(&[UTTERANCE, PAUSE, UTTERANCE, PAUSE]);
    for (fail_prepare, fail_scoring) in [(true, false), (false, true)] {
        let mut fixture = Fixture::new(FakeEngine {
            fail_prepare,
            fail_scoring,
            ..FakeEngine::default()
        });
        fixture.feed(&samples);
        let outcome = fixture.finish(&[]);
        assert_eq!(outcome.text(), "c0");
        assert_eq!(outcome.seen.chunks, std::slice::from_ref(&samples));
    }
}

#[test]
fn audio_past_the_cap_is_an_error_never_a_silent_loss() {
    let mut fixture = Fixture::scripted(vec![]);
    fixture.feed(&vec![SPEECH; MAX_SAMPLES]);
    let outcome = fixture.finish(&[SPEECH]);
    assert!(matches!(outcome.result, Err(AudioError::Worker)));

    // Decoded audio no longer counts towards the cap.
    let mut fixture = Fixture::scripted(vec![]);
    fixture.feed(&audio(&[UTTERANCE, PAUSE]));
    fixture.feed(&vec![SPEECH; MAX_SAMPLES - 20 * FRAME]);
    assert_eq!(fixture.finish(&[]).text(), "c0 c1");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn every_sample_is_decoded_exactly_once_in_order(
        runs in proptest::collection::vec(
            (prop_oneof![Just(SILENCE), Just(SPEECH)], 1usize..90), 0..10),
        trim in 0usize..FRAME,
        fed_part in 0.0f64..1.0,
    ) {
        let mut samples = audio(&runs);
        samples.truncate(samples.len().saturating_sub(trim));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
        let split = (samples.len() as f64 * fed_part) as usize; // any split point will do
        let mut fixture = Fixture::scripted(vec![]);
        fixture.feed(&samples[..split]);
        let outcome = fixture.finish(&samples[split..]);
        prop_assert!(outcome.result.is_ok());
        prop_assert_eq!(outcome.seen.chunks.concat(), samples);
    }
}
