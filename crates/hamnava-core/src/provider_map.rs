//! Translates `hamnava_core::ProviderId` (the config/wire-facing type)
//! to and from `hamnava_llm::ProviderId` (the leaf-crate type
//! `Provider` implementations use), and builds a `hamnava_llm::
//! ProviderSettings` from this crate's own `Config`. See Global
//! Constraints on why the two `ProviderId` types can't be the same one.

use crate::config::ProviderConfig;
use crate::types::ProviderId;

pub const fn to_llm_provider_id(id: ProviderId) -> hamnava_llm::ProviderId {
    match id {
        ProviderId::Ollama => hamnava_llm::ProviderId::Ollama,
        ProviderId::Anthropic => hamnava_llm::ProviderId::Anthropic,
        ProviderId::OpenAiCompat => hamnava_llm::ProviderId::OpenAiCompat,
        ProviderId::CustomApi => hamnava_llm::ProviderId::CustomApi,
        ProviderId::Credits => hamnava_llm::ProviderId::Credits,
    }
}

pub const fn to_core_provider_id(id: hamnava_llm::ProviderId) -> ProviderId {
    match id {
        hamnava_llm::ProviderId::Ollama => ProviderId::Ollama,
        hamnava_llm::ProviderId::Anthropic => ProviderId::Anthropic,
        hamnava_llm::ProviderId::OpenAiCompat => ProviderId::OpenAiCompat,
        hamnava_llm::ProviderId::CustomApi => ProviderId::CustomApi,
        hamnava_llm::ProviderId::Credits => ProviderId::Credits,
    }
}

pub fn to_provider_settings(config: &ProviderConfig) -> hamnava_llm::ProviderSettings {
    hamnava_llm::ProviderSettings {
        ollama_endpoint: config.ollama.endpoint.clone(),
        ollama_model: config.ollama.model.clone(),
        anthropic_model: config.anthropic.model.clone(),
        anthropic_effort: effort_str(config.anthropic.effort).to_string(),
        openai_compat_base_url: config.openai_compat.base_url.clone(),
        openai_compat_model: config.openai_compat.model.clone(),
        openai_compat_fast: config.openai_compat.fast,
        openai_compat_effort: config.openai_compat.effort.map(compat_effort_str),
        custom_api: config.custom_api.clone(),
    }
}

/// The `output_config.effort` value for `effort`. Not the config file's
/// spelling: that writes extra high as `x_high`, the API as `xhigh`.
const fn effort_str(effort: crate::config::Effort) -> &'static str {
    use crate::config::Effort;
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::XHigh => "xhigh",
        Effort::Max => "max",
    }
}

/// The `reasoning_effort` value for `effort`.
const fn compat_effort_str(effort: crate::config::CompatEffort) -> &'static str {
    use crate::config::CompatEffort;
    match effort {
        CompatEffort::Off => "none",
        CompatEffort::Low => "low",
        CompatEffort::Medium => "medium",
        CompatEffort::High => "high",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_id_round_trips_through_the_llm_type() {
        for id in [
            ProviderId::Ollama,
            ProviderId::Anthropic,
            ProviderId::OpenAiCompat,
            ProviderId::CustomApi,
            ProviderId::Credits,
        ] {
            assert_eq!(to_core_provider_id(to_llm_provider_id(id)), id);
        }
    }

    #[test]
    fn effort_str_covers_every_variant() {
        // The API spells it without the underscore the config file uses.
        assert_eq!(effort_str(crate::config::Effort::XHigh), "xhigh");
        assert_eq!(effort_str(crate::config::Effort::Low), "low");
        assert_eq!(effort_str(crate::config::Effort::Max), "max");
    }

    #[test]
    fn compatible_thinking_is_sent_only_when_the_user_chose_it() {
        use crate::config::CompatEffort;
        let mut config = ProviderConfig::default();
        assert_eq!(to_provider_settings(&config).openai_compat_effort, None);
        for (level, wire) in [
            (CompatEffort::Off, "none"),
            (CompatEffort::Low, "low"),
            (CompatEffort::Medium, "medium"),
            (CompatEffort::High, "high"),
        ] {
            config.openai_compat.effort = Some(level);
            assert_eq!(
                to_provider_settings(&config).openai_compat_effort,
                Some(wire)
            );
            let text = toml::to_string(&config).unwrap();
            assert_eq!(toml::from_str::<ProviderConfig>(&text).unwrap(), config);
        }
    }
}
