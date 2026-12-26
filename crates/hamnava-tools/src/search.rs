//! Web search behind one trait: Tavily on the user's own key, the Hamnava
//! proxy under credits, or nothing (a plain refusal the run can carry on
//! from).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::ToolsError;

/// The most hits one search returns.
pub const MAX_HITS: usize = 8;
/// The longest snippet, in characters.
pub const MAX_SNIPPET_CHARS: usize = 300;
/// Tavily's search endpoint.
const TAVILY_ENDPOINT: &str = "https://api.tavily.com/search";
/// How long one search may take.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(15);
/// The largest search response read.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// What a run hears when no search is set up.
const NO_SEARCH: &str = "Web search needs a Tavily key in Settings, or Hamnava credits.";
const UNAVAILABLE: &str = "Web search is temporarily unavailable; try again later.";

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    /// The page title.
    pub title: String,
    /// The page address.
    pub url: String,
    /// A short extract, at most [`MAX_SNIPPET_CHARS`] characters.
    pub snippet: String,
}

/// Something that can search the web.
#[async_trait]
pub trait SearchProvider: Send + Sync {
    /// At most [`MAX_HITS`] results for `query`.
    ///
    /// # Errors
    /// [`ToolsError::Unsupported`] with a sentence the model can relay.
    async fn search(&self, query: &str) -> Result<Vec<SearchHit>, ToolsError>;
}

/// Supplies the Hamnava account's bearer token for the proxy.
#[async_trait]
pub trait SearchAuth: Send + Sync {
    /// A fresh access token for the signed-in account.
    ///
    /// # Errors
    /// [`ToolsError::Unsupported`] when no one is signed in.
    async fn bearer(&self) -> Result<Zeroizing<String>, ToolsError>;
}

fn refused(sentence: &str) -> ToolsError {
    ToolsError::Unsupported(sentence.to_owned())
}

/// `text` cut to `max` characters.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Hits with an `http(s)` address, capped and clipped.
fn tidy(hits: impl IntoIterator<Item = SearchHit>) -> Vec<SearchHit> {
    hits.into_iter()
        .filter(|hit| {
            url::Url::parse(&hit.url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        })
        .take(MAX_HITS)
        .map(|hit| SearchHit {
            title: clip(&hit.title, MAX_SNIPPET_CHARS),
            url: hit.url,
            snippet: clip(&hit.snippet, MAX_SNIPPET_CHARS),
        })
        .collect()
}

fn checked_query(query: &str) -> Result<&str, ToolsError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(refused(
            "The search query is empty; say what to search for.",
        ));
    }
    Ok(query)
}

fn client() -> Result<reqwest::Client, ToolsError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(SEARCH_TIMEOUT)
        .build()
        .map_err(|error| ToolsError::Io(std::io::Error::other(error)))
}

/// Sends `body` with `token` and returns the response bytes, or the
/// sentence for its status (`unauthorized` is the 401 sentence).
async fn post(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    body: &serde_json::Value,
    unauthorized: &str,
) -> Result<Vec<u8>, ToolsError> {
    let response = client
        .post(url)
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .map_err(|_| refused(UNAVAILABLE))?;
    let status = response.status().as_u16();
    match status {
        200..=299 => {}
        401 | 403 => return Err(refused(unauthorized)),
        402 => return Err(refused("Hamnava credits ran out, so web search is off.")),
        429 | 432 | 433 => {
            return Err(refused(
                "Web search is busy or over its limit; try again later.",
            ))
        }
        _ => return Err(refused(UNAVAILABLE)),
    }
    let bytes = response.bytes().await.map_err(|_| refused(UNAVAILABLE))?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(refused(UNAVAILABLE));
    }
    Ok(bytes.to_vec())
}

/// Search with the user's own Tavily key.
pub struct TavilySearch {
    client: reqwest::Client,
    api_key: Zeroizing<String>,
    endpoint: String,
}

impl std::fmt::Debug for TavilySearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TavilySearch").finish_non_exhaustive()
    }
}

impl TavilySearch {
    /// Search on `api_key`.
    ///
    /// # Errors
    /// [`ToolsError::Io`] when the HTTP client cannot start.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::search::TavilySearch;
    /// let _search = TavilySearch::new(zeroize::Zeroizing::new("tvly-key".into())).unwrap();
    /// ```
    pub fn new(api_key: Zeroizing<String>) -> Result<Self, ToolsError> {
        Ok(Self {
            client: client()?,
            api_key,
            endpoint: TAVILY_ENDPOINT.to_owned(),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_endpoint(
        api_key: Zeroizing<String>,
        endpoint: String,
    ) -> Result<Self, ToolsError> {
        Ok(Self {
            client: client()?,
            api_key,
            endpoint,
        })
    }
}

#[derive(Deserialize)]
struct TavilyResponse {
    results: Vec<TavilyResult>,
}

#[derive(Deserialize)]
struct TavilyResult {
    #[serde(default)]
    title: String,
    url: String,
    #[serde(default)]
    content: String,
}

#[async_trait]
impl SearchProvider for TavilySearch {
    async fn search(&self, query: &str) -> Result<Vec<SearchHit>, ToolsError> {
        let query = checked_query(query)?;
        let body = serde_json::json!({
            "query": query,
            "max_results": MAX_HITS,
            "search_depth": "basic",
        });
        let bytes = post(
            &self.client,
            &self.endpoint,
            &self.api_key,
            &body,
            "The Tavily key was refused; check it in Settings.",
        )
        .await?;
        let parsed: TavilyResponse =
            serde_json::from_slice(&bytes).map_err(|_| refused(UNAVAILABLE))?;
        Ok(tidy(parsed.results.into_iter().map(|result| SearchHit {
            title: result.title,
            url: result.url,
            snippet: result.content,
        })))
    }
}

/// Search through the Hamnava proxy, paid from the account's credits.
pub struct ProxySearch {
    client: reqwest::Client,
    url: String,
    auth: Arc<dyn SearchAuth>,
}

impl std::fmt::Debug for ProxySearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxySearch")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl ProxySearch {
    /// Search through the proxy at `base_url` (its `/search` route).
    ///
    /// # Errors
    /// [`ToolsError::Io`] when the HTTP client cannot start.
    ///
    /// # Examples
    /// ```
    /// # use std::sync::Arc;
    /// # use hamnava_tools::search::{ProxySearch, SearchAuth};
    /// # fn example(auth: Arc<dyn SearchAuth>) {
    /// let _search = ProxySearch::new("https://x.supabase.co/functions/v1/proxy".into(), auth).unwrap();
    /// # }
    /// ```
    pub fn new(base_url: String, auth: Arc<dyn SearchAuth>) -> Result<Self, ToolsError> {
        let mut url = base_url;
        url.truncate(url.trim_end_matches('/').len());
        url.push_str("/search");
        Ok(Self {
            client: client()?,
            url,
            auth,
        })
    }
}

#[derive(Deserialize)]
struct ProxyResponse {
    hits: Vec<SearchHit>,
}

#[async_trait]
impl SearchProvider for ProxySearch {
    async fn search(&self, query: &str) -> Result<Vec<SearchHit>, ToolsError> {
        let query = checked_query(query)?;
        let token = self.auth.bearer().await?;
        let bytes = post(
            &self.client,
            &self.url,
            &token,
            &serde_json::json!({ "query": query }),
            "Hamnava credits need you to sign in again.",
        )
        .await?;
        let parsed: ProxyResponse =
            serde_json::from_slice(&bytes).map_err(|_| refused(UNAVAILABLE))?;
        Ok(tidy(parsed.hits))
    }
}

/// No search set up: every search fails with a sentence saying what to do.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSearch;

#[async_trait]
impl SearchProvider for NoSearch {
    async fn search(&self, _query: &str) -> Result<Vec<SearchHit>, ToolsError> {
        Err(refused(NO_SEARCH))
    }
}

#[cfg(test)]
mod tests;
