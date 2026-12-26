//! Settings-only provider model discovery and image-verification commands.

use std::future::Future;
use std::sync::Arc;

use hamnava_core::ProviderId;
use hamnava_net::NetClient;
use hamnava_secrets::{Secret, SecretKey, SecretStore};
use tauri::{command, State, Window};

use super::window_guard::{require_window, WindowError};
use crate::state::AppState;
use crate::vision_cache::{VisionCache, VisionCacheKey};

const SETTINGS_ONLY: &[&str] = &["settings"];

/// Reports whether a supported provider is configured well enough to fetch models.
///
/// Only the Settings window may call this command. It returns a boolean and
/// never returns a saved or typed credential.
///
/// # Examples
/// ```ignore
/// // Invoked over Tauri IPC by the native Settings window.
/// model_credentials_available(window, state, provider, endpoint, custom_api).await?;
/// ```
///
/// # Errors
/// Returns a curated [`WindowError`] for an invalid provider setup, a missing
/// Settings-window permission, or an unavailable platform secret service.
#[command]
pub async fn model_credentials_available(
    window: Window,
    state: State<'_, AppState>,
    provider: ProviderId,
    endpoint: String,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
    api_key: Option<String>,
) -> Result<bool, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    model_credentials_available_with_key(
        state.secrets.clone(),
        provider,
        &endpoint,
        custom_api,
        api_key,
    )
    .await
}

/// Fetches model identifiers without returning or saving the credential.
///
/// A non-empty `api_key` is used only for this request; otherwise the matching
/// saved key is used. Only built-in Gemini and Z.ai Custom API presets support
/// discovery; arbitrary Custom API endpoints stay manual.
///
/// # Examples
/// ```ignore
/// // Invoked over Tauri IPC by the native Settings window.
/// fetch_provider_models(window, state, provider, endpoint, custom_api, api_key).await?;
/// ```
///
/// # Errors
/// Returns a curated [`WindowError`] for invalid setup, missing credentials,
/// provider failures, or a call from outside the Settings window.
#[command]
pub async fn fetch_provider_models(
    window: Window,
    state: State<'_, AppState>,
    provider: ProviderId,
    endpoint: String,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
    api_key: Option<String>,
) -> Result<Vec<String>, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let net = NetClient::shared().map_err(|_| {
        WindowError::InvalidInput("Could not initialize the network client.".into())
    })?;
    fetch_provider_models_with(
        state.secrets.clone(),
        provider,
        &endpoint,
        custom_api,
        api_key,
        net,
    )
    .await
}

/// Verifies image support for a model before allowing Settings to select it.
///
/// The command consults the positive cache before reading credentials or
/// sending a request. Only the Settings window may call it; no probe payload,
/// saved credential, or provider response body crosses the webview boundary.
///
/// # Examples
/// ```ignore
/// // Invoked over Tauri IPC after the user explicitly chooses a model.
/// probe_provider_model_vision(window, state, cache, provider, endpoint, custom_api, model, api_key).await?;
/// ```
///
/// # Errors
/// Returns a curated [`WindowError`] for an unsupported model, missing or
/// rejected credentials, provider failures, or a call from outside Settings.
#[command]
#[expect(
    clippy::too_many_arguments,
    reason = "Tauri command arguments map named IPC fields directly."
)]
pub async fn probe_provider_model_vision(
    window: Window,
    state: State<'_, AppState>,
    cache: State<'_, VisionCache>,
    provider: ProviderId,
    endpoint: String,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
    model: String,
    api_key: Option<String>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    probe_provider_model_vision_with(
        &cache,
        state.secrets.clone(),
        provider,
        &endpoint,
        custom_api,
        model,
        api_key,
        |source, model, credential| async move {
            let net = NetClient::shared().map_err(|error| {
                hamnava_llm::VisionProbeError::Unverified(hamnava_llm::ProviderError::from(error))
            })?;
            hamnava_llm::probe_image_support(source, model, credential, net).await
        },
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "The injected probe seam keeps the native command behavior independently testable."
)]
async fn probe_provider_model_vision_with<F, Fut>(
    cache: &VisionCache,
    secrets: Arc<dyn SecretStore>,
    provider: ProviderId,
    endpoint: &str,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
    model: String,
    api_key: Option<String>,
    probe: F,
) -> Result<(), WindowError>
where
    F: FnOnce(hamnava_llm::ModelCatalogSource, String, Option<Secret>) -> Fut,
    Fut: Future<Output = Result<(), hamnava_llm::VisionProbeError>>,
{
    let source = catalog_source(provider, endpoint, custom_api)?;
    let key = VisionCacheKey::new(provider, endpoint, &model).map_err(|_| invalid_model_setup())?;
    if cache.contains(&key) {
        return Ok(());
    }
    let credential = model_credential_with(secrets, provider, endpoint, api_key).await?;
    match probe(source, model, credential).await {
        Ok(()) => {
            if let Err(error) = cache.insert_positive(key) {
                tracing::warn!(%error, "could not persist positive image capability result");
            }
            Ok(())
        }
        Err(error) => Err(curated_vision_error(&error)),
    }
}

fn curated_vision_error(error: &hamnava_llm::VisionProbeError) -> WindowError {
    match error {
        hamnava_llm::VisionProbeError::RequestRejected { status } => WindowError::InvalidInput(
            format!("The image check request was rejected (HTTP {status}). Check the provider endpoint and model."),
        ),
        hamnava_llm::VisionProbeError::OutputLimit => WindowError::InvalidInput(
            "The image check reached its output limit without an answer. Screenshot support is still unverified.".into(),
        ),
        hamnava_llm::VisionProbeError::IncompleteResponse => WindowError::InvalidInput(
            "The provider returned no usable answer to the image check. Try again or choose another model.".into(),
        ),
        hamnava_llm::VisionProbeError::ImageUnsupported => WindowError::InvalidInput(
            "This model does not support image input. Choose another model.".into(),
        ),
        hamnava_llm::VisionProbeError::Unverified(hamnava_llm::ProviderError::Auth(_)) => {
            WindowError::InvalidInput(
                "Could not verify image support. Check the provider API key.".into(),
            )
        }
        hamnava_llm::VisionProbeError::Unverified(hamnava_llm::ProviderError::RateLimit {
            ..
        }) => WindowError::InvalidInput(
            "The provider is rate limiting image checks. Try again later.".into(),
        ),
        hamnava_llm::VisionProbeError::Unverified(
            hamnava_llm::ProviderError::Network(_)
            | hamnava_llm::ProviderError::Timeout
            | hamnava_llm::ProviderError::HostNotAllowed(_),
        ) => WindowError::InvalidInput(
            "Could not reach the provider to verify image support. Check the endpoint and network."
                .into(),
        ),
        hamnava_llm::VisionProbeError::Unverified(
            hamnava_llm::ProviderError::SecretUnavailable(_),
        ) => WindowError::Secrets("Could not access saved provider credentials.".into()),
        hamnava_llm::VisionProbeError::Unverified(
            hamnava_llm::ProviderError::BadResponse(_)
            | hamnava_llm::ProviderError::ContextTooLong
            | hamnava_llm::ProviderError::Refused(_),
        ) => WindowError::InvalidInput(
            "Could not verify image support. Try again or choose another model.".into(),
        ),
    }
}

fn catalog_source(
    provider: ProviderId,
    endpoint: &str,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
) -> Result<hamnava_llm::ModelCatalogSource, WindowError> {
    let source = match provider {
        ProviderId::Credits => {
            return Err(WindowError::InvalidInput(
                "Starter credits choose their own model.".into(),
            ))
        }
        ProviderId::Ollama => hamnava_llm::ModelCatalogSource::Ollama {
            endpoint: endpoint.to_string(),
        },
        ProviderId::Anthropic => hamnava_llm::ModelCatalogSource::Anthropic,
        ProviderId::OpenAiCompat => hamnava_llm::ModelCatalogSource::OpenAiCompat {
            base_url: endpoint.to_string(),
        },
        ProviderId::CustomApi => {
            let config = custom_api.ok_or_else(invalid_model_setup)?;
            if config.endpoint != endpoint {
                return Err(invalid_model_setup());
            }
            if matches_discovery_preset(&config, &hamnava_llm::CustomApiConfig::gemini()) {
                hamnava_llm::ModelCatalogSource::Gemini { config }
            } else if matches_discovery_preset(&config, &hamnava_llm::CustomApiConfig::zai()) {
                hamnava_llm::ModelCatalogSource::Zai { config }
            } else {
                return Err(invalid_model_setup());
            }
        }
    };
    source.validate().map_err(|_| invalid_model_setup())?;
    Ok(source)
}

fn matches_discovery_preset(
    config: &hamnava_llm::CustomApiConfig,
    preset: &hamnava_llm::CustomApiConfig,
) -> bool {
    config.endpoint == preset.endpoint
        && config.format == preset.format
        && config.auth_header == preset.auth_header
        && config.auth_prefix == preset.auth_prefix
}

#[cfg(test)]
async fn model_credentials_available_with(
    secrets: Arc<dyn SecretStore>,
    provider: ProviderId,
    endpoint: &str,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
) -> Result<bool, WindowError> {
    model_credentials_available_with_key(secrets, provider, endpoint, custom_api, None).await
}

async fn model_credentials_available_with_key(
    secrets: Arc<dyn SecretStore>,
    provider: ProviderId,
    endpoint: &str,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
    typed_api_key: Option<String>,
) -> Result<bool, WindowError> {
    let typed_api_key = typed_api_key.map(Secret::new);
    let _source = catalog_source(provider, endpoint, custom_api)?;
    if let Some(key) = typed_api_key.filter(|key| !key.expose().trim().is_empty()) {
        return Ok(key.expose().len() <= 8192
            && key.expose().is_ascii()
            && !key.expose().chars().any(char::is_control));
    }
    let Some(key) = secret_key(provider) else {
        return Ok(true);
    };
    let Some(stored) = read_secret(secrets, key).await? else {
        return Ok(false);
    };
    if stored.expose().trim().is_empty() {
        return Ok(false);
    }
    if provider == ProviderId::CustomApi {
        return Ok(custom_key_for_endpoint(&stored, endpoint).is_ok());
    }
    Ok(true)
}

async fn model_credential_with(
    secrets: Arc<dyn SecretStore>,
    provider: ProviderId,
    endpoint: &str,
    typed_api_key: Option<String>,
) -> Result<Option<Secret>, WindowError> {
    if provider == ProviderId::Ollama {
        return Ok(None);
    }
    if let Some(key) = typed_api_key.filter(|key| !key.trim().is_empty()) {
        return Ok(Some(Secret::new(key)));
    }

    let key = secret_key(provider).ok_or_else(invalid_model_setup)?;
    let stored = read_secret(secrets, key).await?.ok_or_else(|| {
        WindowError::InvalidInput("Enter an API key before fetching models.".into())
    })?;
    if provider == ProviderId::CustomApi {
        return custom_key_for_endpoint(&stored, endpoint).map(Some);
    }
    Ok(Some(stored))
}

async fn fetch_provider_models_with(
    secrets: Arc<dyn SecretStore>,
    provider: ProviderId,
    endpoint: &str,
    custom_api: Option<hamnava_llm::CustomApiConfig>,
    api_key: Option<String>,
    net: Arc<NetClient>,
) -> Result<Vec<String>, WindowError> {
    let source = catalog_source(provider, endpoint, custom_api)?;
    let credential = model_credential_with(secrets, provider, endpoint, api_key).await?;
    hamnava_llm::list_models(source, credential, net)
        .await
        .map_err(|error| curated_provider_error(&error))
}

async fn read_secret(
    secrets: Arc<dyn SecretStore>,
    key: SecretKey,
) -> Result<Option<Secret>, WindowError> {
    match tokio::task::spawn_blocking(move || secrets.get(key)).await {
        Ok(Ok(secret)) => Ok(secret),
        Ok(Err(error)) => {
            tracing::warn!(%error, "model setup: could not read a saved API key");
            Err(WindowError::Secrets(
                "Could not check saved provider credentials.".into(),
            ))
        }
        Err(error) => {
            tracing::error!(%error, "model setup: secret-store task failed");
            Err(WindowError::Secrets(
                "Could not check saved provider credentials.".into(),
            ))
        }
    }
}

const fn secret_key(provider: ProviderId) -> Option<SecretKey> {
    match provider {
        ProviderId::Ollama | ProviderId::Credits => None,
        ProviderId::Anthropic => Some(SecretKey::AnthropicApiKey),
        ProviderId::OpenAiCompat => Some(SecretKey::OpenAiApiKey),
        ProviderId::CustomApi => Some(SecretKey::CustomApiKey),
    }
}

fn custom_key_for_endpoint(secret: &Secret, endpoint: &str) -> Result<Secret, WindowError> {
    hamnava_llm::custom_api_key_for_endpoint(secret, endpoint).map_err(|_| {
        WindowError::InvalidInput(
            "No saved API key is available for this endpoint. Enter a key for the selected endpoint.".into(),
        )
    })
}

fn curated_provider_error(error: &hamnava_llm::ProviderError) -> WindowError {
    match error {
        hamnava_llm::ProviderError::Auth(_) => WindowError::InvalidInput(
            "Could not authenticate with this provider. Check the API key.".into(),
        ),
        hamnava_llm::ProviderError::RateLimit { .. } => WindowError::InvalidInput(
            "The provider is rate limiting model discovery. Try again later.".into(),
        ),
        hamnava_llm::ProviderError::Network(_)
        | hamnava_llm::ProviderError::Timeout
        | hamnava_llm::ProviderError::HostNotAllowed(_) => WindowError::InvalidInput(
            "Could not reach the provider to fetch models. Check the endpoint and network.".into(),
        ),
        hamnava_llm::ProviderError::SecretUnavailable(_) => {
            WindowError::Secrets("Could not access saved provider credentials.".into())
        }
        hamnava_llm::ProviderError::BadResponse(_)
        | hamnava_llm::ProviderError::ContextTooLong
        | hamnava_llm::ProviderError::Refused(_) => {
            WindowError::InvalidInput("The provider returned an invalid model list.".into())
        }
    }
}

fn invalid_model_setup() -> WindowError {
    WindowError::InvalidInput("Invalid provider model discovery settings.".into())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use hamnava_core::ProviderId;
    use hamnava_secrets::{NullSecretStore, Secret, SecretKey, SecretStore};

    use super::{
        catalog_source, curated_vision_error, custom_key_for_endpoint, model_credential_with,
        model_credentials_available_with, model_credentials_available_with_key,
        probe_provider_model_vision_with,
    };
    use crate::vision_cache::{VisionCache, VisionCacheKey};

    #[test]
    fn image_probe_errors_preserve_safe_failure_categories() {
        let rejected = hamnava_llm::VisionProbeError::RequestRejected { status: 400 };
        assert!(curated_vision_error(&rejected)
            .to_string()
            .contains("HTTP 400"));
        assert!(
            curated_vision_error(&hamnava_llm::VisionProbeError::OutputLimit)
                .to_string()
                .contains("output limit")
        );
        assert!(
            curated_vision_error(&hamnava_llm::VisionProbeError::IncompleteResponse)
                .to_string()
                .contains("no usable answer")
        );
    }

    #[test]
    fn image_probe_errors_never_expose_provider_response_text() {
        for error in [
            hamnava_llm::ProviderError::BadResponse("private-provider-marker".into()),
            hamnava_llm::ProviderError::Auth("private-provider-marker".into()),
            hamnava_llm::ProviderError::Network("private-provider-marker".into()),
            hamnava_llm::ProviderError::Refused("private-provider-marker".into()),
        ] {
            let error = hamnava_llm::VisionProbeError::Unverified(error);
            assert!(!curated_vision_error(&error)
                .to_string()
                .contains("private-provider-marker"));
        }
    }

    #[tokio::test]
    async fn ollama_is_ready_without_a_saved_api_key() {
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());

        let ready = model_credentials_available_with(
            secrets,
            ProviderId::Ollama,
            "http://127.0.0.1:11434",
            None,
        )
        .await
        .expect("valid local endpoint");

        assert!(ready);
    }

    #[tokio::test]
    async fn typed_key_readiness_does_not_require_secret_store_access() {
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());

        let ready = model_credentials_available_with_key(
            secrets,
            ProviderId::Anthropic,
            "",
            None,
            Some("typed-only-key".into()),
        )
        .await
        .expect("typed key bypasses saved-key lookup after setup validation");

        assert!(ready);
    }

    #[tokio::test]
    async fn cloud_provider_readiness_is_boolean_and_requires_a_saved_key() {
        let store = Arc::new(NullSecretStore::new());
        let secrets: Arc<dyn SecretStore> = store.clone();

        assert!(!model_credentials_available_with(
            secrets.clone(),
            ProviderId::Anthropic,
            "",
            None,
        )
        .await
        .expect("absent key is ordinary state"));

        store
            .set(SecretKey::AnthropicApiKey, &Secret::new(String::new()))
            .expect("test store is available");
        assert!(!model_credentials_available_with(
            secrets.clone(),
            ProviderId::Anthropic,
            "",
            None,
        )
        .await
        .expect("empty key is not ready"));

        store
            .set(
                SecretKey::AnthropicApiKey,
                &Secret::new("saved-api-key".into()),
            )
            .expect("test store is available");
        assert!(
            model_credentials_available_with(secrets, ProviderId::Anthropic, "", None,)
                .await
                .expect("present key is available")
        );
    }

    #[tokio::test]
    async fn credential_status_never_exposes_key_and_requires_endpoint_match() {
        let config = hamnava_llm::CustomApiConfig::gemini();
        let stored = hamnava_llm::custom_api_credential(
            "https://other.example/v1".into(),
            "saved-api-key".into(),
        )
        .expect("test key envelope");
        let store = Arc::new(NullSecretStore::new());
        store
            .set(SecretKey::CustomApiKey, &stored)
            .expect("test store is available");
        let secrets: Arc<dyn SecretStore> = store;
        let endpoint = config.endpoint.clone();

        let ready = model_credentials_available_with(
            secrets,
            ProviderId::CustomApi,
            &endpoint,
            Some(config),
        )
        .await
        .expect("endpoint mismatch is not a command failure");

        assert!(!ready);
    }

    #[test]
    fn mismatched_custom_key_errors_are_curated() {
        let stored = hamnava_llm::custom_api_credential(
            "https://old.example/v1".into(),
            "private-api-key".into(),
        )
        .expect("test key envelope");
        let error = custom_key_for_endpoint(&stored, "https://new.example/v1")
            .expect_err("a destination-bound key cannot be reused");

        assert!(!error.to_string().contains("private-api-key"));
        assert!(error.to_string().contains("No saved API key"));
    }

    #[tokio::test]
    async fn typed_key_is_ephemeral_and_takes_precedence_over_saved_keys() {
        let store = Arc::new(NullSecretStore::new());
        let secrets: Arc<dyn SecretStore> = store.clone();
        let credential = model_credential_with(
            secrets,
            ProviderId::Anthropic,
            "",
            Some("typed-only-key".into()),
        )
        .await
        .expect("typed key is accepted")
        .expect("cloud provider gets a key");

        assert_eq!(credential.expose(), "typed-only-key");
        assert!(store
            .get(SecretKey::AnthropicApiKey)
            .expect("test store is available")
            .is_none());
    }

    #[tokio::test]
    async fn unavailable_secret_store_returns_a_curated_error() {
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let error = model_credentials_available_with(secrets, ProviderId::Anthropic, "", None)
            .await
            .expect_err("unavailable store blocks cloud setup");

        assert!(error
            .to_string()
            .contains("Could not check saved provider credentials."));
        assert!(!error.to_string().contains("Unavailable"));
    }

    #[tokio::test]
    async fn cached_positive_model_skips_probe_and_credential_access() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let cache = VisionCache::open(directory.path().join("vision.json"));
        let key = VisionCacheKey::new(ProviderId::Anthropic, "", "claude-test-vision-model")
            .expect("valid cache target");
        cache.insert_positive(key).expect("persist verified target");
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::unavailable());
        let calls = Arc::new(AtomicUsize::new(0));
        let probe_calls = calls.clone();

        let result = probe_provider_model_vision_with(
            &cache,
            secrets,
            ProviderId::Anthropic,
            "",
            None,
            "claude-test-vision-model".into(),
            None,
            move |_, _, _| async move {
                probe_calls.fetch_add(1, Ordering::SeqCst);
                Err(hamnava_llm::VisionProbeError::Unverified(
                    hamnava_llm::ProviderError::Network("should not run".into()),
                ))
            },
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn successful_probe_persists_a_positive_result() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let cache = VisionCache::open(directory.path().join("vision.json"));
        let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());

        let result = probe_provider_model_vision_with(
            &cache,
            secrets,
            ProviderId::Ollama,
            "http://127.0.0.1:11434",
            None,
            "fresh-vision-model".into(),
            None,
            |_, _, _| async { Ok(()) },
        )
        .await;

        assert!(result.is_ok());
        assert!(cache.contains(
            &VisionCacheKey::new(
                ProviderId::Ollama,
                "http://127.0.0.1:11434",
                "fresh-vision-model",
            )
            .expect("valid cache target")
        ));
    }

    #[tokio::test]
    async fn unsupported_and_unverified_probe_results_are_never_cached() {
        for (model, error) in [
            (
                "unsupported-model",
                hamnava_llm::VisionProbeError::ImageUnsupported,
            ),
            (
                "unverified-model",
                hamnava_llm::VisionProbeError::Unverified(hamnava_llm::ProviderError::Network(
                    "offline".into(),
                )),
            ),
        ] {
            let directory = tempfile::tempdir().expect("temporary directory");
            let cache = VisionCache::open(directory.path().join("vision.json"));
            let secrets: Arc<dyn SecretStore> = Arc::new(NullSecretStore::new());

            let result = probe_provider_model_vision_with(
                &cache,
                secrets,
                ProviderId::Ollama,
                "http://127.0.0.1:11434",
                None,
                model.into(),
                None,
                move |_, _, _| async move { Err(error) },
            )
            .await;

            let error = result.expect_err("unverified model is not accepted");
            assert!(!error.to_string().contains("offline"));
            assert!(!cache.contains(
                &VisionCacheKey::new(ProviderId::Ollama, "http://127.0.0.1:11434", model,)
                    .expect("valid cache target")
            ));
        }
    }

    #[test]
    fn arbitrary_custom_api_endpoints_remain_manual() {
        let mut config = hamnava_llm::CustomApiConfig::gemini();
        config.endpoint = "https://custom.example/v1/chat/completions".into();
        let endpoint = config.endpoint.clone();

        assert!(catalog_source(ProviderId::CustomApi, &endpoint, Some(config)).is_err());
    }
}
