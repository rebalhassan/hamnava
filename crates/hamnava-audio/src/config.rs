use serde::{Deserialize, Serialize};

/// Voice input model selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelId {
    /// Transcribe 2 Nano: 14 languages. Its runtime is only built for Windows.
    CohereNano,
    /// Lightweight base English model.
    BaseEnQ5,
    /// Higher-accuracy small English model.
    SmallEnQ5,
}

impl ModelId {
    /// The model to install when nobody has picked one.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::{ModelId, VoiceConfig};
    /// assert_eq!(VoiceConfig::default().model, ModelId::recommended());
    /// ```
    #[must_use]
    pub const fn recommended() -> Self {
        if cfg!(windows) {
            Self::CohereNano
        } else {
            Self::BaseEnQ5
        }
    }

    /// The Whisper model to use when this one can't run.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::ModelId;
    /// assert_eq!(ModelId::CohereNano.whisper(), ModelId::BaseEnQ5);
    /// assert_eq!(ModelId::SmallEnQ5.whisper(), ModelId::SmallEnQ5);
    /// ```
    #[must_use]
    pub const fn whisper(self) -> Self {
        match self {
            Self::CohereNano => Self::BaseEnQ5,
            whisper => whisper,
        }
    }
}

/// Recording shortcut behavior.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMode {
    /// Record while the shortcut is held.
    #[default]
    Hold,
    /// Alternate start and stop on shortcut presses.
    Toggle,
}

/// Persisted voice settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceConfig {
    /// Whether voice input is available.
    pub enabled: bool,
    /// Global voice shortcut, distinct from chat/snip.
    pub hotkey: String,
    /// Hold or toggle behavior.
    pub mode: VoiceMode,
    /// Model to use once it is installed.
    pub model: ModelId,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hotkey: "Ctrl+Alt+Space".to_owned(),
            mode: VoiceMode::Hold,
            model: ModelId::recommended(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_are_lightweight_and_hold_to_talk() {
        let config = VoiceConfig::default();
        assert!(config.enabled);
        assert_eq!(config.hotkey, "Ctrl+Alt+Space");
        assert_eq!(config.mode, VoiceMode::Hold);
        assert_eq!(config.model, ModelId::recommended());
    }

    #[test]
    fn recommended_model_fits_the_platform() {
        let expected = if cfg!(windows) {
            ModelId::CohereNano
        } else {
            ModelId::BaseEnQ5
        };
        assert_eq!(ModelId::recommended(), expected);
        assert_eq!(VoiceConfig::default().model, expected);
    }

    #[test]
    fn old_configs_keep_their_model() {
        let saved = |model: &str| -> ModelId {
            let config = serde_json::json!({ "model": model });
            serde_json::from_value::<VoiceConfig>(config).unwrap().model
        };
        assert_eq!(saved("small_en_q5"), ModelId::SmallEnQ5);
        assert_eq!(saved("base_en_q5"), ModelId::BaseEnQ5);
        assert_eq!(saved("cohere_nano"), ModelId::CohereNano);
    }

    #[test]
    fn only_nano_is_swapped_for_a_whisper_model() {
        assert_eq!(ModelId::CohereNano.whisper(), ModelId::BaseEnQ5);
        assert_eq!(ModelId::BaseEnQ5.whisper(), ModelId::BaseEnQ5);
        assert_eq!(ModelId::SmallEnQ5.whisper(), ModelId::SmallEnQ5);
    }
}
