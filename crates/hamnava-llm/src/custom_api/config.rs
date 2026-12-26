//! Serializable, credential-free custom-provider settings.

use std::collections::BTreeMap;

use hamnava_net::NetPolicy;
use serde::{Deserialize, Serialize};

use super::template::validate_template;
use crate::ProviderError;

/// Wire format used by a custom endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CustomApiFormat {
    /// One complete JSON response with user-defined mappings.
    #[default]
    Json,
    /// Server-sent JSON events containing complete mapped values.
    Sse,
    /// Newline-delimited JSON containing complete mapped values.
    Ndjson,
    /// Native `OpenAI` chat requests and tool-call streaming.
    OpenAi,
    /// Native Gemini Interactions requests and step streaming.
    GeminiInteractions,
}

/// Credential-free settings for a fixed custom API endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
// These independent wire/capability/consent flags mirror the persisted settings.
#[allow(clippy::struct_excessive_bools)]
pub struct CustomApiConfig {
    /// Full request URL; never expanded from templates or model output.
    pub endpoint: String,
    /// Model identifier, required for native adapters.
    pub model: String,
    /// Request and response wire format.
    pub format: CustomApiFormat,
    /// Native adapters request streamed replies when enabled.
    pub stream: bool,
    /// Header carrying the keychain credential; empty means no authentication.
    pub auth_header: String,
    /// Prefix before the credential, such as `Bearer `.
    pub auth_prefix: String,
    /// Non-secret supplemental headers only.
    pub headers: BTreeMap<String, String>,
    /// JSON template with whole-value placeholders for generic formats.
    pub request_template: String,
    /// JSON template applied to each offered tool definition.
    pub tool_template: String,
    /// JSON Pointer selecting response text or each streamed text delta.
    pub text_pointer: String,
    /// Optional JSON Pointer selecting a terminal flag or stop reason.
    pub done_pointer: String,
    /// JSON Pointer selecting an array of complete tool calls.
    pub tool_calls_pointer: String,
    /// JSON Pointer within a tool call selecting its identifier.
    pub tool_id_pointer: String,
    /// JSON Pointer within a tool call selecting its name.
    pub tool_name_pointer: String,
    /// JSON Pointer within a tool call selecting object or encoded JSON arguments.
    pub tool_arguments_pointer: String,
    /// Optional JSON Pointer selecting input token usage.
    pub input_tokens_pointer: String,
    /// Optional JSON Pointer selecting output token usage.
    pub output_tokens_pointer: String,
    /// Explicit declaration of model tool-call support.
    pub tools: bool,
    /// Explicit declaration of model screenshot support.
    pub vision: bool,
    /// Declared model context window.
    pub max_context: u32,
    /// First-use cloud acknowledgement; only the disclosure command grants it.
    pub disclosure_acknowledged: bool,
    /// Exact endpoint that the user acknowledged.
    pub disclosure_endpoint: String,
}

impl Default for CustomApiConfig {
    fn default() -> Self {
        Self {
            endpoint: String::new(), model: String::new(), format: CustomApiFormat::Json,
            stream: true, auth_header: "Authorization".into(), auth_prefix: "Bearer ".into(),
            headers: BTreeMap::new(),
            request_template: r#"{"model":"{{model}}","system":"{{system_prompt}}","input":"{{user_text}}","max_tokens":"{{max_tokens}}","tools":"{{tools}}"}"#.into(),
            tool_template: r#"{"name":"{{tool_name}}","description":"{{tool_description}}","parameters":"{{tool_parameters}}"}"#.into(),
            text_pointer: "/text".into(), done_pointer: String::new(),
            tool_calls_pointer: "/tool_calls".into(), tool_id_pointer: "/id".into(),
            tool_name_pointer: "/name".into(), tool_arguments_pointer: "/arguments".into(),
            input_tokens_pointer: String::new(), output_tokens_pointer: String::new(),
            tools: false, vision: false, max_context: 32768,
            disclosure_acknowledged: false, disclosure_endpoint: String::new(),
        }
    }
}

impl CustomApiConfig {
    /// Creates the Gemini AI Studio Interactions preset without credentials.
    ///
    /// # Examples
    /// ```
    /// assert!(hamnava_llm::CustomApiConfig::gemini().validate().is_ok());
    /// ```
    #[must_use]
    pub fn gemini() -> Self {
        Self {
            endpoint: "https://generativelanguage.googleapis.com/v1beta/interactions".into(),
            model: "gemini-3.8-flash".into(),
            format: CustomApiFormat::GeminiInteractions,
            auth_header: "x-goog-api-key".into(),
            auth_prefix: String::new(),
            tools: true,
            vision: true,
            ..Self::default()
        }
    }

    /// Creates the Z.ai text/tool preset without credentials or assumed vision.
    ///
    /// # Examples
    /// ```
    /// assert!(!hamnava_llm::CustomApiConfig::zai().vision);
    /// ```
    #[must_use]
    pub fn zai() -> Self {
        Self {
            endpoint: "https://api.z.ai/api/paas/v4/chat/completions".into(),
            model: "glm-5.3".into(),
            format: CustomApiFormat::OpenAi,
            tools: true,
            headers: BTreeMap::from([("Accept-Language".into(), "en-US,en".into())]),
            ..Self::default()
        }
    }

    /// Validates destination, header policy, templates and response mappings.
    ///
    /// # Errors
    /// Rejects unsafe URLs, invalid headers, secret-bearing static headers,
    /// unsupported placeholders and malformed JSON Pointer mappings.
    ///
    /// # Examples
    /// ```
    /// assert!(hamnava_llm::CustomApiConfig::gemini().validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), ProviderError> {
        NetPolicy::custom_endpoint(&self.endpoint)?;
        if self.max_context == 0 || self.model.len() > 1024 {
            return Err(invalid("invalid model or context window"));
        }
        if matches!(
            self.format,
            CustomApiFormat::OpenAi | CustomApiFormat::GeminiInteractions
        ) && self.model.trim().is_empty()
        {
            return Err(invalid("a model is required for this adapter"));
        }
        if self.headers.len() > 32
            || self
                .headers
                .iter()
                .map(|(k, v)| k.len().saturating_add(v.len()))
                .fold(0usize, usize::saturating_add)
                > 65536
        {
            return Err(invalid("too many or oversized headers"));
        }
        if !self.auth_header.is_empty() {
            reqwest::header::HeaderName::from_bytes(self.auth_header.as_bytes())
                .map_err(|_| invalid("invalid authentication header name"))?;
            if transport_header(&self.auth_header) || self.auth_header.len() > 128 {
                return Err(invalid("authentication cannot override transport headers"));
            }
            reqwest::header::HeaderValue::from_str(&self.auth_prefix)
                .map_err(|_| invalid("invalid authentication prefix"))?;
            if self.auth_prefix.len() > 1024 {
                return Err(invalid("authentication prefix is too long"));
            }
        }
        for (name, value) in &self.headers {
            let lower = name.to_ascii_lowercase();
            if transport_header(name)
                || name.eq_ignore_ascii_case(&self.auth_header)
                || matches!(
                    lower.as_str(),
                    "authorization"
                        | "proxy-authorization"
                        | "cookie"
                        | "set-cookie"
                        | "x-api-key"
                        | "x-goog-api-key"
                )
            {
                return Err(invalid(
                    "credentials and transport overrides are not allowed in static headers",
                ));
            }
            reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| invalid("invalid static header name"))?;
            reqwest::header::HeaderValue::from_str(value)
                .map_err(|_| invalid("invalid static header value"))?;
        }
        if matches!(
            self.format,
            CustomApiFormat::Json | CustomApiFormat::Sse | CustomApiFormat::Ndjson
        ) {
            validate_template(self)?;
            for pointer in [
                &self.text_pointer,
                &self.done_pointer,
                &self.tool_calls_pointer,
                &self.tool_id_pointer,
                &self.tool_name_pointer,
                &self.tool_arguments_pointer,
                &self.input_tokens_pointer,
                &self.output_tokens_pointer,
            ] {
                validate_pointer(pointer)?;
            }
            if self.tools
                && (self.tool_calls_pointer.is_empty()
                    || self.tool_name_pointer.is_empty()
                    || self.tool_arguments_pointer.is_empty())
            {
                return Err(invalid(
                    "tool-capable endpoints require complete tool-call mappings",
                ));
            }
        }
        Ok(())
    }

    /// Whether the exact configured destination has been disclosed or is local.
    ///
    /// # Examples
    /// ```
    /// assert!(!hamnava_llm::CustomApiConfig::gemini().is_disclosed());
    /// ```
    #[must_use]
    pub fn is_disclosed(&self) -> bool {
        !self.data_leaves_device()
            || (self.disclosure_acknowledged && self.disclosure_endpoint == self.endpoint)
    }

    /// Whether this endpoint is outside the explicit loopback exemption.
    ///
    /// # Examples
    /// ```
    /// assert!(hamnava_llm::CustomApiConfig::gemini().data_leaves_device());
    /// ```
    #[must_use]
    pub fn data_leaves_device(&self) -> bool {
        url::Url::parse(&self.endpoint)
            .ok()
            .and_then(|u| u.host().map(|h| h.to_owned()))
            .map_or(true, |host| match host {
                url::Host::Domain(name) => !name.eq_ignore_ascii_case("localhost"),
                url::Host::Ipv4(ip) => !ip.is_loopback(),
                url::Host::Ipv6(ip) => !ip.is_loopback(),
            })
    }
}

fn transport_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "content-type"
            | "connection"
            | "transfer-encoding"
            | "upgrade"
            | "proxy-connection"
            | "forwarded"
            | "x-forwarded-host"
            | "x-forwarded-for"
    )
}

fn validate_pointer(pointer: &str) -> Result<(), ProviderError> {
    if pointer.len() > 1024 || (!pointer.is_empty() && !pointer.starts_with('/')) {
        return Err(invalid("response mappings must be JSON Pointers"));
    }
    let mut chars = pointer.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return Err(invalid("invalid JSON Pointer escape"));
        }
    }
    Ok(())
}

pub(super) fn invalid(message: &str) -> ProviderError {
    // Never include untrusted values, bodies, keys or template snippets.
    ProviderError::BadResponse(message.to_owned())
}
