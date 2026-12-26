//! Bridges the Hamnava account to the credits voice provider and to web
//! search through the proxy.
use std::sync::Arc;

use hamnava_account::{AccountClient, AccountError};
use hamnava_audio::{tts::CreditsAuth, TtsError};
use hamnava_secrets::Secret;

/// Supplies the signed-in account's token to `CreditsVoiceProvider`.
pub struct AccountCreditsAuth(pub Arc<AccountClient>);

#[async_trait::async_trait]
impl CreditsAuth for AccountCreditsAuth {
    async fn bearer(&self) -> Result<Secret, TtsError> {
        self.0.access_token().await.map_err(|error| match error {
            AccountError::SignedOut => TtsError::CreditsSignedOut,
            _ => TtsError::Network,
        })
    }

    fn voice_url(&self) -> String {
        self.0.voice_url()
    }
}

/// Supplies the signed-in account's token to search through the proxy.
pub struct AccountSearchAuth(pub Arc<AccountClient>);

#[async_trait::async_trait]
impl hamnava_tools::search::SearchAuth for AccountSearchAuth {
    async fn bearer(&self) -> Result<zeroize::Zeroizing<String>, hamnava_tools::ToolsError> {
        let token = self.0.access_token().await.map_err(|error| {
            hamnava_tools::ToolsError::Unsupported(
                match error {
                    AccountError::SignedOut => "Sign in to Hamnava to search with credits.",
                    _ => "Hamnava's search could not be reached.",
                }
                .to_owned(),
            )
        })?;
        Ok(zeroize::Zeroizing::new(token.expose().to_owned()))
    }
}
