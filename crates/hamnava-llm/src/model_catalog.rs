use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::Secret;
use reqwest::StatusCode;
use serde_json::Value;
use url::Url;

use crate::error::ProviderError;
use crate::CustomApiConfig;

const ANTHROPIC_VERSION: &str = "2023-06-01";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_CATALOG_MODELS: usize = 5_000;
const MAX_CATALOG_PAGES: usize = 100;
const MAX_MODEL_ID_BYTES: usize = 1_024;
const MAX_CURSOR_BYTES: usize = 2_048;

/// Provider destination and wire format used to list model identifiers.
pub enum ModelCatalogSource {
    /// A local Ollama server.
    Ollama {
        /// Base URL of the local Ollama instance.
        endpoint: String,
    },
    /// Anthropic's public model catalog.
    Anthropic,
    /// An OpenAI-compatible catalog under this base URL.
    OpenAiCompat {
        /// API base URL, optionally including `/chat/completions`.
        base_url: String,
    },
    /// The built-in Gemini Interactions catalog.
    Gemini {
        /// Credential-free settings for the built-in Gemini preset.
        config: CustomApiConfig,
    },
    /// The built-in Z.ai OpenAI-compatible catalog.
    Zai {
        /// Credential-free settings for the built-in Z.ai preset.
        config: CustomApiConfig,
    },
}

impl ModelCatalogSource {
    /// Validates the endpoint and provider preset without making a network request.
    ///
    /// # Errors
    /// Returns a policy or configuration error if this source is malformed or
    /// is not one of the supported provider destinations.
    ///
    /// # Examples
    /// ```
    /// use hamnava_llm::ModelCatalogSource;
    ///
    /// let source = ModelCatalogSource::Ollama {
    ///     endpoint: "http://127.0.0.1:11434".into(),
    /// };
    /// assert!(source.validate().is_ok());
    /// ```
    pub fn validate(&self) -> Result<(), ProviderError> {
        catalog_request(self).map(|_| ())
    }
}

/// Lists available model identifiers from a supported provider catalog.
///
/// Cloud providers require `credential`; Ollama does not. Model identifiers
/// are sorted and deduplicated. Pagination is cursor-based and always targets
/// the original validated provider URL.
///
/// # Errors
/// Returns [`ProviderError::Auth`] when a required credential is missing or
/// rejected, [`ProviderError::BadResponse`] for malformed or oversized
/// catalogs, or a network/policy error when the request cannot be completed.
///
/// # Examples
/// ```no_run
/// # async fn example() -> Result<(), hamnava_llm::ProviderError> {
/// use std::sync::Arc;
/// use hamnava_llm::{list_models, ModelCatalogSource};
/// use hamnava_net::NetClient;
///
/// let client = Arc::new(NetClient::new()?);
/// let models = list_models(
///     ModelCatalogSource::Ollama {
///         endpoint: "http://127.0.0.1:11434".into(),
///     },
///     None,
///     client,
/// )
/// .await?;
/// # let _ = models;
/// # Ok(())
/// # }
/// ```
pub async fn list_models(
    source: ModelCatalogSource,
    credential: Option<Secret>,
    net: Arc<NetClient>,
) -> Result<Vec<String>, ProviderError> {
    let request = catalog_request(&source)?;
    let headers = catalog_headers(&source, credential)?;
    let mut accumulator = CatalogAccumulator::default();
    let mut cursor = None;

    for _ in 0..MAX_CATALOG_PAGES {
        let url = page_url(&request.url, request.pagination, cursor.as_deref());
        let host = AllowedHost::parse(url.as_str(), &request.policy)?;
        let body = fetch_catalog_page(&net, &host, &headers).await?;
        let page = parse_catalog_page(&source, &body)?;
        cursor = accumulator.push(page)?;
        if cursor.is_none() {
            return Ok(accumulator.finish());
        }
    }

    Err(ProviderError::BadResponse(
        "model catalog exceeded the page limit".into(),
    ))
}

struct CatalogRequest {
    url: Url,
    policy: NetPolicy,
    pagination: Pagination,
}

#[derive(Clone, Copy)]
enum Pagination {
    None,
    Anthropic,
    Gemini,
}

fn catalog_request(source: &ModelCatalogSource) -> Result<CatalogRequest, ProviderError> {
    let (url, policy, pagination) = match source {
        ModelCatalogSource::Ollama { endpoint } => (
            append_path(endpoint, "/api/tags")?,
            NetPolicy::new(None)?,
            Pagination::None,
        ),
        ModelCatalogSource::Anthropic => (
            Url::parse("https://api.anthropic.com/v1/models")
                .map_err(|_| bad_catalog_response())?,
            NetPolicy::new(None)?,
            Pagination::Anthropic,
        ),
        ModelCatalogSource::OpenAiCompat { base_url } => {
            let base = strip_chat_completions(base_url);
            (
                append_path(base, "/models")?,
                NetPolicy::new(Some(base_url))?,
                Pagination::None,
            )
        }
        ModelCatalogSource::Gemini { config } => {
            require_preset(config, &CustomApiConfig::gemini())?;
            config.validate()?;
            (
                fixed_path(config.endpoint.as_str(), "/v1beta/models")?,
                NetPolicy::custom_endpoint(&config.endpoint)?,
                Pagination::Gemini,
            )
        }
        ModelCatalogSource::Zai { config } => {
            require_preset(config, &CustomApiConfig::zai())?;
            config.validate()?;
            (
                fixed_path(config.endpoint.as_str(), "/api/paas/v4/models")?,
                NetPolicy::custom_endpoint(&config.endpoint)?,
                Pagination::None,
            )
        }
    };

    AllowedHost::parse(url.as_str(), &policy)?;
    Ok(CatalogRequest {
        url,
        policy,
        pagination,
    })
}

fn require_preset(config: &CustomApiConfig, preset: &CustomApiConfig) -> Result<(), ProviderError> {
    if config.endpoint != preset.endpoint
        || config.format != preset.format
        || config.auth_header != preset.auth_header
        || config.auth_prefix != preset.auth_prefix
    {
        return Err(ProviderError::BadResponse(
            "model discovery is available only for the built-in provider preset".into(),
        ));
    }
    Ok(())
}

fn strip_chat_completions(base_url: &str) -> &str {
    let trimmed = base_url.trim_end_matches('/');
    trimmed.strip_suffix("/chat/completions").unwrap_or(trimmed)
}

fn append_path(base: &str, suffix: &str) -> Result<Url, ProviderError> {
    let mut url = Url::parse(base).map_err(|_| bad_catalog_response())?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ProviderError::BadResponse(
            "model catalog endpoint must not contain a query or fragment".into(),
        ));
    }
    let path = format!("{}{suffix}", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url)
}

fn fixed_path(endpoint: &str, path: &str) -> Result<Url, ProviderError> {
    let mut url = Url::parse(endpoint).map_err(|_| bad_catalog_response())?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ProviderError::BadResponse(
            "model catalog endpoint must not contain a query or fragment".into(),
        ));
    }
    url.set_path(path);
    Ok(url)
}

fn page_url(base: &Url, pagination: Pagination, cursor: Option<&str>) -> Url {
    let mut url = base.clone();
    match pagination {
        Pagination::None => {}
        Pagination::Anthropic => {
            let mut query = url.query_pairs_mut();
            query.append_pair("limit", "1000");
            if let Some(cursor) = cursor {
                query.append_pair("after_id", cursor);
            }
        }
        Pagination::Gemini => {
            if let Some(cursor) = cursor {
                url.query_pairs_mut().append_pair("pageToken", cursor);
            }
        }
    }
    url
}

fn catalog_headers(
    source: &ModelCatalogSource,
    credential: Option<Secret>,
) -> Result<Vec<(String, Secret)>, ProviderError> {
    let mut headers = Vec::new();
    match source {
        ModelCatalogSource::Ollama { .. } => Ok(headers),
        ModelCatalogSource::Anthropic => {
            let key = required_credential(credential)?;
            headers.push((
                "anthropic-version".into(),
                Secret::new(ANTHROPIC_VERSION.into()),
            ));
            headers.push(("x-api-key".into(), key));
            Ok(headers)
        }
        ModelCatalogSource::OpenAiCompat { .. } => {
            let key = required_credential(credential)?;
            headers.push((
                "authorization".into(),
                Secret::new(format!("Bearer {}", key.expose())),
            ));
            Ok(headers)
        }
        ModelCatalogSource::Gemini { config } | ModelCatalogSource::Zai { config } => {
            headers.extend(
                config
                    .headers
                    .iter()
                    .map(|(name, value)| (name.clone(), Secret::new(value.clone()))),
            );
            if config.auth_header.is_empty() {
                drop(credential);
            } else {
                let key = required_credential(credential)?;
                let value = format!("{}{}", config.auth_prefix, key.expose());
                headers.push((config.auth_header.clone(), Secret::new(value)));
            }
            Ok(headers)
        }
    }
}

fn required_credential(credential: Option<Secret>) -> Result<Secret, ProviderError> {
    credential.ok_or_else(|| ProviderError::Auth("API key is required".into()))
}

async fn fetch_catalog_page(
    net: &NetClient,
    host: &AllowedHost,
    headers: &[(String, Secret)],
) -> Result<Vec<u8>, ProviderError> {
    let borrowed_headers: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.expose()))
        .collect();
    let response = net.get_with_headers(host, &borrowed_headers).await?;
    if !response.status().is_success() {
        return Err(classify_status(response.status(), response.headers()));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(ProviderError::BadResponse(
            "model catalog response exceeded its size limit".into(),
        ));
    }

    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk =
            chunk.map_err(|error| ProviderError::from(hamnava_net::NetError::from(error)))?;
        if body
            .len()
            .checked_add(chunk.len())
            .map_or(true, |length| length > MAX_RESPONSE_BYTES)
        {
            return Err(ProviderError::BadResponse(
                "model catalog response exceeded its size limit".into(),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn classify_status(status: StatusCode, headers: &reqwest::header::HeaderMap) -> ProviderError {
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        ProviderError::Auth("provider rejected the model catalog request".into())
    } else if status == StatusCode::TOO_MANY_REQUESTS {
        let seconds = headers
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(1)
            .min(3600);
        ProviderError::RateLimit {
            retry_after: Duration::from_secs(seconds),
        }
    } else if status.is_server_error() {
        ProviderError::Network("provider returned a server error".into())
    } else {
        ProviderError::BadResponse(format!("model catalog request returned HTTP {status}"))
    }
}

struct CatalogPage {
    ids: Vec<String>,
    next_cursor: Option<String>,
}

#[derive(Default)]
struct CatalogAccumulator {
    ids: Vec<String>,
    cursors: HashSet<String>,
    pages: usize,
}

impl CatalogAccumulator {
    fn push(&mut self, page: CatalogPage) -> Result<Option<String>, ProviderError> {
        self.pages = self.pages.checked_add(1).ok_or_else(bad_catalog_response)?;
        if self.pages > MAX_CATALOG_PAGES
            || self.ids.len().saturating_add(page.ids.len()) > MAX_CATALOG_MODELS
        {
            return Err(ProviderError::BadResponse(
                "model catalog exceeded its item limit".into(),
            ));
        }
        self.ids.extend(page.ids);

        let Some(cursor) = page.next_cursor else {
            return Ok(None);
        };
        if cursor.len() > MAX_CURSOR_BYTES || !self.cursors.insert(cursor.clone()) {
            return Err(ProviderError::BadResponse(
                "model catalog returned an invalid pagination cursor".into(),
            ));
        }
        Ok(Some(cursor))
    }

    fn finish(mut self) -> Vec<String> {
        self.ids.sort_unstable();
        self.ids.dedup();
        self.ids
    }
}

fn parse_catalog_page(
    source: &ModelCatalogSource,
    body: &[u8],
) -> Result<CatalogPage, ProviderError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| bad_catalog_response())?;
    let (mut ids, next_cursor) = match source {
        ModelCatalogSource::Ollama { .. } => (read_ids(&value, "models", "name")?, None),
        ModelCatalogSource::Anthropic => {
            let ids = read_ids(&value, "data", "id")?;
            let has_more = value
                .get("has_more")
                .and_then(Value::as_bool)
                .ok_or_else(bad_catalog_response)?;
            let cursor = if has_more {
                Some(
                    value
                        .get("last_id")
                        .and_then(Value::as_str)
                        .filter(|cursor| !cursor.is_empty())
                        .ok_or_else(bad_catalog_response)?
                        .to_string(),
                )
            } else {
                None
            };
            (ids, cursor)
        }
        ModelCatalogSource::OpenAiCompat { .. } | ModelCatalogSource::Zai { .. } => {
            (read_ids(&value, "data", "id")?, None)
        }
        ModelCatalogSource::Gemini { .. } => {
            let models = value
                .get("models")
                .and_then(Value::as_array)
                .ok_or_else(bad_catalog_response)?;
            let mut ids = Vec::new();
            for model in models {
                let name = model
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(bad_catalog_response)?;
                let methods = model
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .ok_or_else(bad_catalog_response)?;
                if !methods
                    .iter()
                    .any(|method| method.as_str() == Some("generateContent"))
                {
                    continue;
                }
                ids.push(name.strip_prefix("models/").unwrap_or(name).to_string());
            }
            let cursor = match value.get("nextPageToken") {
                None | Some(Value::Null) => None,
                Some(Value::String(cursor)) if cursor.is_empty() => None,
                Some(Value::String(cursor)) => Some(cursor.clone()),
                Some(_) => return Err(bad_catalog_response()),
            };
            (ids, cursor)
        }
    };

    validate_model_ids(&ids)?;
    ids.sort_unstable();
    ids.dedup();
    Ok(CatalogPage { ids, next_cursor })
}

fn read_ids(value: &Value, array_key: &str, id_key: &str) -> Result<Vec<String>, ProviderError> {
    value
        .get(array_key)
        .and_then(Value::as_array)
        .ok_or_else(bad_catalog_response)?
        .iter()
        .map(|item| {
            item.get(id_key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(bad_catalog_response)
        })
        .collect()
}

fn validate_model_ids(ids: &[String]) -> Result<(), ProviderError> {
    if ids.iter().any(|id| {
        id.trim().is_empty() || id.len() > MAX_MODEL_ID_BYTES || id.chars().any(char::is_control)
    }) {
        return Err(bad_catalog_response());
    }
    Ok(())
}

fn bad_catalog_response() -> ProviderError {
    ProviderError::BadResponse("provider returned an invalid model catalog".into())
}

#[cfg(test)]
mod tests {
    use super::{
        catalog_headers, page_url, parse_catalog_page, CatalogAccumulator, CatalogPage,
        ModelCatalogSource, Pagination,
    };
    use crate::error::ProviderError;
    use hamnava_secrets::Secret;
    use serde_json::{json, Value};
    use url::Url;

    fn parse(source: &ModelCatalogSource, body: &Value) -> Result<CatalogPage, ProviderError> {
        let bytes = serde_json::to_vec(body).expect("fixture serializes");
        parse_catalog_page(source, &bytes)
    }

    #[test]
    fn ollama_catalog_returns_sorted_unique_tags() {
        let page = parse(
            &ModelCatalogSource::Ollama {
                endpoint: "http://127.0.0.1:11434".into(),
            },
            &json!({"models":[
                {"name":"qwen3-vl:8b"},
                {"name":"gemma3:4b"},
                {"name":"gemma3:4b"}
            ]}),
        )
        .expect("valid Ollama tags");

        assert_eq!(page.ids, ["gemma3:4b", "qwen3-vl:8b"]);
        assert_eq!(page.next_cursor, None);
    }

    #[test]
    fn anthropic_catalog_page_exposes_cursor_for_complete_pagination() {
        let page = parse(
            &ModelCatalogSource::Anthropic,
            &json!({
                "data":[{"id":"claude-haiku-5-5"},{"id":"claude-opus-5-5"}],
                "has_more":true,
                "last_id":"claude-opus-5-5"
            }),
        )
        .expect("valid Anthropic model page");

        assert_eq!(page.ids, ["claude-haiku-5-5", "claude-opus-5-5"]);
        assert_eq!(page.next_cursor.as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn anthropic_catalog_paginates_all_ids_and_rejects_malformed_pages() {
        let first = parse(
            &ModelCatalogSource::Anthropic,
            &json!({
                "data":[{"id":"claude-sonnet-5-5"},{"id":"claude-haiku-5-5"}],
                "has_more":true,
                "last_id":"claude-haiku-5-5"
            }),
        )
        .expect("valid first page");
        let second = parse(
            &ModelCatalogSource::Anthropic,
            &json!({
                "data":[{"id":"claude-haiku-5-5"},{"id":"claude-opus-5-5"}],
                "has_more":false
            }),
        )
        .expect("valid final page");
        let mut accumulator = CatalogAccumulator::default();

        assert_eq!(
            accumulator.push(first).expect("first page"),
            Some("claude-haiku-5-5".into())
        );
        assert_eq!(accumulator.push(second).expect("final page"), None);
        assert_eq!(
            accumulator.finish(),
            ["claude-haiku-5-5", "claude-opus-5-5", "claude-sonnet-5-5"]
        );
        assert!(matches!(
            parse(
                &ModelCatalogSource::Anthropic,
                &json!({"data":[],"has_more":true}),
            ),
            Err(ProviderError::BadResponse(_))
        ));
    }

    #[test]
    fn anthropic_catalog_rejects_has_more_without_a_cursor() {
        let result = parse(
            &ModelCatalogSource::Anthropic,
            &json!({"data":[{"id":"claude-sonnet-5-5"}],"has_more":true}),
        );

        assert!(matches!(result, Err(ProviderError::BadResponse(_))));
    }

    #[test]
    fn anthropic_pagination_encodes_cursor_on_fixed_provider_origin() {
        let base = Url::parse("https://api.anthropic.com/v1/models").expect("valid test URL");
        let url = page_url(&base, Pagination::Anthropic, Some("model/id?part&two"));

        assert_eq!(url.host_str(), Some("api.anthropic.com"));
        assert_eq!(
            url.query_pairs()
                .find(|(name, _)| name == "after_id")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some("model/id?part&two")
        );
    }

    #[test]
    fn repeated_anthropic_cursor_is_rejected() {
        let mut accumulator = CatalogAccumulator::default();
        let page = || CatalogPage {
            ids: Vec::new(),
            next_cursor: Some("same-cursor".into()),
        };

        assert_eq!(
            accumulator.push(page()).expect("first cursor"),
            Some("same-cursor".into())
        );
        assert!(matches!(
            accumulator.push(page()),
            Err(ProviderError::BadResponse(_))
        ));
    }

    #[test]
    fn openai_compatible_catalog_reads_model_ids() {
        let page = parse(
            &ModelCatalogSource::OpenAiCompat {
                base_url: "https://openrouter.ai/api/v1".into(),
            },
            &json!({"data":[{"id":"openai/gpt-4o-mini"},{"id":"google/gemini-3.8-flash"}]}),
        )
        .expect("valid OpenAI-compatible model list");

        assert_eq!(page.ids, ["google/gemini-3.8-flash", "openai/gpt-4o-mini"]);
    }

    #[test]
    fn gemini_catalog_strips_resource_prefix_and_ignores_non_generation_models() {
        let page = parse(
            &ModelCatalogSource::Gemini {
                config: crate::CustomApiConfig::gemini(),
            },
            &json!({"models":[
                {"name":"models/gemini-3.8-flash","supportedGenerationMethods":["generateContent"]},
                {"name":"models/text-embedding","supportedGenerationMethods":["embedContent"]}
            ]}),
        )
        .expect("valid Gemini model list");

        assert_eq!(page.ids, ["gemini-3.8-flash"]);
        assert_eq!(page.next_cursor, None);
    }

    #[test]
    fn zai_catalog_reads_openai_model_ids() {
        let page = parse(
            &ModelCatalogSource::Zai {
                config: crate::CustomApiConfig::zai(),
            },
            &json!({"data":[{"id":"glm-5.3"},{"id":"glm-4.6v"}]}),
        )
        .expect("valid Z.ai model list");

        assert_eq!(page.ids, ["glm-4.6v", "glm-5.3"]);
    }

    #[test]
    fn malformed_catalog_response_is_rejected() {
        let result = parse(
            &ModelCatalogSource::Ollama {
                endpoint: "http://127.0.0.1:11434".into(),
            },
            &json!({"models":"not-an-array"}),
        );

        assert!(matches!(result, Err(ProviderError::BadResponse(_))));
    }

    #[test]
    fn malformed_json_is_rejected_without_echoing_the_body() {
        let source = ModelCatalogSource::Anthropic;
        let result = parse_catalog_page(&source, b"sensitive malformed response");

        let Err(ProviderError::BadResponse(message)) = result else {
            panic!("malformed JSON must be rejected");
        };
        assert!(!message.contains("sensitive malformed response"));
    }

    #[test]
    fn anthropic_credentials_are_used_only_as_request_headers() {
        let headers = catalog_headers(
            &ModelCatalogSource::Anthropic,
            Some(Secret::new("api-key".into())),
        )
        .expect("credential is present");

        assert_eq!(headers[0].0, "anthropic-version");
        assert_eq!(headers[0].1.expose(), "2023-06-01");
        assert_eq!(headers[1].0, "x-api-key");
        assert_eq!(headers[1].1.expose(), "api-key");
    }
}
