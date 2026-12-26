//! Offline Cohere Transcribe 2 through transcribe.cpp.
//!
//! The model is not streaming. Dictation and Ask voice input decode each
//! stretch that ends in a pause while the recording continues, and the last
//! one as soon as the speaker falls quiet (`CohereChunkEngine`).

mod assets;
#[cfg(feature = "inference")]
mod chunks;
#[cfg(feature = "inference")]
pub use chunks::CohereChunkEngine;
#[cfg(all(feature = "capture", feature = "inference"))]
mod mic;
#[cfg(all(feature = "capture", feature = "inference"))]
pub use mic::{CohereMicSession, CohereMicWorker};

pub use assets::{CohereArtifact, CohereAssets, VerifiedCohereModel};

use transcribe_cpp::{
    Feature, Model, RunOptions, Session, SessionOptions, TimestampKind, TranscriptStyle,
};

use crate::{AudioError, MAX_SAMPLES};

/// Peak amplitude below which a take counts as silence (about -46 dBFS).
const SILENCE_PEAK: f32 = 0.005;

/// Confidence given to text the model returns without token probabilities.
///
/// Dictation already types this model's text with no review step.
#[cfg(feature = "inference")]
const UNSCORED_CONFIDENCE: f32 = 1.0;

/// Upper bound on decode threads; more only adds synchronisation cost.
const MAX_THREADS: usize = 6;

/// Languages the pinned model transcribes, as ISO 639-1 codes.
pub const LANGUAGES: [&str; 14] = [
    "en", "ar", "de", "el", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

/// Performance knobs for the recognizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CohereTuning {
    /// CPU threads; `0` lets the library size the pool.
    pub threads: i32,
    /// Speculative-decode draft length; `-1` is the model default, `0` disables.
    pub spec_drafts: i32,
}

impl Default for CohereTuning {
    /// Half the logical CPUs, at most six.
    ///
    /// The library's own pool also spreads onto hybrid CPUs' efficiency cores,
    /// which made short takes ~1.5x slower and erratic on an i7-12800H.
    fn default() -> Self {
        let logical = std::thread::available_parallelism().map_or(2, std::num::NonZeroUsize::get);
        Self {
            threads: i32::try_from(decode_threads(logical)).unwrap_or(1),
            spec_drafts: -1,
        }
    }
}

const fn decode_threads(logical: usize) -> usize {
    let half = logical / 2;
    if half == 0 {
        1
    } else if half > MAX_THREADS {
        MAX_THREADS
    } else {
        half
    }
}

/// Thread-owned recognizer holding one loaded model and one decode session.
pub struct CohereRecognizer {
    session: Session,
    options: RunOptions,
    /// Whether the model takes earlier text as context for the next stretch.
    #[cfg(feature = "inference")]
    takes_context: bool,
}

impl CohereRecognizer {
    /// Reports whether this build links the native recognizer.
    ///
    /// # Examples
    /// ```
    /// assert!(hamnava_audio::cohere::CohereRecognizer::runtime_available());
    /// ```
    #[must_use]
    pub const fn runtime_available() -> bool {
        true
    }

    /// Loads a verified model without making network requests.
    ///
    /// # Errors
    /// Returns [`AudioError::Transcription`] if the native runtime rejects the file.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_audio::cohere::{CohereAssets, CohereRecognizer};
    /// let model = CohereAssets::new("models".into()).verified_model()?;
    /// let _recognizer = CohereRecognizer::load(&model)?;
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn load(model: &VerifiedCohereModel) -> Result<Self, AudioError> {
        Self::load_unverified(model.path())
    }

    /// Loads any transcribe.cpp GGUF without the pinned-hash check.
    ///
    /// Intended for benchmarks that compare quantizations or model sizes.
    ///
    /// # Errors
    /// Returns [`AudioError::Transcription`] if the native runtime rejects the file.
    ///
    /// # Examples
    /// ```no_run
    /// let _recognizer = hamnava_audio::cohere::CohereRecognizer::load_unverified(
    ///     std::path::Path::new("cohere-transcribe-2.0-nano-Q8_0.gguf"),
    /// )?;
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn load_unverified(path: &std::path::Path) -> Result<Self, AudioError> {
        Self::load_tuned(path, CohereTuning::default())
    }

    /// Loads any transcribe.cpp GGUF with explicit performance knobs.
    ///
    /// # Errors
    /// Returns [`AudioError::Transcription`] if the native runtime rejects the file.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_audio::cohere::{CohereRecognizer, CohereTuning};
    /// let tuning = CohereTuning { threads: 6, ..CohereTuning::default() };
    /// let _recognizer = CohereRecognizer::load_tuned(std::path::Path::new("m.gguf"), tuning)?;
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn load_tuned(path: &std::path::Path, tuning: CohereTuning) -> Result<Self, AudioError> {
        let model = Model::load(path).map_err(|error| {
            tracing::warn!(kind = ?error.kind(), "cohere model failed to load");
            AudioError::Transcription
        })?;
        let transcript_style = if model.supports(Feature::TranscriptStyle) {
            TranscriptStyle::Clean
        } else {
            TranscriptStyle::Default
        };
        #[cfg(feature = "inference")]
        let takes_context = model.supports(Feature::ContextPrompt);
        let options = RunOptions {
            language: Some("en".to_owned()),
            timestamps: TimestampKind::None,
            transcript_style,
            spec_k_drafts: tuning.spec_drafts,
            ..RunOptions::default()
        };
        let session_options = SessionOptions {
            n_threads: tuning.threads,
            ..SessionOptions::default()
        };
        let session = model.session_with(&session_options).map_err(|error| {
            tracing::warn!(kind = ?error.kind(), "cohere session failed to start");
            AudioError::Transcription
        })?;
        Ok(Self {
            session,
            options,
            #[cfg(feature = "inference")]
            takes_context,
        })
    }

    /// Chooses the spoken language for later takes; `None` lets the model detect it.
    ///
    /// Detection is less accurate on clips shorter than about four seconds. New
    /// recognizers expect English.
    ///
    /// # Examples
    /// ```no_run
    /// # fn demo(mut recognizer: hamnava_audio::cohere::CohereRecognizer) {
    /// recognizer.set_language(Some("fr".to_owned()));
    /// # }
    /// ```
    pub fn set_language(&mut self, language: Option<String>) {
        self.options.language = language;
    }

    /// Transcribes one complete utterance of 16 kHz mono PCM.
    ///
    /// Returns `None` for empty or near-silent audio and for an empty transcript.
    ///
    /// # Errors
    /// Returns [`AudioError::Format`] for out-of-range or overlong PCM and
    /// [`AudioError::Transcription`] on native failure.
    ///
    /// # Examples
    /// ```no_run
    /// # fn demo(mut recognizer: hamnava_audio::cohere::CohereRecognizer) -> Result<(), hamnava_audio::AudioError> {
    /// assert_eq!(recognizer.transcribe(&[0.0; 16_000])?, None);
    /// # Ok(()) }
    /// ```
    pub fn transcribe(&mut self, pcm: &[f32]) -> Result<Option<String>, AudioError> {
        Ok(self
            .run(pcm, None)?
            .map(|transcript| transcript.text.trim().to_owned()))
    }

    /// Transcribes a stretch of a longer recording, given the words that came before it.
    ///
    /// Confidence is the mean token probability, or [`UNSCORED_CONFIDENCE`] when
    /// the model reports none.
    #[cfg(feature = "inference")]
    pub(crate) fn transcribe_after(
        &mut self,
        pcm: &[f32],
        earlier: &str,
    ) -> Result<Option<crate::Transcript>, AudioError> {
        let context = (self.takes_context && !earlier.is_empty()).then(|| earlier.to_owned());
        Ok(self.run(pcm, context)?.map(|transcript| crate::Transcript {
            confidence: confidence(&transcript.tokens),
            text: transcript.text.trim().to_owned(),
        }))
    }

    fn run(
        &mut self,
        pcm: &[f32],
        context: Option<String>,
    ) -> Result<Option<transcribe_cpp::Transcript>, AudioError> {
        if pcm.len() > MAX_SAMPLES || pcm.iter().any(|sample| !(-1.0..=1.0).contains(sample)) {
            return Err(AudioError::Format);
        }
        if is_silent(pcm) {
            return Ok(None);
        }
        self.options.prompt = context;
        let transcript = self.session.run(pcm, &self.options).map_err(|error| {
            tracing::warn!(kind = ?error.kind(), "cohere transcription failed");
            AudioError::Transcription
        })?;
        Ok((!transcript.text.trim().is_empty()).then_some(transcript))
    }
}

/// Mean probability of the scored tokens.
#[cfg(feature = "inference")]
fn confidence(tokens: &[transcribe_cpp::Token]) -> f32 {
    let scored = tokens.iter().filter(|token| token.p.is_finite());
    let (sum, count) = scored.fold((0.0_f64, 0_u32), |(sum, count), token| {
        (
            sum + f64::from(token.p.clamp(0.0, 1.0)),
            count.saturating_add(1),
        )
    });
    if count == 0 {
        return UNSCORED_CONFIDENCE;
    }
    #[allow(clippy::cast_possible_truncation)] // A mean of values in [0, 1].
    let mean = (sum / f64::from(count)) as f32;
    mean
}

fn is_silent(pcm: &[f32]) -> bool {
    pcm.iter().all(|sample| sample.abs() < SILENCE_PEAK)
}

#[cfg(test)]
mod tests {
    use super::{decode_threads, is_silent};

    #[test]
    fn dictation_uses_half_the_cpus_capped_at_six() {
        assert_eq!(decode_threads(1), 1);
        assert_eq!(decode_threads(8), 4);
        assert_eq!(decode_threads(12), 6);
        assert_eq!(decode_threads(20), 6);
    }

    #[test]
    fn dictation_treats_empty_and_quiet_audio_as_silence() {
        assert!(is_silent(&[]));
        assert!(is_silent(&[0.001; 1_600]));
        assert!(!is_silent(&[0.0, 0.2, 0.0]));
    }
}
