use serde::{Deserialize, Serialize};

/// Independent persisted speech-output preferences; defaults do not grant cloud consent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TtsConfig {
    /// Automatically speak eligible future replies once setup is complete.
    pub enabled: bool,
    /// Explicitly selected `ElevenLabs` voice; never selected automatically.
    pub voice_id: Option<String>,
    /// The selected voice's display name, kept so settings can show it without
    /// fetching the catalogue. Plain text from `ElevenLabs`; cleared with the id.
    pub voice_name: Option<String>,
    /// Whether the independent `ElevenLabs` disclosure was acknowledged.
    pub disclosure_acknowledged: bool,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            voice_id: None,
            voice_name: None,
            disclosure_acknowledged: false,
        }
    }
}
