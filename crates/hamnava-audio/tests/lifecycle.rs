//! Ownership regression checks, not a claim about driver/vendor scratch or process RSS.
#[cfg(feature = "test-observers")]
use hamnava_audio::{PcmProbe, SensitivePcm};

#[cfg(feature = "test-observers")]
#[test]
fn cancel_zeroizes_application_buffers() {
    let probe = PcmProbe::default();
    let mut pcm = SensitivePcm::with_probe(16, probe.clone());
    assert_eq!(pcm.push(&[0.5; 8]), 8);
    assert_eq!(probe.retained_samples(), 8);
    pcm.clear();
    assert_eq!(probe.retained_samples(), 0);
    assert!(pcm.samples().is_empty());
    pcm.push(&[0.2; 4]);
    drop(pcm);
    assert_eq!(probe.retained_samples(), 0);
}

#[cfg(all(feature = "inference", feature = "test-observers"))]
mod inference {
    use super::*;
    use hamnava_audio::{
        models::ModelStore, AudioError, ChunkEngine, ModelId, RollingTranscript, Transcriber,
        Transcript,
    };
    use hamnava_net::NetClient;
    use std::sync::{atomic::AtomicBool, Arc, Mutex};
    use std::time::{Duration, Instant};

    fn store(path: std::path::PathBuf) -> Arc<ModelStore> {
        Arc::new(ModelStore::new(path, NetClient::shared().unwrap()).unwrap())
    }
    fn speech(probe: PcmProbe) -> SensitivePcm {
        let mut reader = hound::WavReader::open(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/speech-en.wav"
        ))
        .unwrap();
        let samples: Vec<f32> = reader
            .samples::<i16>()
            .map(|sample| f32::from(sample.unwrap()) / 32768.0)
            .collect();
        let mut pcm = SensitivePcm::with_probe(samples.len(), probe);
        pcm.push(&samples);
        pcm
    }

    #[test]
    fn silence_never_loads_a_model_and_releases_samples() {
        let directory = tempfile::tempdir().unwrap();
        let mut transcriber = Transcriber::new(store(directory.path().join("models")));
        let probe = PcmProbe::default();
        let mut pcm = SensitivePcm::with_probe(512, probe.clone());
        pcm.push(&[0.0; 512]);
        assert!(transcriber
            .transcribe(ModelId::BaseEnQ5, pcm, Arc::new(AtomicBool::new(false)))
            .unwrap()
            .is_none());
        assert_eq!(probe.retained_samples(), 0);
        assert_eq!(transcriber.resident_contexts(), 0);
        assert!(!directory
            .path()
            .join("models/ggml-base.en-q5_1.bin")
            .exists());
        // The audio API has no prompt-submission capability. Provider call counts
        // are checked by the real Panel hook tests at the Tauri boundary.
    }

    #[test]
    fn cancelled_and_failed_inference_release_consumed_pcm() {
        let directory = tempfile::tempdir().unwrap();
        let mut transcriber = Transcriber::new(store(directory.path().join("models")));
        let probe = PcmProbe::default();
        assert!(matches!(
            transcriber.transcribe(
                ModelId::BaseEnQ5,
                speech(probe.clone()),
                Arc::new(AtomicBool::new(true))
            ),
            Err(AudioError::Cancelled)
        ));
        assert_eq!(probe.retained_samples(), 0);
        assert!(transcriber
            .transcribe(
                ModelId::BaseEnQ5,
                speech(probe.clone()),
                Arc::new(AtomicBool::new(false))
            )
            .is_err());
        assert_eq!(probe.retained_samples(), 0);
        assert_eq!(transcriber.resident_contexts(), 0);
    }

    #[test]
    fn unload_has_no_resident_whisper_context() {
        let directory = tempfile::tempdir().unwrap();
        let mut transcriber = Transcriber::new(store(directory.path().join("models")));
        transcriber.unload_if_idle(Instant::now() + Duration::from_secs(121));
        assert_eq!(transcriber.resident_contexts(), 0);
    }

    fn rss_kib() -> Option<u64> {
        #[cfg(target_os = "linux")]
        {
            let status = std::fs::read_to_string("/proc/self/status").ok()?;
            status.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    #[test]
    #[ignore = "requires independently verified pinned models and test-observers; set HAMNAVA_TEST_MODELS"]
    fn twenty_real_model_replays_release_pcm_switch_and_idle_unload() {
        let path = std::env::var_os("HAMNAVA_TEST_MODELS")
            .expect("explicit verified fixture-model directory");
        let baseline_rss_kib = rss_kib();
        let mut transcriber = Transcriber::new(store(path.into()));
        eprintln!("fixture-only baseline_rss_kib={baseline_rss_kib:?}");
        let probe = PcmProbe::default();
        let mut high_water = 0;
        for model in [ModelId::BaseEnQ5, ModelId::SmallEnQ5] {
            let mut cold_ms = 0;
            let mut warm_ms = Vec::new();
            for repetition in 0..10 {
                let started = Instant::now();
                let transcript = transcriber
                    .transcribe(
                        model,
                        speech(probe.clone()),
                        Arc::new(AtomicBool::new(false)),
                    )
                    .unwrap()
                    .expect("synthetic speech yields a review draft");
                let millis = started.elapsed().as_millis();
                if repetition == 0 {
                    cold_ms = millis;
                } else {
                    warm_ms.push(millis);
                }
                assert!(!transcript.text.is_empty());
                assert_eq!(probe.retained_samples(), 0);
                high_water = high_water.max(transcriber.resident_contexts());
                assert_eq!(transcriber.resident_contexts(), 1);
            }
            // Numeric fixture timings only, never a transcript or PCM payload.
            let resident_rss_kib = rss_kib();
            eprintln!("fixture-only {model:?}: cold_ms={cold_ms}; warm_ms={warm_ms:?}; resident_rss_kib={resident_rss_kib:?}");
        }
        assert_eq!(high_water, 1);
        transcriber.unload_if_idle(Instant::now() + Duration::from_secs(119));
        assert_eq!(transcriber.resident_contexts(), 1);
        transcriber.unload_if_idle(Instant::now() + Duration::from_secs(121));
        assert_eq!(transcriber.resident_contexts(), 0);
        assert_eq!(probe.retained_samples(), 0);
        let unloaded_rss_kib = rss_kib();
        eprintln!("fixture-only unloaded_rss_kib={unloaded_rss_kib:?}; maximum_resident_contexts={high_water}; retained_samples={}", probe.retained_samples());
    }

    /// Replays samples in 100 ms slices, as the voice worker would hand them over.
    fn roll(transcriber: &Arc<Mutex<Transcriber>>, samples: &[f32]) -> Option<Transcript> {
        let probe = PcmProbe::default();
        let mut rolling = RollingTranscript::start_with_probe(
            transcriber.clone(),
            ModelId::BaseEnQ5,
            Arc::new(AtomicBool::new(false)),
            probe.clone(),
        )
        .unwrap();
        for slice in samples.chunks(1_600) {
            let mut pcm = SensitivePcm::with_probe(slice.len(), probe.clone());
            pcm.push(slice);
            rolling.feed(pcm);
        }
        assert_eq!(rolling.fed(), samples.len());
        let transcript = rolling.finish(SensitivePcm::new(0)).unwrap();
        assert_eq!(probe.retained_samples(), 0);
        transcript
    }

    #[test]
    #[ignore = "requires independently verified pinned models and test-observers; set HAMNAVA_TEST_MODELS"]
    fn rolling_real_model_replay_transcribes_around_a_pause() {
        let path = std::env::var_os("HAMNAVA_TEST_MODELS")
            .expect("explicit verified fixture-model directory");
        let transcriber = Arc::new(Mutex::new(Transcriber::new(store(path.into()))));
        let fixture = speech(PcmProbe::default());
        let speech = fixture.samples();

        // No pause: the same decode, hence the same text, as the whole-utterance path.
        let whole = transcriber
            .lock()
            .unwrap()
            .transcribe(
                ModelId::BaseEnQ5,
                self::speech(PcmProbe::default()),
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap()
            .expect("synthetic speech yields a review draft");
        let rolled = roll(&transcriber, speech).expect("rolling yields the same draft");
        assert_eq!(rolled.text, whole.text);

        // The fixture, a one-second pause, then the fixture again.
        let paused = [speech, &[0.0; 16_000], speech].concat();
        let rolled = roll(&transcriber, &paused).expect("both halves are transcribed");
        let occurrences = rolled
            .text
            .to_lowercase()
            .matches("regular expression")
            .count();
        assert_eq!(occurrences, 2, "each half appears exactly once");

        // Half a second of speech after the pause: Whisper drops clips this short unless padded.
        let short_tail = [speech, &[0.0; 16_000], &speech[..8_000]].concat();
        let rolled = roll(&transcriber, &short_tail).expect("speech yields a draft");
        assert_eq!(rolled.text, format!("{} What is", whole.text));

        // The same short answer after a chunk that held no words, so there is no prompt.
        let decode = |continuation| {
            let cancel = Arc::new(AtomicBool::new(false));
            let mut engine = transcriber.lock().unwrap();
            engine.decode(
                ModelId::BaseEnQ5,
                &speech[..8_000],
                "",
                continuation,
                &cancel,
            )
        };
        assert!(decode(true).unwrap().is_some());
        // Alone, a clip this short is still not transcribed.
        assert!(decode(false).unwrap().is_none());
    }
}
