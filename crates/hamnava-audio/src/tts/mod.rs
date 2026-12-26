//! Independent cloud speech configuration and errors.
mod config;
#[cfg(feature = "tts")]
mod credits;
#[cfg(feature = "tts")]
mod elevenlabs;
#[cfg(feature = "tts")]
pub use credits::{CreditsAuth, CreditsVoiceProvider, CREDITS_VOICE_ID};
#[cfg(feature = "tts")]
pub use elevenlabs::{ElevenLabsProvider, PcmStream, TtsProvider, VoiceChoice, VoicePage};
#[cfg(feature = "tts")]
mod socket;
#[cfg(feature = "tts")]
pub use socket::SpeechSocket;
mod error;
#[cfg(feature = "tts")]
mod text;
#[cfg(feature = "tts")]
pub use text::{SpokenText, VoiceId};

pub use config::TtsConfig;
pub use error::TtsError;
