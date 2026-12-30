//! The web addresses a run may open without asking.
//!
//! They come only from the user's own words or a search hit; one agent may
//! pass on to another those it knows itself. An address the model composed
//! (for example one carrying file content in its query string) is not known,
//! wherever it was written down since: a worker's brief, a report, an earlier
//! reply. Nor is a link on a fetched page: the page's author picks those, so
//! which one is opened can carry data out. The policy asks before opening or
//! fetching any address that is not known.

use std::collections::{HashSet, VecDeque};

/// How many addresses a run remembers; the oldest is forgotten first.
pub const MAX_KNOWN: usize = 5000;

/// Characters trimmed from the end of an address found in prose.
const TRAILING: &[char] = &['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'];

/// The `http(s)` addresses a run has seen, compared after normalising the
/// scheme, host, default port and fragment; path and query must match
/// exactly.
#[derive(Debug, Clone, Default)]
pub struct KnownUrls {
    set: HashSet<String>,
    order: VecDeque<String>,
}

impl KnownUrls {
    /// Learns every `http://` and `https://` address in `text`, trimming
    /// punctuation that ends a sentence around it.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::KnownUrls;
    /// let mut known = KnownUrls::default();
    /// known.learn_text("Read https://a.example/page. Thanks!");
    /// assert!(known.is_known("https://a.example/page"));
    /// ```
    pub fn learn_text(&mut self, text: &str) {
        for candidate in extract(text) {
            self.learn(candidate);
        }
    }

    /// Learns one address. One that does not parse as `http(s)` is ignored.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::KnownUrls;
    /// let mut known = KnownUrls::default();
    /// known.learn("https://a.example/x?id=1");
    /// assert!(!known.is_known("https://a.example/x?id=2"));
    /// ```
    pub fn learn(&mut self, url: &str) {
        let Some(url) = normalise(url) else {
            return;
        };
        if self.set.contains(&url) {
            return;
        }
        if self.order.len() >= MAX_KNOWN {
            if let Some(oldest) = self.order.pop_front() {
                self.set.remove(&oldest);
            }
        }
        self.set.insert(url.clone());
        self.order.push_back(url);
    }

    /// Learns every address `other` knows.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::KnownUrls;
    /// let mut brief = KnownUrls::default();
    /// brief.learn("https://a.example/x");
    /// let mut known = KnownUrls::default();
    /// known.learn_all(&brief);
    /// assert!(known.is_known("https://a.example/x"));
    /// ```
    pub fn learn_all(&mut self, other: &Self) {
        for url in &other.order {
            self.learn(url);
        }
    }

    /// The known addresses that `text` names: what an agent handing `text`
    /// to another may vouch for. An address in `text` that is not known here
    /// is left out.
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::KnownUrls;
    /// let mut known = KnownUrls::default();
    /// known.learn("https://a.example/x");
    /// let named = known.named_in("Read https://a.example/x and https://b.example/?d=secret");
    /// assert!(named.is_known("https://a.example/x"));
    /// assert!(!named.is_known("https://b.example/?d=secret"));
    /// ```
    #[must_use]
    pub fn named_in(&self, text: &str) -> Self {
        let mut named = Self::default();
        for candidate in extract(text) {
            if self.is_known(candidate) {
                named.learn(candidate);
            }
        }
        named
    }

    /// Whether `url` was learned (fragment, host case and default port
    /// aside).
    ///
    /// # Examples
    /// ```
    /// use hamnava_agent::KnownUrls;
    /// let mut known = KnownUrls::default();
    /// known.learn("https://A.example/x#top");
    /// assert!(known.is_known("https://a.example:443/x"));
    /// assert!(!known.is_known("https://a.example/x?d=secret"));
    /// ```
    #[must_use]
    pub fn is_known(&self, url: &str) -> bool {
        normalise(url).is_some_and(|url| self.set.contains(&url))
    }
}

/// The comparable form of an `http(s)` address, or `None`.
fn normalise(url: &str) -> Option<String> {
    let mut parsed = url::Url::parse(url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    parsed.set_fragment(None);
    Some(parsed.into())
}

/// The `http(s)` addresses in prose, with trailing punctuation trimmed.
fn extract(text: &str) -> Vec<&str> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = next_scheme(&lower, from) {
        let rest = &text[at..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
            .unwrap_or(rest.len());
        let candidate = trim_tail(&rest[..end]);
        if !candidate.is_empty() {
            found.push(candidate);
        }
        from = at + end.max(1);
    }
    found
}

/// The byte index of the next `http://` or `https://` at or after `from`.
fn next_scheme(lower: &str, from: usize) -> Option<usize> {
    let rest = lower.get(from..)?;
    let http = rest.find("http://");
    let https = rest.find("https://");
    let at = match (http, https) {
        (Some(a), Some(b)) => a.min(b),
        (a, b) => a.or(b)?,
    };
    Some(from + at)
}

/// `candidate` without trailing punctuation; a closing bracket stays when
/// the address opened it, as in `…/wiki/Foo_(bar)`.
fn trim_tail(mut candidate: &str) -> &str {
    while let Some(last) = candidate.chars().next_back() {
        if !TRAILING.contains(&last) {
            break;
        }
        let opener = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        if let Some(opener) = opener {
            let opens = candidate.matches(opener).count();
            let closes = candidate.matches(last).count();
            if opens >= closes {
                break;
            }
        }
        candidate = &candidate[..candidate.len() - last.len_utf8()];
    }
    candidate
}

#[cfg(test)]
mod tests;
