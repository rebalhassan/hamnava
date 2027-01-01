//! Local English voice input and independently configured cloud speech output.
#![deny(unsafe_code, unsafe_op_in_unsafe_fn)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

#[cfg(feature = "capture")]
mod capture;
#[cfg(feature = "cohere")]
pub mod cohere;
mod config;
pub mod models;
#[cfg(feature = "output")]
pub mod output;
pub mod pitch;
pub mod tts;
pub use tts::{TtsConfig, TtsError};
#[cfg(feature = "inference")]
mod ort_runtime;
#[cfg(feature = "inference")]
mod rolling;
#[cfg(feature = "inference")]
mod stt;
#[cfg(feature = "inference")]
mod vad;
#[cfg(feature = "inference")]
pub use rolling::{ChunkEngine, Pace, RollingTranscript};
#[cfg(feature = "inference")]
pub use stt::{Transcriber, Transcript};
#[cfg(feature = "inference")]
pub use vad::VadState;
mod error;
mod pcm;
#[cfg(any(feature = "capture", test))]
mod resample;

#[cfg(feature = "capture")]
pub use capture::streaming::{CaptureStop, PcmBlock, PcmEvent, PcmReceiver, StreamingCapture};
#[cfg(feature = "capture")]
pub use capture::Capture;
pub use config::{ModelId, VoiceConfig, VoiceMode};
pub use error::AudioError;
#[cfg(feature = "test-observers")]
pub use pcm::PcmProbe;
pub use pcm::SensitivePcm;

/// Target sample rate for local STT.
pub const SAMPLE_RATE: u32 = 16_000;
/// Maximum samples in one sixty-second utterance.
pub const MAX_SAMPLES: usize = 960_000;
