//! Ties configuration and the secrets backend to concrete `Provider`
//! instances, and is where §8.2's "no keychain → no cloud providers"
//! rule is enforced. See `DESIGN_Core.md` §8.2/§8.5.

use std::sync::Arc;

use hamnava_net::{NetClient, NetPolicy};
use hamnava_secrets::SecretStore;

use crate::anthropic::AnthropicProvider;
use crate::custom_api::{CustomApiConfig, CustomApiProvider};
use crate::error::ProviderError;
use crate::ollama::OllamaProvider;
use crate::openai_compat::OpenAiCompatProvider;
use crate::provider::Provider;
use crate::types::ProviderId;

/// Plain-scalar settings for the three backends. `hamnava-core`'s Task
/// 12 builds one from its own `Config` — this type exists so
/// `hamnava-llm` never needs to know `hamnava_core::Config`'s shape.
#[derive(Debug, Clone)]
pub struct ProviderSettings {
    /// Ollama server base URL (e.g. `http://127.0.0.1:11434`).
    pub ollama_endpoint: String,
    /// Ollama model tag (e.g. `llama3.1:8b`).
    pub ollama_model: String,
    /// Anthropic model id (e.g. `claude-opus-5`).
    pub anthropic_model: String,
    /// Already-lowercased `output_config.effort` value.
    pub anthropic_effort: String,
    /// User-configured OpenAI-compatible base URL, no trailing path.
    pub openai_compat_base_url: String,
    /// User-configured OpenAI-compatible model id.
    pub openai_compat_model: String,
    /// Request the `OpenAI` priority tier for faster replies.
    pub openai_compat_fast: bool,
    /// `reasoning_effort` value to request, or `None` to leave it unset.
    pub openai_compat_effort: Option<&'static str>,
    /// Declarative custom endpoint settings, without credentials.
    pub custom_api: CustomApiConfig,
}

/// Holds one constructed instance of each of the three backends and
/// tracks which one is active.
///
/// Construction is cheap (no I/O — each backend's own `new` just stores
/// settings), so all three are built eagerly rather than lazily
/// per-request.
pub struct ProviderRegistry {
    ollama: Arc<OllamaProvider>,
    anthropic: Arc<AnthropicProvider>,
    openai_compat: Arc<OpenAiCompatProvider>,
    custom_api: Arc<CustomApiProvider>,
    credits: Option<Arc<AnthropicProvider>>,
    secrets: Arc<dyn SecretStore>,
    active: ProviderId,
    /// Test-only backend substitutions — see [`Self::with_override`].
    /// Always empty outside tests, since nothing else can construct one.
    #[cfg(any(test, feature = "testing"))]
    ollama_override: Option<Arc<dyn Provider>>,
    #[cfg(any(test, feature = "testing"))]
    anthropic_override: Option<Arc<dyn Provider>>,
    #[cfg(any(test, feature = "testing"))]
    openai_compat_override: Option<Arc<dyn Provider>>,
    #[cfg(any(test, feature = "testing"))]
    custom_api_override: Option<Arc<dyn Provider>>,
    #[cfg(any(test, feature = "testing"))]
    credits_override: Option<Arc<dyn Provider>>,
}

impl ProviderRegistry {
    /// Builds all three backends from `settings` and `secrets`, with
    /// `initial` as the initially-selected provider.
    #[must_use]
    pub fn new(
        settings: ProviderSettings,
        initial: ProviderId,
        net: Arc<NetClient>,
        policy: Arc<NetPolicy>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let ollama = Arc::new(OllamaProvider::new(
            settings.ollama_endpoint,
            settings.ollama_model,
            Arc::clone(&net),
            Arc::clone(&policy),
        ));
        let anthropic = Arc::new(AnthropicProvider::new(
            settings.anthropic_model,
            settings.anthropic_effort,
            Arc::clone(&net),
            Arc::clone(&policy),
            Arc::clone(&secrets),
        ));
        let openai_compat = Arc::new(
            OpenAiCompatProvider::new(
                settings.openai_compat_base_url,
                settings.openai_compat_model,
                settings.openai_compat_fast,
                Arc::clone(&net),
                policy,
                Arc::clone(&secrets),
            )
            .with_effort(settings.openai_compat_effort),
        );

        let credits = hamnava_account::Project::from_build().and_then(|project| {
            let account = hamnava_account::AccountClient::new(
                project,
                Arc::clone(&net),
                Arc::clone(&secrets),
            )
            .ok()?;
            let account = Arc::new(account);
            let policy = Arc::new(NetPolicy::custom_endpoint(&account.proxy_url()).ok()?);
            Some(Arc::new(AnthropicProvider::credits(
                account,
                Arc::clone(&net),
                policy,
                Arc::clone(&secrets),
            )))
        });

        let custom_api = Arc::new(CustomApiProvider::new(
            settings.custom_api,
            net,
            Arc::clone(&secrets),
        ));
        Self {
            ollama,
            anthropic,
            openai_compat,
            custom_api,
            credits,
            secrets,
            active: initial,
            #[cfg(any(test, feature = "testing"))]
            ollama_override: None,
            #[cfg(any(test, feature = "testing"))]
            anthropic_override: None,
            #[cfg(any(test, feature = "testing"))]
            openai_compat_override: None,
            #[cfg(any(test, feature = "testing"))]
            custom_api_override: None,
            #[cfg(any(test, feature = "testing"))]
            credits_override: None,
        }
    }

    /// Whether `id` can currently be used. Ollama is always available
    /// (no secret needed); the two cloud-key backends require
    /// `secrets.is_available()` — §8.2's "no keychain → no cloud
    /// providers" rule (see Global Constraints and `M3-secrets.md` Task
    /// 9), independent of whether a key has actually been set under it.
    #[must_use]
    pub fn is_available(&self, id: ProviderId) -> bool {
        #[cfg(any(test, feature = "testing"))]
        if self.override_for(id).is_some() {
            return true;
        }
        match id {
            ProviderId::Ollama => true,
            ProviderId::Anthropic | ProviderId::OpenAiCompat => self.secrets.is_available(),
            ProviderId::CustomApi => self.custom_api.is_available(),
            ProviderId::Credits => self.credits.is_some() && self.secrets.is_available(),
        }
    }

    /// All providers currently usable, in the fixed `Ollama, Anthropic,
    /// OpenAiCompat` order — the Settings window's provider dropdown
    /// (Task 16) populates itself from this, so it never offers a
    /// selection that would immediately fail.
    #[must_use]
    pub fn available_providers(&self) -> Vec<ProviderId> {
        [
            ProviderId::Ollama,
            ProviderId::Anthropic,
            ProviderId::OpenAiCompat,
            ProviderId::CustomApi,
        ]
        .into_iter()
        .filter(|id| self.is_available(*id))
        .collect()
    }

    /// The currently-active provider.
    ///
    /// # Errors
    /// Returns `ProviderError::SecretUnavailable` if the active provider
    /// is a cloud backend and [`Self::is_available`] is now `false` for
    /// it (e.g. the keychain went away, or was never there) — checked
    /// fresh on every call, not just at [`Self::set_active`] time, since
    /// a long-lived `SessionActor` could outlive a keychain that
    /// disappears mid-session.
    pub fn active_provider(&self) -> Result<Arc<dyn Provider>, ProviderError> {
        self.provider_for(self.active)
    }

    /// Switches the active provider.
    ///
    /// # Errors
    /// Returns `ProviderError::SecretUnavailable` without changing
    /// `active` if `id` isn't currently available — a rejected switch
    /// leaves the previous, presumably-still-working provider active
    /// rather than leaving the session on a dead one.
    pub fn set_active(&mut self, id: ProviderId) -> Result<(), ProviderError> {
        self.provider_for(id)?;
        self.active = id;
        Ok(())
    }

    /// Test-only seam: swaps the backend registered for `id` with an
    /// arbitrary `Provider`, typically a `MockProvider` (Task 9).
    /// `hamnava-core`'s own tests (Task 13) use this to drive
    /// `SessionActor` against a scripted provider without needing a live
    /// Ollama/Anthropic/OpenAI-compatible backend.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn with_override(mut self, id: ProviderId, provider: Arc<dyn Provider>) -> Self {
        match id {
            ProviderId::Ollama => self.ollama_override = Some(provider),
            ProviderId::Anthropic => self.anthropic_override = Some(provider),
            ProviderId::OpenAiCompat => self.openai_compat_override = Some(provider),
            ProviderId::CustomApi => self.custom_api_override = Some(provider),
            ProviderId::Credits => self.credits_override = Some(provider),
        }
        self
    }

    #[cfg(any(test, feature = "testing"))]
    fn override_for(&self, id: ProviderId) -> Option<Arc<dyn Provider>> {
        match id {
            ProviderId::Ollama => self.ollama_override.clone(),
            ProviderId::Anthropic => self.anthropic_override.clone(),
            ProviderId::OpenAiCompat => self.openai_compat_override.clone(),
            ProviderId::CustomApi => self.custom_api_override.clone(),
            ProviderId::Credits => self.credits_override.clone(),
        }
    }

    fn provider_for(&self, id: ProviderId) -> Result<Arc<dyn Provider>, ProviderError> {
        #[cfg(any(test, feature = "testing"))]
        if let Some(provider) = self.override_for(id) {
            return Ok(provider);
        }
        if !self.is_available(id) {
            return Err(ProviderError::SecretUnavailable(format!(
                "{id:?} requires the platform secret service, which is unavailable"
            )));
        }
        Ok(match id {
            ProviderId::Ollama => Arc::clone(&self.ollama) as Arc<dyn Provider>,
            ProviderId::Anthropic => Arc::clone(&self.anthropic) as Arc<dyn Provider>,
            ProviderId::OpenAiCompat => Arc::clone(&self.openai_compat) as Arc<dyn Provider>,
            ProviderId::CustomApi => Arc::clone(&self.custom_api) as Arc<dyn Provider>,
            ProviderId::Credits => match &self.credits {
                Some(credits) => Arc::clone(credits) as Arc<dyn Provider>,
                None => {
                    return Err(ProviderError::SecretUnavailable(
                        "starter credits are not available in this build".into(),
                    ))
                }
            },
        })
    }
}

// Gated on `feature = "testing"` (not just `cfg(test)`, unlike this
// crate's other test modules): these tests need
// `hamnava_secrets::NullSecretStore`, which is itself only exported
// when `hamnava-secrets`'s own `testing` feature is enabled. Without
// this extra gate, a plain `cargo test -p hamnava-llm` (no
// `--features testing`) would fail to compile — CLAUDE.md's Workflow
// Rules require `cargo test --no-default-features` to compile cleanly,
// and this crate has no `default` feature, so that command otherwise
// hits this exact failure.
#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use hamnava_secrets::NullSecretStore;

    #[test]
    fn credits_need_a_build_time_project() {
        let policy = Arc::new(NetPolicy::new(None).expect("default policy is valid"));
        let net = Arc::new(NetClient::new().expect("client builds"));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());
        let registry = ProviderRegistry::new(settings(), ProviderId::Ollama, net, policy, secrets);
        assert_eq!(
            registry.is_available(ProviderId::Credits),
            hamnava_account::Project::from_build().is_some()
        );
        assert!(!registry
            .available_providers()
            .contains(&ProviderId::Credits));
    }

    fn settings() -> ProviderSettings {
        ProviderSettings {
            ollama_endpoint: "http://127.0.0.1:11434".to_string(),
            ollama_model: "llama3.1:8b".to_string(),
            anthropic_model: "claude-opus-5".to_string(),
            anthropic_effort: "high".to_string(),
            openai_compat_base_url: String::new(),
            openai_compat_model: String::new(),
            openai_compat_fast: false,
            openai_compat_effort: None,
            custom_api: CustomApiConfig::default(),
        }
    }

    #[test]
    fn ollama_is_available_even_when_secrets_are_unavailable() {
        let policy = Arc::new(NetPolicy::new(None).expect("default policy is valid"));
        let net = Arc::new(NetClient::new().expect("client builds"));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let registry = ProviderRegistry::new(settings(), ProviderId::Ollama, net, policy, secrets);

        assert!(registry.is_available(ProviderId::Ollama));
        assert!(!registry.is_available(ProviderId::Anthropic));
        assert!(registry.active_provider().is_ok());
    }

    #[test]
    fn set_active_to_an_unavailable_provider_is_rejected_and_leaves_active_unchanged() {
        let policy = Arc::new(NetPolicy::new(None).expect("default policy is valid"));
        let net = Arc::new(NetClient::new().expect("client builds"));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let mut registry =
            ProviderRegistry::new(settings(), ProviderId::Ollama, net, policy, secrets);

        let result = registry.set_active(ProviderId::Anthropic);
        assert!(matches!(result, Err(ProviderError::SecretUnavailable(_))));
        // Rejected switch must not have changed `active`.
        assert_eq!(
            registry
                .active_provider()
                .expect("ollama still active")
                .id(),
            ProviderId::Ollama
        );
    }

    #[test]
    fn available_providers_includes_cloud_backends_when_secrets_are_available() {
        let policy = Arc::new(NetPolicy::new(None).expect("default policy is valid"));
        let net = Arc::new(NetClient::new().expect("client builds"));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());
        let registry = ProviderRegistry::new(settings(), ProviderId::Ollama, net, policy, secrets);
        assert_eq!(
            registry.available_providers(),
            vec![
                ProviderId::Ollama,
                ProviderId::Anthropic,
                ProviderId::OpenAiCompat
            ]
        );
    }
}
