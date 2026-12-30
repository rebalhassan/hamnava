use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::{
    models::ModelStore, vad::Vad, AudioError, ChunkEngine, ModelId, SensitivePcm, VadState,
};

/// Whisper returns nothing at all for clips barely over a second or shorter.
const MIN_WHISPER_SAMPLES: usize = 17_600;

/// A local transcript awaiting explicit review.
pub struct Transcript {
    /// Plain text, never logged.
    pub text: String,
    /// Average non-special token probability.
    pub confidence: f32,
}

/// Worker-owned local transcription resources (one Whisper model maximum).
pub struct Transcriber {
    store: Arc<ModelStore>,
    context: Option<(ModelId, WhisperContext)>,
    vad: Option<Vad>,
    last_used: Instant,
}

impl Transcriber {
    /// Creates unloaded resources without network activity.
    #[must_use]
    pub fn new(store: Arc<ModelStore>) -> Self {
        privacy_ffi::quiet_logs();
        Self {
            store,
            context: None,
            vad: None,
            last_used: Instant::now(),
        }
    }

    /// Transcribes consumed, zeroizing PCM; returns None for silence.
    ///
    /// # Errors
    /// Returns cancellation, integrity, missing-model or sanitized backend failures.
    pub fn transcribe(
        &mut self,
        model: ModelId,
        pcm: SensitivePcm,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        let result = self.decode(model, pcm.samples(), "", false, &cancel);
        // Wipe PCM before returning; no per-utterance WhisperState is retained.
        drop(pcm);
        drop(cancel);
        result
    }

    /// Loads VAD and Whisper ahead of use so release-to-text skips hashing and loading.
    ///
    /// # Errors
    /// Returns integrity, missing-model or backend load failures.
    pub fn preload(&mut self, model: ModelId) -> Result<(), AudioError> {
        self.load_vad()?;
        self.load_context(model)?;
        self.last_used = Instant::now();
        Ok(())
    }

    pub(crate) fn load_vad(&mut self) -> Result<(), AudioError> {
        if self.vad.is_none() {
            self.vad = Some(Vad::new(&self.store.verified_vad_path()?)?);
        }
        self.last_used = Instant::now();
        Ok(())
    }

    fn load_context(&mut self, model: ModelId) -> Result<(), AudioError> {
        let model = model.whisper();
        if self.context.as_ref().map(|(id, _)| *id) != Some(model) {
            self.context = None; // release the old model BEFORE loading the new one.
            let path = self.store.verified_path(model)?;
            let mut params = WhisperContextParameters::default();
            params.use_gpu(false);
            let context = WhisperContext::new_with_params(
                path.to_str().ok_or(AudioError::ModelMissing)?,
                params,
            )
            .map_err(|_| AudioError::Transcription)?;
            self.context = Some((model, context));
        }
        Ok(())
    }

    fn decode_speech(
        &mut self,
        model: ModelId,
        samples: &[f32],
        prompt: &str,
        continuation: bool,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        if cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        if samples.iter().all(|value| value.abs() < 0.000_001) {
            return Ok(None);
        }
        self.load_vad()?;
        let vad = self.vad.as_ref().ok_or(AudioError::Transcription)?;
        let Some(range) = vad.speech_range(samples, cancel)? else {
            return Ok(None);
        };
        self.load_context(model)?;
        if cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        let (_, context) = self.context.as_ref().ok_or(AudioError::Transcription)?;
        let mut state = context
            .create_state()
            .map_err(|_| AudioError::Transcription)?;
        // Not set_initial_prompt: it leaks its copy of the text for the life of the process.
        // Whisper tokenizes that text the same way. No token is shorter than a byte, and
        // context is optional, so a prompt that fails to tokenize is left out.
        let prompt_tokens = context.tokenize(prompt, prompt.len()).unwrap_or_default();
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("en"));
        params.set_translate(false);
        params.set_no_context(true);
        if !prompt_tokens.is_empty() {
            params.set_tokens(&prompt_tokens);
        }
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
        params.set_n_threads(i32::try_from(threads).unwrap_or(2));
        privacy_ffi::attach_abort(&mut params, cancel);
        let audio = samples.get(range).ok_or(AudioError::Transcription)?;
        // The last word after a pause can be that short. A whole short utterance keeps its
        // existing treatment.
        let padded =
            (continuation && audio.len() < MIN_WHISPER_SAMPLES).then(|| pad_with_silence(audio));
        let audio = padded.as_ref().map_or(audio, SensitivePcm::samples);
        params.set_audio_ctx(audio_ctx(audio.len()));
        let output = state.full(params, audio);
        if cancel.load(Ordering::Acquire) {
            return Err(AudioError::Cancelled);
        }
        output.map_err(|_| AudioError::Transcription)?;
        let mut text = String::new();
        let mut probability = 0.0f64;
        let mut count = 0u32;
        for segment in 0..state
            .full_n_segments()
            .map_err(|_| AudioError::Transcription)?
        {
            text.push_str(
                &state
                    .full_get_segment_text(segment)
                    .map_err(|_| AudioError::Transcription)?,
            );
            for token in 0..state
                .full_n_tokens(segment)
                .map_err(|_| AudioError::Transcription)?
            {
                if state
                    .full_get_token_id(segment, token)
                    .map_err(|_| AudioError::Transcription)?
                    < context.token_eot()
                {
                    let p = state
                        .full_get_token_prob(segment, token)
                        .map_err(|_| AudioError::Transcription)?;
                    if p.is_finite() {
                        probability += f64::from(p.clamp(0.0, 1.0));
                        count = count.saturating_add(1);
                    }
                }
            }
        }
        let text = text.trim().to_owned();
        if text.is_empty() || matches!(text.as_str(), "[BLANK_AUDIO]" | "[Silence]" | "[silence]") {
            return Ok(None);
        }
        #[allow(clippy::cast_possible_truncation)] // normalized probability is bounded in [0,1].
        let confidence = if count == 0 {
            0.0
        } else {
            (probability / f64::from(count)) as f32
        };
        Ok(Some(Transcript { text, confidence }))
    }

    /// Unloads both Whisper and VAD session resources.
    pub fn unload(&mut self) {
        self.context = None;
        self.vad = None;
    }

    /// Releases resources after the 120-second idle deadline.
    pub fn unload_if_idle(&mut self, now: Instant) {
        if now.saturating_duration_since(self.last_used) >= Duration::from_secs(120) {
            self.unload();
        }
    }

    /// Number of resident Whisper contexts, for lifecycle verification.
    #[must_use]
    pub fn resident_contexts(&self) -> usize {
        usize::from(self.context.is_some())
    }
}

impl ChunkEngine for Transcriber {
    fn prepare(&mut self, model: ModelId) -> Result<(), AudioError> {
        self.preload(model)
    }

    fn speech_probability(
        &mut self,
        state: &mut VadState,
        frame: &[f32],
    ) -> Result<f32, AudioError> {
        self.load_vad()?;
        let vad = self.vad.as_ref().ok_or(AudioError::Transcription)?;
        vad.frame(state, frame)
    }

    fn decode(
        &mut self,
        model: ModelId,
        samples: &[f32],
        prompt: &str,
        continuation: bool,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<Transcript>, AudioError> {
        let result = self.decode_speech(model, samples, prompt, continuation, cancel);
        self.last_used = Instant::now();
        result
    }
}

/// Copies a short clip into a wiped-on-drop buffer long enough for Whisper to accept.
fn pad_with_silence(audio: &[f32]) -> SensitivePcm {
    let mut padded = SensitivePcm::new(MIN_WHISPER_SAMPLES);
    let copied = padded.push(audio);
    padded.push(&vec![0.0; MIN_WHISPER_SAMPLES.saturating_sub(copied)]);
    padded
}

/// Encoder frames for `samples` of 16 kHz audio (50 per second) plus headroom.
/// Whisper otherwise encodes a fixed 30 s window, so short clips paid for 30 s.
fn audio_ctx(samples: usize) -> i32 {
    let frames = (samples / 320).saturating_add(128).min(1500);
    i32::try_from(frames).unwrap_or(1500)
}

#[cfg(test)]
mod tests {
    use super::{audio_ctx, pad_with_silence, MIN_WHISPER_SAMPLES};

    #[test]
    fn padding_keeps_the_clip_and_fills_with_silence() {
        let padded = pad_with_silence(&vec![0.5; 8_000]);
        assert_eq!(padded.samples().len(), MIN_WHISPER_SAMPLES);
        assert_eq!(padded.samples()[..8_000], vec![0.5; 8_000]);
        assert!(padded.samples()[8_000..].iter().all(|value| *value == 0.0));
    }

    #[test]
    fn audio_ctx_scales_with_length_and_caps_at_full_window() {
        assert_eq!(audio_ctx(0), 128);
        assert_eq!(audio_ctx(16_000 * 3), 278);
        assert_eq!(audio_ctx(16_000 * 60), 1500);
    }
}

// whisper-rs 0.13's "safe" abort wrapper has incorrect erased-pointer ownership.
// Use its raw API narrowly with a live AtomicBool, never its unsound closure shim.
#[allow(unsafe_code)]
mod privacy_ffi {
    use std::ffi::{c_char, c_void};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Once,
    };
    use whisper_rs::FullParams;

    /// # Safety
    /// `user_data` is a live, aligned `AtomicBool` for the entire synchronous full call.
    unsafe extern "C" fn cancelled(user_data: *mut c_void) -> bool {
        if user_data.is_null() {
            return true;
        }
        // SAFETY: attach_abort passes Arc::as_ptr, and its owning Arc outlives full().
        unsafe { (*user_data.cast::<AtomicBool>()).load(Ordering::Acquire) }
    }

    const extern "C" fn discard_log(
        _: whisper_rs::whisper_rs_sys::ggml_log_level,
        _: *const c_char,
        _: *mut c_void,
    ) {
    }

    pub(super) fn quiet_logs() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // SAFETY: static C-compatible callback never dereferences input, panics or unwinds.
            unsafe {
                whisper_rs::set_log_callback(Some(discard_log), std::ptr::null_mut());
            }
        });
    }

    pub(super) fn attach_abort(params: &mut FullParams<'_, '_>, cancel: &Arc<AtomicBool>) {
        // SAFETY: callback accesses only AtomicBool, whose owning Arc stays alive until
        // synchronous inference and all internal callbacks have returned. No mutable alias.
        unsafe {
            params.set_abort_callback(Some(cancelled));
            params.set_abort_callback_user_data(Arc::as_ptr(cancel).cast_mut().cast::<c_void>());
        }
    }
}
