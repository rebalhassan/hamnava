//! Cohere Transcribe behind rolling transcription, against the real pinned models.
//!
//! Ignored by default. Set `HAMNAVA_TEST_MODELS` to the directory holding the
//! Silero artifact and `HAMNAVA_TEST_COHERE` to the one holding the pinned
//! Cohere GGUF, then run the ignored test explicitly.
#![cfg(all(feature = "cohere", feature = "inference"))]
use std::sync::{atomic::AtomicBool, Arc, Mutex};
use std::time::{Duration, Instant};

use hamnava_audio::{
    cohere::{CohereAssets, CohereChunkEngine},
    models::ModelStore,
    ChunkEngine, ModelId, RollingTranscript, SensitivePcm, Transcript,
};
use hamnava_net::NetClient;

const MODEL: ModelId = ModelId::CohereNano;

fn directory(variable: &str) -> std::path::PathBuf {
    std::env::var_os(variable)
        .unwrap_or_else(|| panic!("set {variable} to a verified model directory"))
        .into()
}

fn engine() -> Arc<Mutex<CohereChunkEngine>> {
    let store = ModelStore::new(
        directory("HAMNAVA_TEST_MODELS"),
        NetClient::shared().unwrap(),
    )
    .unwrap();
    Arc::new(Mutex::new(CohereChunkEngine::new(
        CohereAssets::new(directory("HAMNAVA_TEST_COHERE")),
        Arc::new(store),
    )))
}

fn speech() -> Vec<f32> {
    read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/speech-en.wav"
    ))
}

fn read(path: &str) -> Vec<f32> {
    hound::WavReader::open(path)
        .unwrap()
        .samples::<i16>()
        .map(|sample| f32::from(sample.unwrap()) / 32768.0)
        .collect()
}

fn pcm(samples: &[f32]) -> SensitivePcm {
    SensitivePcm::from_samples(samples)
}

fn start(engine: &Arc<Mutex<CohereChunkEngine>>) -> RollingTranscript {
    RollingTranscript::start(engine.clone(), MODEL, Arc::new(AtomicBool::new(false))).unwrap()
}

/// Replays samples in 100 ms slices, as the voice worker hands them over.
fn feed(rolling: &mut RollingTranscript, samples: &[f32]) {
    for slice in samples.chunks(1_600) {
        rolling.feed(pcm(slice));
    }
}

fn roll(engine: &Arc<Mutex<CohereChunkEngine>>, samples: &[f32]) -> Option<Transcript> {
    let mut rolling = start(engine);
    feed(&mut rolling, samples);
    rolling.finish(SensitivePcm::new(0)).unwrap()
}

fn whole(engine: &Arc<Mutex<CohereChunkEngine>>, samples: &[f32]) -> (Transcript, Duration) {
    let cancel = Arc::new(AtomicBool::new(false));
    let began = Instant::now();
    let transcript = engine
        .lock()
        .unwrap()
        .decode(MODEL, samples, "", false, &cancel)
        .unwrap()
        .expect("the fixture holds speech");
    (transcript, began.elapsed())
}

fn mentions(transcript: &Transcript) -> usize {
    transcript
        .text
        .to_lowercase()
        .matches("regular expression")
        .count()
}

/// Speaks a clip in real time and reports the wait after a release that comes
/// `lag` after the last word. `HAMNAVA_TEST_CLIP` replaces the fixture.
#[test]
#[ignore = "requires the pinned models; set HAMNAVA_TEST_MODELS and HAMNAVA_TEST_COHERE"]
fn paced_release_waits_less_than_a_whole_decode() {
    let engine = engine();
    engine.lock().unwrap().prepare(MODEL).unwrap();
    let mut clip = std::env::var("HAMNAVA_TEST_CLIP").map_or_else(|_| speech(), |path| read(&path));
    let spoken = clip.iter().rposition(|sample| sample.abs() > 0.01).unwrap() + 1;
    clip.truncate(spoken);
    let (reference, whole_wait) = whole(&engine, &clip);
    let show = std::env::var_os("HAMNAVA_TEST_CLIP").is_some();
    for lag_ms in [50, 300, 600] {
        let audio = [&clip[..], &vec![0.0; lag_ms * 16]].concat();
        let mut rolling = start(&engine);
        let began = Instant::now();
        for (index, slice) in (1u32..).zip(audio.chunks(320)) {
            let due = Duration::from_millis(20) * index;
            std::thread::sleep(due.saturating_sub(began.elapsed()));
            rolling.feed(pcm(slice));
        }
        let decoded = rolling.decoded();
        let released = Instant::now();
        let transcript = rolling.finish(SensitivePcm::new(0)).unwrap().unwrap();
        eprintln!(
            "clip_ms={} lag_ms={lag_ms} whole_ms={} wait_ms={} tail_ms={}",
            clip.len() / 16,
            whole_wait.as_millis(),
            released.elapsed().as_millis(),
            (audio.len() - decoded) / 16,
        );
        // Only synthetic clips named by whoever runs this.
        if show {
            eprintln!(
                "  whole:   {}\n  rolling: {}",
                reference.text, transcript.text
            );
        }
    }
}

#[test]
#[ignore = "requires the pinned models; set HAMNAVA_TEST_MODELS and HAMNAVA_TEST_COHERE"]
fn rolling_cohere_decodes_speech_before_a_pause_while_recording() {
    let engine = engine();
    let speech = speech();
    engine.lock().unwrap().prepare(MODEL).unwrap();
    assert_eq!(engine.lock().unwrap().resident_models(), 1);

    // No pause: one decode, so the same text as the whole utterance.
    let (alone, _) = whole(&engine, &speech);
    assert_eq!(mentions(&alone), 1);
    assert!((0.0..=1.0).contains(&alone.confidence));
    let rolled = roll(&engine, &speech).expect("rolling yields the same draft");
    assert_eq!(rolled.text, alone.text);

    // The fixture, a one-second pause, then the fixture again.
    let paused = [&speech[..], &[0.0; 16_000], &speech[..]].concat();
    let rolled = roll(&engine, &paused).expect("both halves are transcribed");
    assert_eq!(mentions(&rolled), 2, "each half appears exactly once");

    // Half a second of speech after the pause still yields words.
    let short_tail = [&speech[..], &[0.0; 16_000], &speech[..8_000]].concat();
    let rolled = roll(&engine, &short_tail).expect("speech yields a draft");
    assert!(rolled.text.len() > alone.text.len());

    // Release-to-text: what is left to decode once the first half is settled.
    let (_, whole_wait) = whole(&engine, &paused);
    let mut rolling = start(&engine);
    feed(&mut rolling, &paused[..speech.len() + 16_000]);
    let waited = Instant::now();
    while rolling.decoded() == 0 {
        assert!(
            waited.elapsed() < Duration::from_secs(30),
            "first half never settled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    feed(&mut rolling, &paused[speech.len() + 16_000..]);
    let began = Instant::now();
    let rolled = rolling.finish(SensitivePcm::new(0)).unwrap().unwrap();
    let rolling_wait = began.elapsed();
    assert_eq!(mentions(&rolled), 2);
    // Numeric fixture timings only, never a transcript or PCM payload.
    eprintln!(
        "fixture-only cohere: audio_ms={}; whole_ms={}; rolling_finish_ms={}; confidence={:.2}",
        paused.len() / 16,
        whole_wait.as_millis(),
        rolling_wait.as_millis(),
        alone.confidence,
    );
    assert!(rolling_wait < whole_wait);

    engine
        .lock()
        .unwrap()
        .unload_if_idle(Instant::now() + Duration::from_secs(121));
    assert_eq!(engine.lock().unwrap().resident_models(), 0);
}
