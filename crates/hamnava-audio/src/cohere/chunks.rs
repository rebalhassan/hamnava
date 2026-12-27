use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use super::{CohereAssets, CohereRecognizer};
use crate::{
    models::ModelStore, AudioError, ChunkEngine, ModelId, Pace, Transcriber, Transcript, VadState,
};

/// How long an unused Cohere model stays loaded.
const IDLE: Duration = Duration::from_secs(120);

/// Cohere Transcribe for rolling transcription, optionally with Whisper as the fallback.
///
/// A turn decodes with Cohere when the caller picks [`ModelId::CohereNano`] and
/// it is installed and loads. Otherwise it decodes with Whisper: the model the
/// caller names, or the base one in place of Nano. An engine made by
/// [`Self::without_fallback`] always decodes with Cohere, or fails. Pauses are
/// found by the same voice-activity model either way.
pub struct CohereChunkEngine {
    assets: CohereAssets,
    recognizer: Option<CohereRecognizer>,
    whisper: Transcriber,
    /// Whether the turn in progress decodes with Cohere; settled by `prepare`.
    cohere: bool,
    fallback: bool,
    /// ISO 639-1 code of the spoken language, or None to detect it.
    language: Option<String>,
    last_used: Instant,
}

impl CohereChunkEngine {
    /// Creates unloaded resources without touching the disk or the network.
    ///
    /// # Examples
    /// ```no_run
    /// # use std::sync::Arc;
    /// # use hamnava_audio::{cohere::{CohereAssets, CohereChunkEngine}, models::ModelStore};
    /// # fn demo(store: Arc<ModelStore>) {
    /// let _engine = CohereChunkEngine::new(CohereAssets::new("models/cohere".into()), store);
    /// # }
    /// ```
    #[must_use]
    pub fn new(assets: CohereAssets, store: Arc<ModelStore>) -> Self {
        Self {
            assets,
            recognizer: None,
            whisper: Transcriber::new(store),
            cohere: false,
            fallback: true,
            language: Some("en".to_owned()),
            last_used: Instant::now(),
        }
    }

    /// Creates an engine that never decodes with Whisper; `store` only provides
    /// the voice-activity model.
    ///
    /// # Examples
    /// ```no_run
    /// # use std::sync::Arc;
    /// # use hamnava_audio::{cohere::{CohereAssets, CohereChunkEngine}, models::ModelStore};
    /// # fn demo(store: Arc<ModelStore>) {
    /// let _engine = CohereChunkEngine::without_fallback(CohereAssets::new("m".into()), store);
    /// # }
    /// ```
    #[must_use]
    pub fn without_fallback(assets: CohereAssets, store: Arc<ModelStore>) -> Self {
        Self {
            cohere: true,
            fallback: false,
            ..Self::new(assets, store)
        }
    }

    /// Chooses the spoken language for later recordings; `None` detects it.
    ///
    /// # Examples
    /// ```
    /// # fn demo(engine: &mut hamnava_audio::cohere::CohereChunkEngine) {
    /// engine.set_language(Some("fr".to_owned()));
    /// # }
    /// ```
    pub fn set_language(&mut self, language: Option<String>) {
        self.language = language;
    }

    /// The language later recordings are decoded in; `None` detects it.
    ///
    /// # Examples
    /// ```
    /// # fn demo(engine: &mut hamnava_audio::cohere::CohereChunkEngine) {
    /// engine.set_language(Some("fr".to_owned()));
    /// assert_eq!(engine.language(), Some("fr"));
    /// # }
    /// ```
    #[must_use]
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    /// Cheap check that a recording could be decoded, without loading or hashing.
    #[cfg(feature = "capture")]
    pub(super) fn check_ready(&self) -> Result<(), AudioError> {
        if self.recognizer.is_some() {
            return Ok(());
        }
        self.assets.check_present()
    }

    /// Unloads every model now.
    ///
    /// # Examples
    /// ```
    /// # fn demo(engine: &mut hamnava_audio::cohere::CohereChunkEngine) {
    /// engine.unload();
    /// # }
    /// ```
    pub fn unload(&mut self) {
        self.recognizer = None;
        self.whisper.unload();
    }

    /// Releases models that have gone unused for two minutes.
    ///
    /// # Examples
    /// ```
    /// # fn demo(engine: &mut hamnava_audio::cohere::CohereChunkEngine) {
    /// engine.unload_if_idle(std::time::Instant::now());
    /// # }
    /// ```
    pub fn unload_if_idle(&mut self, now: Instant) {
        if now.saturating_duration_since(self.last_used) >= IDLE {
            self.recognizer = None;
        }
        self.whisper.unload_if_idle(now);
    }

    /// Number of loaded Cohere models, for lifecycle verification.
    ///
    /// # Examples
    /// ```
    /// # fn demo(engine: &hamnava_audio::cohere::CohereChunkEngine) {
    /// assert!(engine.resident_models() <= 1);
    /// # }
    /// ```
    #[must_use]
    pub fn resident_models(&self) -> usize {
        usize::from(self.recognizer.is_some())
    }

    /// Whether a turn with `model` should try Cohere first.
    fn decodes_with_nano(&self, model: ModelId) -> bool {
        !self.fallback || model == ModelId::CohereNano
    }

    fn load(&mut self) -> Result<&mut CohereRecognizer, AudioError> {
        if self.recognizer.is_none() {
            self.assets.check_present()?;
            let recognizer = CohereRecognizer::load(&self.assets.verified_model()?)?;
            self.recognizer = Some(recognizer);
        }
        self.recognizer.as_mut().ok_or(AudioError::Worker)
    }

    fn decode_cohere(
        &mut self,
        samples: &[f32],
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<Transcript>, AudioError> {
        if cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        if super::is_silent(samples) {
            return Ok(None);
        }
        // Silence is trimmed by the rolling session, which has scored the
        // audio already; scoring it again here cost as much as half a decode.
        let language = self.language.clone();
        let recognizer = self.load()?;
        recognizer.set_language(language);
        let transcript = recognizer.transcribe_after(samples, prompt)?;
        if cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        Ok(transcript)
    }
}

impl ChunkEngine for CohereChunkEngine {
    fn prepare(&mut self, model: ModelId) -> Result<(), AudioError> {
        self.last_used = Instant::now();
        if !self.fallback {
            self.load()?;
            return self.whisper.load_vad();
        }
        self.cohere = self.decodes_with_nano(model)
            && match self.load() {
                Ok(_) => true,
                Err(AudioError::ModelMissing) => false,
                Err(err) => {
                    tracing::warn!(%err, "cohere model unavailable; using whisper");
                    false
                }
            };
        if self.cohere {
            self.whisper.load_vad()
        } else {
            self.whisper.preload(model)
        }
    }

    fn pace(&self) -> Pace {
        if !self.cohere {
            return Pace::Pauses;
        }
        match self.language.as_deref() {
            // Detection needs more than a short stretch to go by, and chunks
            // are joined with spaces, which Japanese and Chinese do not use.
            None | Some("ja" | "zh") => Pace::Whole,
            Some(_) => Pace::Eager,
        }
    }

    fn speech_probability(
        &mut self,
        state: &mut VadState,
        frame: &[f32],
    ) -> Result<f32, AudioError> {
        self.whisper.speech_probability(state, frame)
    }

    fn decode(
        &mut self,
        model: ModelId,
        samples: &[f32],
        prompt: &str,
        continuation: bool,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        self.last_used = Instant::now();
        let result = if self.cohere {
            self.decode_cohere(samples, prompt, cancel)
        } else {
            self.whisper
                .decode(model, samples, prompt, continuation, cancel)
        };
        self.last_used = Instant::now();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_net::NetClient;

    fn engine(root: &std::path::Path) -> CohereChunkEngine {
        let store = ModelStore::new(root.join("voice"), NetClient::shared().unwrap()).unwrap();
        CohereChunkEngine::new(CohereAssets::new(root.join("cohere")), Arc::new(store))
    }

    #[test]
    fn a_missing_cohere_model_leaves_the_turn_to_whisper() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = engine(directory.path());
        assert!(!engine.assets.is_present());
        // Whisper is not installed either, so its own error is what surfaces.
        assert!(matches!(
            engine.prepare(ModelId::BaseEnQ5),
            Err(AudioError::ModelMissing)
        ));
        assert!(!engine.cohere);
        assert_eq!(engine.resident_models(), 0);
    }

    #[test]
    fn a_picked_whisper_model_is_not_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = engine(directory.path());
        let pinned = super::super::CohereArtifact::pinned().unwrap();
        std::fs::create_dir(directory.path().join("cohere")).unwrap();
        std::fs::File::create(directory.path().join("cohere").join(pinned.name))
            .unwrap()
            .set_len(pinned.bytes)
            .unwrap();
        assert!(engine.assets.is_present());
        assert!(!engine.decodes_with_nano(ModelId::SmallEnQ5));
        assert!(engine.decodes_with_nano(ModelId::CohereNano));
        assert!(matches!(
            engine.prepare(ModelId::SmallEnQ5),
            Err(AudioError::ModelMissing)
        ));
        assert!(!engine.cohere);
    }

    #[test]
    fn nano_falls_back_to_whisper_base() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = engine(directory.path());
        assert!(matches!(
            engine.prepare(ModelId::CohereNano),
            Err(AudioError::ModelMissing)
        ));
        assert!(!engine.cohere);
    }

    #[test]
    fn without_a_fallback_a_missing_model_is_the_error() {
        let directory = tempfile::tempdir().unwrap();
        let store = ModelStore::new(directory.path().join("voice"), NetClient::shared().unwrap());
        let assets = CohereAssets::new(directory.path().join("cohere"));
        let mut engine = CohereChunkEngine::without_fallback(assets, Arc::new(store.unwrap()));
        assert!(matches!(
            engine.prepare(ModelId::BaseEnQ5),
            Err(AudioError::ModelMissing)
        ));
        assert!(engine.cohere);
    }

    #[test]
    fn only_known_spaced_languages_are_cut_into_chunks() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = engine(directory.path());
        assert_eq!(engine.pace(), Pace::Pauses);
        engine.cohere = true;
        assert_eq!(engine.pace(), Pace::Eager);
        for whole in [None, Some("ja"), Some("zh")] {
            engine.set_language(whole.map(str::to_owned));
            assert_eq!(engine.pace(), Pace::Whole);
        }
    }

    #[test]
    fn silence_is_settled_without_loading_a_model() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = engine(directory.path());
        let cancel = Arc::new(AtomicBool::new(false));
        let decoded = engine.decode(ModelId::BaseEnQ5, &vec![0.0; 16_000], "", false, &cancel);
        assert!(matches!(decoded, Ok(None)));
        assert_eq!(engine.resident_models(), 0);
    }

    #[test]
    fn a_cancelled_turn_decodes_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = engine(directory.path());
        engine.cohere = true;
        let cancel = Arc::new(AtomicBool::new(true));
        let decoded = engine.decode(ModelId::BaseEnQ5, &vec![0.5; 16_000], "", false, &cancel);
        assert!(matches!(decoded, Err(AudioError::Cancelled)));
        assert_eq!(engine.resident_models(), 0);
    }
}
