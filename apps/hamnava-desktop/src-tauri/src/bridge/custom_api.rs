//! Destination-bound credential and cloud-consent checks for custom APIs.

use hamnava_core::ProviderConfig;

use super::window_guard::WindowError;

pub(super) fn reviewed_endpoint(
    config: &ProviderConfig,
    endpoint: Option<&str>,
) -> Result<(), WindowError> {
    if endpoint != Some(config.custom_api.endpoint.as_str())
        || config.custom_api.endpoint.is_empty()
    {
        return Err(WindowError::InvalidInput(
            "Custom API endpoint changed. Review the destination and try again.".into(),
        ));
    }
    config
        .validate_custom_api()
        .map_err(|_| WindowError::InvalidInput("Invalid custom API settings.".into()))
}

pub(super) fn bind_key(
    config: &ProviderConfig,
    endpoint: Option<&str>,
    key: String,
) -> Result<String, WindowError> {
    reviewed_endpoint(config, endpoint)?;
    let secret = hamnava_llm::custom_api_credential(config.custom_api.endpoint.clone(), key)
        .map_err(|_| {
            WindowError::InvalidInput("Could not validate the custom API credential.".into())
        })?;
    Ok(secret.expose().to_owned())
}

/// Settings saves never grant cloud consent: every disclosure flag comes from
/// the stored config, and a changed destination drops it. Only the panel's
/// `acknowledge_disclosure` flow can set one.
pub(super) fn preserve_consent(submitted: &mut ProviderConfig, current: &ProviderConfig) {
    submitted.anthropic.disclosure_acknowledged = current.anthropic.disclosure_acknowledged;
    submitted.openai_compat.disclosure_acknowledged = submitted.openai_compat.base_url
        == current.openai_compat.base_url
        && current.openai_compat.disclosure_acknowledged;
    let same_endpoint = submitted.custom_api.endpoint == current.custom_api.endpoint;
    submitted.custom_api.disclosure_acknowledged =
        same_endpoint && current.custom_api.disclosure_acknowledged;
    submitted.custom_api.disclosure_endpoint = if same_endpoint {
        current.custom_api.disclosure_endpoint.clone()
    } else {
        String::new()
    };
}

pub(super) fn acknowledge(
    config: &mut ProviderConfig,
    endpoint: Option<&str>,
) -> Result<(), WindowError> {
    reviewed_endpoint(config, endpoint)?;
    config.custom_api.disclosure_acknowledged = true;
    config.custom_api.disclosure_endpoint = config.custom_api.endpoint.clone();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> ProviderConfig {
        ProviderConfig {
            custom_api: hamnava_llm::CustomApiConfig::gemini(),
            ..ProviderConfig::default()
        }
    }

    #[test]
    fn stale_or_missing_destination_cannot_grant_consent_or_bind_a_key() {
        let mut config = configured();
        assert!(acknowledge(&mut config, None).is_err());
        assert!(acknowledge(&mut config, Some("https://other.example/infer")).is_err());
        assert!(!config.custom_api.is_disclosed());
        assert!(bind_key(
            &config,
            Some("https://other.example/infer"),
            "test-key".into()
        )
        .is_err());
        let endpoint = config.custom_api.endpoint.clone();
        acknowledge(&mut config, Some(&endpoint)).unwrap();
        assert!(config.custom_api.is_disclosed());
    }

    #[test]
    fn settings_cannot_forge_or_transfer_consent() {
        let current = configured();
        let mut submitted = configured();
        submitted.custom_api.disclosure_acknowledged = true;
        submitted.custom_api.disclosure_endpoint = submitted.custom_api.endpoint.clone();
        preserve_consent(&mut submitted, &current);
        assert!(!submitted.custom_api.is_disclosed());
        let mut current = configured();
        let endpoint = current.custom_api.endpoint.clone();
        acknowledge(&mut current, Some(&endpoint)).unwrap();
        let mut changed = current.clone();
        changed.custom_api.endpoint = "https://other.example/infer".into();
        preserve_consent(&mut changed, &current);
        assert!(!changed.custom_api.is_disclosed());
    }

    #[test]
    fn settings_cannot_forge_cloud_provider_consent() {
        let current = ProviderConfig::default();
        let mut submitted = ProviderConfig::default();
        submitted.anthropic.disclosure_acknowledged = true;
        submitted.openai_compat.disclosure_acknowledged = true;
        preserve_consent(&mut submitted, &current);
        assert!(!submitted.anthropic.disclosure_acknowledged);
        assert!(!submitted.openai_compat.disclosure_acknowledged);
    }

    #[test]
    fn changing_openai_compat_base_url_drops_its_consent() {
        let mut current = ProviderConfig::default();
        current.anthropic.disclosure_acknowledged = true;
        current.openai_compat.base_url = "https://api.openai.com/v1".into();
        current.openai_compat.disclosure_acknowledged = true;
        let mut same = current.clone();
        same.openai_compat.model = "gpt-5".into();
        preserve_consent(&mut same, &current);
        assert!(same.anthropic.disclosure_acknowledged);
        assert!(same.openai_compat.disclosure_acknowledged);
        let mut moved = current.clone();
        moved.openai_compat.base_url = "https://other-provider.example/v1".into();
        preserve_consent(&mut moved, &current);
        assert!(moved.anthropic.disclosure_acknowledged);
        assert!(!moved.openai_compat.disclosure_acknowledged);
    }
}
