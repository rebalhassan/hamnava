//! Web pages as readable text, and downloads into a granted folder.

use std::path::PathBuf;

use dom_query::{Document, NodeRef};

use crate::error::ToolsError;
use crate::files::Page;
pub use crate::net::{Fetched, WebClient};
use crate::net::{MAX_DOWNLOAD_BYTES, MAX_PAGE_BYTES};
use crate::paths::PathGuard;

/// Elements whose content is never readable text.
const HIDDEN: &[&str] = &[
    "script", "style", "noscript", "template", "head", "svg", "iframe", "object", "canvas",
];
/// Elements that start a new line in the text.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "nav",
    "aside",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "li",
    "ul",
    "ol",
    "tr",
    "table",
    "br",
    "hr",
    "blockquote",
    "pre",
    "dd",
    "dt",
    "dl",
    "figure",
    "figcaption",
    "form",
    "title",
];

/// The readable text of a fetched page and its absolute `http(s)` links,
/// in document order without repeats.
///
/// # Errors
/// [`ToolsError::Unsupported`] for a type other than HTML, XHTML, plain
/// text or JSON.
///
/// # Examples
/// ```
/// use hamnava_tools::web::{page_text, Fetched};
/// let page = Fetched {
///     final_url: "https://a.example/dir/".into(),
///     content_type: "text/html".into(),
///     body: br#"<p>Hello <a href="next">there</a></p><script>x()</script>"#.to_vec(),
/// };
/// let (text, links) = page_text(&page).unwrap();
/// assert_eq!(text, "Hello there");
/// assert_eq!(links, ["https://a.example/dir/next"]);
/// ```
pub fn page_text(fetched: &Fetched) -> Result<(String, Vec<String>), ToolsError> {
    let body = String::from_utf8_lossy(&fetched.body);
    match fetched.content_type.as_str() {
        "text/html" | "application/xhtml+xml" => Ok(html_text(&body, &fetched.final_url)),
        "text/plain" | "application/json" => Ok((body.into_owned(), Vec::new())),
        other => Err(ToolsError::Unsupported(format!(
            "That address returned {}, which is not a readable page.",
            if other.is_empty() {
                "an unknown type"
            } else {
                other
            }
        ))),
    }
}

/// Walks the HTML, collecting text and links.
fn html_text(html: &str, base: &str) -> (String, Vec<String>) {
    let document = Document::from(html);
    let base = url::Url::parse(base).ok();
    let mut walk = Walk {
        text: String::new(),
        links: Vec::new(),
        base,
    };
    walk.node(&document.root());
    let text = walk
        .text
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (text, walk.links)
}

struct Walk {
    text: String,
    links: Vec<String>,
    base: Option<url::Url>,
}

impl Walk {
    fn node(&mut self, node: &NodeRef<'_>) {
        if node.is_text() {
            self.text.push_str(&node.text());
            return;
        }
        let name = node.node_name().map(|name| name.to_ascii_lowercase());
        let name = name.as_deref().unwrap_or_default();
        if node.is_element() {
            if HIDDEN.contains(&name) {
                return;
            }
            if name == "a" {
                if let Some(href) = node.attr("href") {
                    self.link(&href);
                }
            }
        }
        let block = BLOCKS.contains(&name);
        if block {
            self.text.push('\n');
        } else if node.is_element() {
            // Inline elements still separate words.
            self.text.push(' ');
        }
        for child in node.children() {
            self.node(&child);
        }
        if block {
            self.text.push('\n');
        }
    }

    fn link(&mut self, href: &str) {
        let resolved = self.base.as_ref().map_or_else(
            || url::Url::parse(href.trim()).ok(),
            |base| base.join(href.trim()).ok(),
        );
        let Some(mut resolved) = resolved else {
            return;
        };
        if !matches!(resolved.scheme(), "http" | "https") {
            return;
        }
        resolved.set_fragment(None);
        let link = String::from(resolved);
        if !self.links.contains(&link) {
            self.links.push(link);
        }
    }
}

/// Fetches `url` (at most [`MAX_PAGE_BYTES`]) and returns the page of its
/// text that starts at character `offset`, with the page's links.
///
/// # Errors
/// [`WebClient::get`]'s and [`page_text`]'s errors.
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
/// use hamnava_tools::web::{fetch_page, WebClient};
/// let client = WebClient::new().unwrap();
/// assert!(fetch_page(&client, "http://10.0.0.1/", 0).await.is_err());
/// # });
/// ```
pub async fn fetch_page(
    client: &WebClient,
    url: &str,
    offset: usize,
) -> Result<(Page, Vec<String>), ToolsError> {
    let fetched = client.get(url, MAX_PAGE_BYTES).await?;
    let (text, links) = page_text(&fetched)?;
    Ok((Page::of(&text, offset), links))
}

/// Downloads `url` (at most [`MAX_DOWNLOAD_BYTES`]) to the new file `path`.
///
/// # Errors
/// The guard's refusals (checked before anything is fetched), including
/// [`ToolsError::AlreadyExists`], and [`WebClient::get`]'s errors.
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
/// use hamnava_tools::{web::{download, WebClient}, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let client = WebClient::new().unwrap();
/// assert!(download(&client, &guard, "http://127.0.0.1/a", "a.bin").await.is_err());
/// # });
/// ```
pub async fn download(
    client: &WebClient,
    guard: &PathGuard,
    url: &str,
    path: &str,
) -> Result<PathBuf, ToolsError> {
    guard.creatable(path)?;
    let fetched = client.get(url, MAX_DOWNLOAD_BYTES).await?;
    crate::files::write_bytes_new(guard, path, fetched.body).await
}

#[cfg(test)]
mod tests;
