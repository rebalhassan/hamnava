//! `AllowedHost` — the only way to obtain a URL this crate will request.
//! See `DESIGN_Core.md` §8.1.

use url::Url;

use crate::error::NetError;
use crate::policy::{is_loopback_literal, NetPolicy};

/// A URL that has been validated against a [`NetPolicy`].
///
/// Has no public constructor other than [`Self::parse`] and no field
/// access — a caller cannot reach an un-allowlisted host without going
/// through policy.
#[derive(Debug, Clone)]
pub struct AllowedHost(Url);

impl AllowedHost {
    /// Parses and validates a URL against `policy`.
    ///
    /// # Errors
    /// Returns [`NetError::Denied`] if the URL doesn't parse, embeds
    /// credentials, uses a scheme other than `http`/`https`, uses `http`
    /// on a non-loopback host, or names a host/port pair not present in
    /// `policy`.
    ///
    /// # Examples
    /// ```
    /// use hamnava_net::{AllowedHost, NetPolicy};
    ///
    /// let policy = NetPolicy::new(None).expect("default policy is valid");
    /// let host = AllowedHost::parse("http://127.0.0.1:11434/api/chat", &policy)
    ///     .expect("loopback Ollama endpoint is allowlisted by default");
    /// assert_eq!(host.url().host_str(), Some("127.0.0.1"));
    /// ```
    pub fn parse(raw: &str, policy: &NetPolicy) -> Result<Self, NetError> {
        let url = Url::parse(raw).map_err(|err| NetError::Denied(format!("invalid URL: {err}")))?;

        if !matches!(url.scheme(), "http" | "https") {
            return Err(NetError::Denied(format!(
                "scheme '{}' is not permitted",
                url.scheme()
            )));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(NetError::Denied(
                "credentials must not be embedded in the URL".to_string(),
            ));
        }
        let host = url
            .host_str()
            .ok_or_else(|| NetError::Denied("URL has no host".to_string()))?
            .to_ascii_lowercase();
        let port = url
            .port_or_known_default()
            .ok_or_else(|| NetError::Denied("URL has no resolvable port".to_string()))?;

        let loopback = is_loopback_literal(&host);
        if url.scheme() == "http" && !loopback {
            return Err(NetError::Denied(
                "http is only permitted against a loopback host".to_string(),
            ));
        }
        if !policy.allows(&host, port) {
            return Err(NetError::Denied(format!(
                "{host}:{port} is not in the allowlist"
            )));
        }

        Ok(Self(url))
    }

    /// The validated URL. `pub(crate)` plus this one read-only accessor
    /// is deliberate: nothing outside this crate constructs requests, but
    /// `NetClient` (same crate) needs the URL to build one.
    #[must_use]
    pub const fn url(&self) -> &Url {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_default_ollama_endpoint() {
        let policy = NetPolicy::new(None).unwrap();
        assert!(AllowedHost::parse("http://127.0.0.1:11434/api/chat", &policy).is_ok());
    }

    #[test]
    fn accepts_default_anthropic_endpoint() {
        let policy = NetPolicy::new(None).unwrap();
        assert!(AllowedHost::parse("https://api.anthropic.com/v1/messages", &policy).is_ok());
    }

    #[test]
    fn rejects_plain_http_against_a_non_loopback_host() {
        let policy = NetPolicy::new(None).unwrap();
        let err = AllowedHost::parse("http://api.anthropic.com/v1/messages", &policy).unwrap_err();
        assert!(matches!(err, NetError::Denied(_)));
    }

    #[test]
    fn rejects_a_host_not_in_the_allowlist() {
        let policy = NetPolicy::new(None).unwrap();
        let err = AllowedHost::parse("https://evil.example.com/", &policy).unwrap_err();
        assert!(matches!(err, NetError::Denied(_)));
    }

    #[test]
    fn rejects_embedded_credentials() {
        let policy = NetPolicy::new(None).unwrap();
        let err = AllowedHost::parse("https://user:pass@api.anthropic.com/v1/messages", &policy)
            .unwrap_err();
        assert!(matches!(err, NetError::Denied(_)));
    }
}
