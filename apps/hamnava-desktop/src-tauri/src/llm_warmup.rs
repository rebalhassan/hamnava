//! Background connection warm-up for the configured cloud LLM.

use hamnava_core::{ProviderConfig, ProviderId};
use hamnava_net::{AllowedHost, NetClient, NetPolicy};

/// Connects to the active LLM route in the background. `credits_proxy` is the
/// starter-credits proxy URL, when this build has one.
pub fn spawn(
    config: &ProviderConfig,
    credits_proxy: Option<&str>,
) -> Option<tauri::async_runtime::JoinHandle<()>> {
    let target = target(config, credits_proxy)?;
    Some(tauri::async_runtime::spawn(async move {
        if let Ok(client) = NetClient::shared() {
            // Best-effort: transport outcomes are logged by the shared client.
            let _ = client.warm_up(&target).await;
        }
    }))
}

fn target(config: &ProviderConfig, credits_proxy: Option<&str>) -> Option<AllowedHost> {
    let (endpoint, policy) = match config.effective_active() {
        ProviderId::Credits => {
            let url = credits_proxy?;
            (url, NetPolicy::custom_endpoint(url))
        }
        ProviderId::Anthropic if config.anthropic.disclosure_acknowledged => {
            ("https://api.anthropic.com/", NetPolicy::new(None))
        }
        ProviderId::OpenAiCompat if config.openai_compat.disclosure_acknowledged => {
            let url = config.openai_compat.base_url.as_str();
            (url, NetPolicy::new(Some(url)))
        }
        ProviderId::CustomApi if config.custom_api.is_disclosed() => {
            let url = config.custom_api.endpoint.as_str();
            (url, NetPolicy::custom_endpoint(url))
        }
        _ => return None,
    };
    let target = AllowedHost::parse(endpoint, &policy.ok()?).ok()?;
    (target.url().scheme() == "https").then_some(target)
}

#[cfg(test)]
mod tests {
    use hamnava_core::{ProviderConfig, ProviderId};

    use super::target as target_with_credits;

    const PROXY: &str = "https://abc.supabase.co/functions/v1/proxy";

    fn target(config: &ProviderConfig) -> Option<hamnava_net::AllowedHost> {
        target_with_credits(config, Some(PROXY))
    }

    #[test]
    fn warms_the_credits_proxy_instead_of_the_configured_provider() {
        let mut config = ProviderConfig {
            active: ProviderId::Anthropic,
            credits_enabled: true,
            ..ProviderConfig::default()
        };
        config.anthropic.disclosure_acknowledged = true;
        assert_eq!(
            target(&config).unwrap().url().host_str(),
            Some("abc.supabase.co")
        );
        assert!(target_with_credits(&config, None).is_none());
        assert!(target_with_credits(&config, Some("http://abc.supabase.co/")).is_none());

        config.credits_enabled = false;
        assert_eq!(
            target(&config).unwrap().url().host_str(),
            Some("api.anthropic.com")
        );
    }

    #[test]
    fn warms_only_the_active_disclosed_https_provider() {
        let mut config = ProviderConfig::default();
        assert!(target(&config).is_none());

        config.active = ProviderId::Anthropic;
        assert!(target(&config).is_none());
        config.anthropic.disclosure_acknowledged = true;
        assert_eq!(
            target(&config).unwrap().url().host_str(),
            Some("api.anthropic.com")
        );

        config.active = ProviderId::OpenAiCompat;
        config.openai_compat.base_url = "https://api.openai.com/v1".into();
        assert!(target(&config).is_none());
        config.openai_compat.disclosure_acknowledged = true;
        assert_eq!(
            target(&config).unwrap().url().host_str(),
            Some("api.openai.com")
        );
        config.openai_compat.base_url = "http://127.0.0.1:1234/v1".into();
        assert!(target(&config).is_none());

        config.active = ProviderId::CustomApi;
        config.custom_api = hamnava_llm::CustomApiConfig::gemini();
        config.custom_api.disclosure_acknowledged = true;
        config.custom_api.disclosure_endpoint = "https://different.example/v1".into();
        assert!(target(&config).is_none());
        config.custom_api.disclosure_endpoint = config.custom_api.endpoint.clone();
        assert_eq!(
            target(&config).unwrap().url().host_str(),
            Some("generativelanguage.googleapis.com")
        );
    }
}
