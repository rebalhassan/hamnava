use hamnava_core::{Config, ProviderId};

#[test]
fn legacy_config_gets_unused_custom_api_defaults() {
    let config: Config = toml::from_str("[provider]\nactive = \"ollama\"\n").unwrap();
    assert!(config.provider.custom_api.endpoint.is_empty());
    assert!(!config.provider.custom_api.is_disclosed());
    assert_eq!(
        toml::from_str::<Config>(&toml::to_string(&config).unwrap()).unwrap(),
        config
    );
}

#[test]
fn custom_settings_round_trip_without_any_credential() {
    let mut config = Config::default();
    config.provider.active = ProviderId::CustomApi;
    config.provider.custom_api = hamnava_llm::CustomApiConfig::gemini();
    let encoded = toml::to_string(&config).unwrap();
    let restored: Config = toml::from_str(&encoded).unwrap();
    assert_eq!(restored, config);
    assert!(!encoded.contains("YOUR_API_KEY"));
    assert!(!restored.provider.custom_api.is_disclosed());
}

#[tokio::test]
async fn custom_destination_is_checked_atomically_at_actor_acceptance() {
    use std::sync::Arc;
    for reviewed in [None, Some("https://other.example/infer".to_owned())] {
        let mut config = Config::default();
        config.provider.active = ProviderId::CustomApi;
        config.provider.custom_api = hamnava_llm::CustomApiConfig::gemini();
        config.provider.custom_api.auth_header.clear();
        config.provider.custom_api.disclosure_acknowledged = true;
        config.provider.custom_api.disclosure_endpoint =
            config.provider.custom_api.endpoint.clone();
        config.memory.enabled = false;
        let (actor, handle) = hamnava_core::SessionActor::new(
            32,
            Arc::new(hamnava_secrets::NullSecretStore::unavailable()),
            &config.provider,
            config.memory,
            Arc::new(hamnava_platform::NullBackend::new("custom API test")),
        );
        let (receipt, accepted) = hamnava_core::PromptReceipt::channel();
        handle
            .commands
            .send(hamnava_core::CoreCommand::SubmitReviewedPrompt {
                text: "do not send".into(),
                attach_screen: false,
                attach_snip: false,
                circled_workers: false,
                agent_mode: false,
                expected_provider: ProviderId::CustomApi,
                expected_endpoint: reviewed,
                receipt,
            })
            .await
            .unwrap();
        let task = tokio::spawn(actor.run());
        assert_eq!(
            accepted.await.unwrap(),
            Err(hamnava_core::PromptSubmissionError::ProviderChanged)
        );
        handle
            .commands
            .send(hamnava_core::CoreCommand::Shutdown)
            .await
            .unwrap();
        task.await.unwrap();
    }
}

#[test]
fn invalid_custom_config_cannot_be_saved() {
    let mut config = Config::default();
    config.provider.active = ProviderId::CustomApi;
    config.provider.custom_api = hamnava_llm::CustomApiConfig::gemini();
    config.provider.custom_api.endpoint = "http://evil.example/infer".into();
    let path = std::env::temp_dir().join(format!(
        "hamnava-custom-denied-{}.toml",
        uuid::Uuid::new_v4()
    ));
    assert!(hamnava_core::save_config(&path, &config).is_err());
    assert!(!path.exists());
}
