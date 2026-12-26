use serde::{Deserialize, Serialize};

/// English-only model selection.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelId {
    /// Lightweight base English model.
    #[default]
    BaseEnQ5,
    /// Higher-accuracy small English model.
    SmallEnQ5,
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

/// Persisted voice settings (installation is always explicit).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceConfig {
    /// Whether voice input is available.
    pub enabled: bool,
    /// Global voice shortcut, distinct from chat/snip.
    pub hotkey: String,
    /// Hold or toggle behavior.
    pub mode: VoiceMode,
    /// Installed model to use.
    pub model: ModelId,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hotkey: "Ctrl+Alt+Space".to_owned(),
            mode: VoiceMode::Hold,
            model: ModelId::BaseEnQ5,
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
        assert_eq!(config.model, ModelId::BaseEnQ5);
    }
}
