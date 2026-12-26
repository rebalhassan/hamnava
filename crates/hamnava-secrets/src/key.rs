//! The secrets this crate manages, and the exact strings they are
//! stored under. `DESIGN_Core.md` §8.2 locks these string values;
//! `portal.restore_token` is read by M4 (`hamnava-vision` via
//! `hamnava-core`), `memory.db_key` is read by M5 (`hamnava-memory`).
//! Neither key name may be renamed by a later milestone.

/// One of the named secrets this crate manages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    /// The Anthropic API key entered in Settings.
    AnthropicApiKey,
    /// The API key for the user-configured OpenAI-compatible endpoint.
    OpenAiApiKey,
    /// Endpoint-bound credential envelope for the custom API provider.
    CustomApiKey,
    /// The independent `ElevenLabs` speech key entered in Settings.
    ElevenLabsApiKey,
    /// `SQLCipher`'s database encryption key. Generated on first use by
    /// `hamnava-memory` (M5), not by this crate.
    MemoryDbKey,
    /// The `ScreenCast` portal's `restore_token`, letting M4's capture
    /// re-use the user's one-time consent grant across sessions.
    PortalRestoreToken,
    /// JSON environment values for local MCP servers.
    McpEnv,
    /// Hamnava account access and refresh tokens, stored as JSON.
    AccountSession,
    /// The user's own Tavily key for agents' web search.
    TavilyApiKey,
    /// The user's Notion sign-in, stored as JSON.
    NotionSession,
}

impl SecretKey {
    /// The exact string this key is stored under in the platform secret
    /// service, per `DESIGN_Core.md` §8.2. Permanent once a milestone
    /// starts writing under it.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_secrets::SecretKey;
    ///
    /// assert_eq!(SecretKey::AnthropicApiKey.as_str(), "provider.anthropic.api_key");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AnthropicApiKey => "provider.anthropic.api_key",
            Self::OpenAiApiKey => "provider.openai.api_key",
            Self::CustomApiKey => "provider.custom_api.credential",
            Self::ElevenLabsApiKey => "provider.elevenlabs.api_key",
            Self::MemoryDbKey => "memory.db_key",
            Self::PortalRestoreToken => "portal.restore_token",
            Self::McpEnv => "mcp.env",
            Self::AccountSession => "account.session",
            Self::TavilyApiKey => "search.tavily.api_key",
            Self::NotionSession => "connector.notion.session",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevenlabs_key_is_isolated_from_existing_secrets() {
        use crate::{NullSecretStore, Secret, SecretStore};
        let store = NullSecretStore::new();
        store
            .set(SecretKey::AnthropicApiKey, &Secret::new("llm-test".into()))
            .unwrap();
        store
            .set(
                SecretKey::ElevenLabsApiKey,
                &Secret::new("speech-test".into()),
            )
            .unwrap();
        assert_eq!(
            SecretKey::ElevenLabsApiKey.as_str(),
            "provider.elevenlabs.api_key"
        );
        assert_eq!(
            store
                .get(SecretKey::ElevenLabsApiKey)
                .unwrap()
                .unwrap()
                .expose(),
            "speech-test"
        );
        store.delete(SecretKey::ElevenLabsApiKey).unwrap();
        assert!(store.get(SecretKey::ElevenLabsApiKey).unwrap().is_none());
        assert_eq!(
            store
                .get(SecretKey::AnthropicApiKey)
                .unwrap()
                .unwrap()
                .expose(),
            "llm-test"
        );
    }

    #[test]
    fn account_session_key_is_stable() {
        assert_eq!(SecretKey::AccountSession.as_str(), "account.session");
        assert_eq!(SecretKey::TavilyApiKey.as_str(), "search.tavily.api_key");
        assert_eq!(
            SecretKey::NotionSession.as_str(),
            "connector.notion.session"
        );
    }

    #[test]
    fn as_str_matches_the_locked_key_names() {
        assert_eq!(
            SecretKey::AnthropicApiKey.as_str(),
            "provider.anthropic.api_key"
        );
        assert_eq!(SecretKey::OpenAiApiKey.as_str(), "provider.openai.api_key");
        assert_eq!(SecretKey::MemoryDbKey.as_str(), "memory.db_key");
        assert_eq!(
            SecretKey::PortalRestoreToken.as_str(),
            "portal.restore_token"
        );
    }
}
