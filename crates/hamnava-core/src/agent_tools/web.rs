//! Web search and page reading. Every address a search hit or a fetched
//! page links to is handed back for the known-URL rule; a page's own text is
//! never scanned for addresses, so an address it merely mentions stays
//! unknown.

use std::sync::Arc;

use hamnava_agent::ToolCall;
use hamnava_tools::net::WebClient;
use hamnava_tools::search::SearchProvider;

use super::files::{paged, start};
use super::ToolOutcome;

/// Said when web search is switched off in Settings.
const SEARCH_OFF: &str = "Web search is turned off in Settings.";
/// Said when the web client could not start.
const WEB_OFF: &str = "Web access is unavailable right now.";

/// Runs a search or fetch call, or `None` when `call` is neither.
pub(crate) async fn perform(
    web: Option<&WebClient>,
    search: Option<&Arc<dyn SearchProvider>>,
    call: &ToolCall,
) -> Option<Result<ToolOutcome, String>> {
    let result = match call {
        ToolCall::WebSearch { query } => {
            let Some(search) = search else {
                return Some(Err(SEARCH_OFF.to_owned()));
            };
            search.search(query).await.map(|hits| {
                if hits.is_empty() {
                    return ToolOutcome::text("no results");
                }
                let text = hits
                    .iter()
                    .enumerate()
                    .map(|(n, hit)| {
                        format!("{}. {} — {}\n   {}", n + 1, hit.title, hit.url, hit.snippet)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                ToolOutcome {
                    text,
                    created: None,
                    learned_urls: hits.into_iter().map(|hit| hit.url).collect(),
                }
            })
        }
        ToolCall::FetchUrl { url, offset } => {
            let Some(web) = web else {
                return Some(Err(WEB_OFF.to_owned()));
            };
            hamnava_tools::web::fetch_page(web, url, start(*offset))
                .await
                .map(|(page, links)| ToolOutcome {
                    text: paged(&page),
                    created: None,
                    learned_urls: links,
                })
        }
        _ => return None,
    };
    Some(result.map_err(|error| error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_tools::search::SearchHit;
    use hamnava_tools::ToolsError;

    struct Hits;

    #[async_trait::async_trait]
    impl SearchProvider for Hits {
        async fn search(&self, _query: &str) -> Result<Vec<SearchHit>, ToolsError> {
            Ok(vec![SearchHit {
                title: "Bones".into(),
                url: "https://bones.example/a".into(),
                snippet: "All about bones.".into(),
            }])
        }
    }

    #[tokio::test]
    async fn search_hits_are_numbered_and_their_urls_learned() {
        let web = WebClient::new().unwrap();
        let search: Arc<dyn SearchProvider> = Arc::new(Hits);
        let call = ToolCall::WebSearch {
            query: "bones".into(),
        };
        let outcome = perform(Some(&web), Some(&search), &call)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            outcome.text,
            "1. Bones — https://bones.example/a\n   All about bones."
        );
        assert_eq!(outcome.learned_urls, vec!["https://bones.example/a"]);
    }

    #[tokio::test]
    async fn search_switched_off_fails_with_a_sentence() {
        let web = WebClient::new().unwrap();
        let call = ToolCall::WebSearch {
            query: "bones".into(),
        };
        let error = perform(Some(&web), None, &call).await.unwrap().unwrap_err();
        assert_eq!(error, SEARCH_OFF);
    }
}
