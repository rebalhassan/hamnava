use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use ndarray::{Array2, Array3};
use ort::Session;
use zeroize::Zeroize;

use crate::AudioError;

/// Samples Silero scores at a time on its 16-kHz path.
pub const FRAME: usize = 512;
/// Probability from which a frame counts as speech.
pub const SPEECH_THRESHOLD: f32 = 0.5;
/// Samples of the previous frame Silero wants in front of each new one.
const CONTEXT: usize = 64;

/// Recurrent voice-activity memory carried from one frame to the next; wiped on drop.
pub struct VadState {
    recurrent: Array3<f32>,
    input: Array2<f32>,
}

impl VadState {
    /// Creates the memory for the first frame of a recording.
    ///
    /// # Examples
    /// ```
    /// let _state = hamnava_audio::VadState::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self {
            recurrent: Array3::zeros((2, 1, 128)),
            input: Array2::zeros((1, CONTEXT + FRAME)),
        }
    }
}

impl Default for VadState {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for VadState {
    fn drop(&mut self) {
        if let Some(buffer) = self.input.as_slice_mut() {
            buffer.zeroize();
        }
        if let Some(buffer) = self.recurrent.as_slice_mut() {
            buffer.zeroize();
        }
    }
}

pub struct Vad {
    session: Session,
}

impl Vad {
    pub fn new(path: &Path) -> Result<Self, AudioError> {
        crate::ort_runtime::check_runtime()?;
        let session = Session::builder()
            .map_err(|_| AudioError::Transcription)?
            .with_intra_threads(1)
            .map_err(|_| AudioError::Transcription)?
            .commit_from_file(path)
            .map_err(|_| AudioError::Transcription)?;
        Ok(Self { session })
    }

    /// Returns the speech probability of the next frame, zero-padding a short one.
    pub fn frame(&self, state: &mut VadState, chunk: &[f32]) -> Result<f32, AudioError> {
        if chunk.len() > FRAME {
            return Err(AudioError::Transcription);
        }
        let buffer = state
            .input
            .as_slice_mut()
            .ok_or(AudioError::Transcription)?;
        buffer[CONTEXT..].fill(0.0);
        for (out, sample) in buffer[CONTEXT..].iter_mut().zip(chunk) {
            *out = *sample;
        }
        let sr = ndarray::arr0(16_000i64);
        let values = ort::inputs!["input" => state.input.view(), "state" => state.recurrent.view(), "sr" => sr.view()].map_err(|_| AudioError::Transcription)?;
        let output = self
            .session
            .run(values)
            .map_err(|_| AudioError::Transcription)?;
        let probability = output["output"]
            .try_extract_tensor::<f32>()
            .map_err(|_| AudioError::Transcription)?
            .iter()
            .next()
            .copied()
            .unwrap_or(0.0);
        let next = output["stateN"]
            .try_extract_tensor::<f32>()
            .map_err(|_| AudioError::Transcription)?;
        for (dst, src) in state.recurrent.iter_mut().zip(next.iter()) {
            *dst = *src;
        }
        let buffer = state
            .input
            .as_slice_mut()
            .ok_or(AudioError::Transcription)?;
        buffer.copy_within(FRAME.., 0);
        Ok(if probability.is_finite() {
            probability
        } else {
            0.0
        })
    }

    pub fn speech_range(
        &self,
        pcm: &[f32],
        cancel: &AtomicBool,
    ) -> Result<Option<std::ops::Range<usize>>, AudioError> {
        let mut state = VadState::new();
        let mut first = None;
        let mut last = 0;
        for (position, chunk) in pcm.chunks(FRAME).enumerate() {
            if cancel.load(Ordering::Acquire) {
                return Err(AudioError::Cancelled);
            }
            if self.frame(&mut state, chunk)? >= SPEECH_THRESHOLD {
                let offset = position.saturating_mul(FRAME);
                first.get_or_insert(offset);
                last = offset.saturating_add(chunk.len());
            }
        }
        Ok(first.map(|start: usize| {
            start.saturating_sub(4800)..last.saturating_add(4800).min(pcm.len())
        }))
    }
}
