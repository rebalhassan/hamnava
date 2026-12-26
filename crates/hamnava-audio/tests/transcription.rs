#![cfg(feature = "inference")]
use hamnava_audio::{models::ModelStore, AudioError, ModelId, SensitivePcm, Transcriber};
use hamnava_net::NetClient;
use std::sync::{atomic::AtomicBool, Arc};

fn store() -> Arc<ModelStore> {
    let path = std::env::var_os("HAMNAVA_TEST_MODELS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("hamnava-voice-no-models"));
    Arc::new(ModelStore::new(path, Arc::new(NetClient::new().unwrap())).unwrap())
}
fn audio(filename: &str) -> SensitivePcm {
    let mut reader = hound::WavReader::open(format!(
        "{}/tests/fixtures/{filename}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| f32::from(s.unwrap()) / 32768.0)
        .collect();
    let mut pcm = SensitivePcm::new(samples.len());
    pcm.push(&samples);
    pcm
}

#[test]
fn vad_silence_skips_whisper() {
    let mut stt = Transcriber::new(store());
    assert!(stt
        .transcribe(
            ModelId::BaseEnQ5,
            audio("silence.wav"),
            Arc::new(AtomicBool::new(false))
        )
        .unwrap()
        .is_none());
}

#[test]
fn cancelled_utterance_is_not_transcribed() {
    let mut stt = Transcriber::new(store());
    assert!(matches!(
        stt.transcribe(
            ModelId::BaseEnQ5,
            audio("speech-en.wav"),
            Arc::new(AtomicBool::new(true))
        ),
        Err(AudioError::Cancelled)
    ));
}

#[test]
#[ignore = "requires independently verified model artifacts; set HAMNAVA_TEST_MODELS"]
fn switch_unloads_before_load_and_idle_timeout() {
    let mut stt = Transcriber::new(store());
    for model in [ModelId::BaseEnQ5, ModelId::SmallEnQ5] {
        assert!(stt
            .transcribe(
                model,
                audio("speech-en.wav"),
                Arc::new(AtomicBool::new(false))
            )
            .unwrap()
            .is_some());
        assert_eq!(stt.resident_contexts(), 1);
    }
    stt.unload_if_idle(std::time::Instant::now() + std::time::Duration::from_secs(119));
    assert_eq!(stt.resident_contexts(), 1);
    stt.unload_if_idle(std::time::Instant::now() + std::time::Duration::from_secs(121));
    assert_eq!(stt.resident_contexts(), 0);
}

#[test]
#[ignore = "requires independently verified model artifacts; set HAMNAVA_TEST_MODELS"]
fn english_fixture_transcribes() {
    let mut stt = Transcriber::new(store());
    let transcript = stt
        .transcribe(
            ModelId::BaseEnQ5,
            audio("speech-en.wav"),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap()
        .expect("speech yields a reviewed transcript");
    let normalized = transcript.text.to_lowercase().replace(['?', '.', ','], "");
    assert!(
        normalized.starts_with("what is ")
            && normalized.contains("regular expression for an email address"),
        "unexpected synthetic-fixture transcription: {normalized}"
    );
    assert!((0.0..=1.0).contains(&transcript.confidence));
}
