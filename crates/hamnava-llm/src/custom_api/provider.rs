//! Keychain-backed requests to immutable policy-validated destinations.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{stream::BoxStream, StreamExt};
use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::{Secret, SecretKey, SecretStore};
use serde_json::Value;

use super::config::{invalid, CustomApiConfig, CustomApiFormat};
use super::response::decode_json;
use super::stream::StreamDecoder;
use super::template::build_request;
use super::MAX_RESPONSE_BYTES;
use crate::{Capabilities, ChatEvent, ChatRequest, Provider, ProviderError, ProviderId};

/// Custom HTTP/JSON provider with native Gemini/OpenAI wire adapters.
pub struct CustomApiProvider {
    config: CustomApiConfig,
    net: Arc<NetClient>,
    secrets: Arc<dyn SecretStore>,
}

impl CustomApiProvider {
    /// Stores an immutable configuration snapshot; requests validate before I/O.
    ///
    /// # Examples
    /// ```no_run
    /// # use std::sync::Arc;
    /// # use hamnava_llm::{CustomApiProvider, CustomApiConfig};
    /// # use hamnava_net::NetClient;
    /// # fn example(secrets: Arc<dyn hamnava_secrets::SecretStore>) -> Result<(), hamnava_net::NetError> {
    /// let provider = CustomApiProvider::new(CustomApiConfig::gemini(), NetClient::shared()?, secrets);
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub const fn new(
        config: CustomApiConfig,
        net: Arc<NetClient>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            config,
            net,
            secrets,
        }
    }

    pub(crate) fn is_available(&self) -> bool {
        !self.config.endpoint.is_empty()
            && (self.config.auth_header.is_empty() || self.secrets.is_available())
    }
}

/// Encodes a credential bound to its exact destination, for keychain storage only.
///
/// # Errors
/// Rejects unsafe destinations and invalid header values. The returned Secret
/// must never be serialized to configuration or exposed to the frontend.
///
/// # Examples
/// ```
/// let secret = hamnava_llm::custom_api_credential("https://example.com/infer".into(), "test-key".into());
/// assert!(secret.is_ok());
/// ```
pub fn custom_api_credential(endpoint: String, key: String) -> Result<Secret, ProviderError> {
    NetPolicy::custom_endpoint(&endpoint)?;
    reqwest::header::HeaderValue::from_str(&key)
        .map_err(|_| invalid("invalid API key header value"))?;
    if key.is_empty() || key.len() > 8192 {
        return Err(invalid("API key is empty or too large"));
    }
    Ok(Secret::new(
        Value::Object(serde_json::Map::from_iter([
            ("endpoint".into(), Value::String(endpoint)),
            ("key".into(), Value::String(key)),
        ]))
        .to_string(),
    ))
}

/// Extracts a custom API key only when its saved endpoint exactly matches.
///
/// The returned secret is for native request construction only and must never
/// be serialized or returned to a webview.
///
/// # Errors
/// Returns [`ProviderError::Auth`] if the saved credential is malformed or
/// belongs to a different endpoint.
///
/// # Examples
/// ```
/// # fn main() -> Result<(), hamnava_llm::ProviderError> {
/// use hamnava_llm::{custom_api_credential, custom_api_key_for_endpoint};
///
/// let stored = custom_api_credential("https://example.com/infer".into(), "key".into())?;
/// let key = custom_api_key_for_endpoint(&stored, "https://example.com/infer")?;
/// assert_eq!(key.expose(), "key");
/// # Ok(())
/// # }
/// ```
pub fn custom_api_key_for_endpoint(
    secret: &Secret,
    endpoint: &str,
) -> Result<Secret, ProviderError> {
    let mut value: Value = serde_json::from_str(secret.expose())
        .map_err(|_| ProviderError::Auth("custom API key must be saved again".into()))?;
    if value.get("endpoint").and_then(Value::as_str) != Some(endpoint) {
        return Err(ProviderError::Auth(
            "save a new API key for this endpoint".into(),
        ));
    }
    match value.get_mut("key").map(Value::take) {
        Some(Value::String(key)) => Ok(Secret::new(key)),
        _ => Err(ProviderError::Auth("custom API key is missing".into())),
    }
}

fn transport_error(error: &reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout
    } else {
        ProviderError::Network("custom API connection failed".into())
    }
}

#[async_trait::async_trait]
impl Provider for CustomApiProvider {
    fn id(&self) -> ProviderId {
        ProviderId::CustomApi
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            tools: self.config.tools,
            vision: self.config.vision,
            streaming: self.config.format != CustomApiFormat::Json
                && (matches!(
                    self.config.format,
                    CustomApiFormat::Sse | CustomApiFormat::Ndjson
                ) || self.config.stream),
            max_context: self.config.max_context,
        }
    }

    fn data_leaves_device(&self) -> bool {
        self.config.data_leaves_device()
    }

    async fn complete(
        &self,
        request: ChatRequest,
    ) -> Result<BoxStream<'static, Result<ChatEvent, ProviderError>>, ProviderError> {
        let body = build_request(&self.config, &request)?;
        let bytes = serde_json::to_vec(&body).map_err(|_| invalid("could not encode request"))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(invalid("request exceeded its size limit"));
        }
        let policy = NetPolicy::custom_endpoint(&self.config.endpoint)?;
        let host = AllowedHost::parse(&self.config.endpoint, &policy)?;
        let authentication = if self.config.auth_header.is_empty() {
            None
        } else {
            let secrets = Arc::clone(&self.secrets);
            let stored =
                tokio::task::spawn_blocking(move || secrets.require(SecretKey::CustomApiKey))
                    .await
                    .map_err(|_| {
                        ProviderError::SecretUnavailable(
                            "could not load custom API credential".into(),
                        )
                    })??;
            let key = custom_api_key_for_endpoint(&stored, &self.config.endpoint)?;
            Some(Secret::new(format!(
                "{}{}",
                self.config.auth_prefix,
                key.expose()
            )))
        };
        let mut borrowed: Vec<(&str, &str)> = self
            .config
            .headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        if let Some(auth) = &authentication {
            borrowed.push((&self.config.auth_header, auth.expose()));
        }
        let response = self
            .net
            .post_json_with_headers(&host, &bytes, &borrowed)
            .await
            .map_err(|error| match error {
                hamnava_net::NetError::Request(error) => transport_error(&error),
                other @ hamnava_net::NetError::Denied(_) => other.into(),
            })?;
        drop(borrowed);
        drop(authentication);
        if !response.status().is_success() {
            return Err(match response.status().as_u16() {
                401 | 403 => ProviderError::Auth("custom API rejected the credential".into()),
                429 => ProviderError::RateLimit {
                    retry_after: Duration::from_secs(
                        response
                            .headers()
                            .get("retry-after")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.parse::<u64>().ok())
                            .unwrap_or(5)
                            .min(3600),
                    ),
                },
                status => invalid(&format!("custom API returned HTTP {status}")),
            });
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE_BYTES as u64)
        {
            return Err(invalid("response exceeded its size limit"));
        }
        let config = self.config.clone();
        let streaming = self.capabilities().streaming;
        let stream = async_stream::try_stream! {
            yield ChatEvent::Started { message_id: uuid::Uuid::new_v4().to_string() };
            let byte_stream = response.bytes_stream();
            futures_util::pin_mut!(byte_stream);
            if streaming {
                let mut decoder = StreamDecoder::new(config);
                while let Some(chunk) = byte_stream.next().await {
                    let chunk = chunk.map_err(|error| transport_error(&error))?;
                    let events = decoder.feed(&chunk)?;
                    let complete = events.iter().any(|event| matches!(event, ChatEvent::Done {..}));
                    for event in events { yield event; }
                    if complete { break; }
                }
                for event in decoder.finish()? { yield event; }
            } else {
                let mut bytes = Vec::new();
                while let Some(chunk) = byte_stream.next().await {
                    let chunk = chunk.map_err(|error| transport_error(&error))?;
                    if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES { Err(invalid("response exceeded its size limit"))?; }
                    bytes.extend_from_slice(&chunk);
                }
                let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid("response is not valid JSON"))?;
                for event in decode_json(&config, &value)? { yield event; }
            }
        };
        Ok(Box::pin(stream))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_cannot_be_forwarded_to_a_changed_endpoint() {
        let stored =
            custom_api_credential("https://example.com/infer".into(), "secret-value".into())
                .unwrap();
        assert!(custom_api_key_for_endpoint(&stored, "https://example.com/infer").is_ok());
        let error =
            custom_api_key_for_endpoint(&stored, "https://other.example/infer").unwrap_err();
        assert!(!error.to_string().contains("secret-value"));
        assert!(!format!("{stored:?}").contains("secret-value"));
    }
}
