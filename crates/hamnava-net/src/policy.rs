//! The default allowlist plus the one user-configured OpenAI-compatible
//! entry. See `DESIGN_Core.md` §8.1.

use std::net::IpAddr;

use url::Url;

use crate::error::NetError;

/// True if `host` is a loopback literal (`127.0.0.1`, `::1`, or
/// `localhost`). Only handles literals and the `localhost` name — a
/// hostname that merely *resolves* to loopback via DNS is not treated as
/// loopback here; see Self-Review Notes on the DNS-rebinding limitation
/// this implies.
pub fn is_loopback_literal(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

const fn is_private_or_link_local(ip: IpAddr) -> bool {
    match ip {
        // Stable `Ipv4Addr` methods; RFC 1918 + RFC 3927.
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        // No stable equivalent to `is_unique_local`/`is_unicast_link_local`
        // for `Ipv6Addr` as of this crate's MSRV. Conservative fallback:
        // any non-loopback IPv6 literal is treated as denied for the
        // user-configured entry, since `is_loopback_literal` already
        // exempted `::1` before this function is reached.
        IpAddr::V6(_) => true,
    }
}

#[derive(Debug)]
struct PolicyEntry {
    host: String,
    port: u16,
}

/// The set of `host:port` pairs a request may target. Built once at
/// startup (and rebuilt, cheaply, on `ReloadConfig` if the user's
/// OpenAI-compatible `base_url` changed) — never mutated in place.
#[derive(Debug)]
pub struct NetPolicy {
    entries: Vec<PolicyEntry>,
}

impl NetPolicy {
    /// Builds a speech-only policy admitting the fixed `ElevenLabs` HTTPS origin.
    ///
    /// No LLM, loopback, regional or preview host is admitted by this policy.
    ///
    /// # Examples
    /// ```
    /// use hamnava_net::{AllowedHost, NetPolicy};
    /// let policy = NetPolicy::elevenlabs();
    /// assert!(AllowedHost::parse("https://api.elevenlabs.io/v2/voices", &policy).is_ok());
    /// assert!(AllowedHost::parse("https://api.us.elevenlabs.io/v2/voices", &policy).is_err());
    /// ```
    #[must_use]
    pub fn elevenlabs() -> Self {
        Self {
            entries: vec![PolicyEntry {
                host: "api.elevenlabs.io".to_owned(),
                port: 443,
            }],
        }
    }

    /// Builds the default policy — loopback Ollama and `api.anthropic.com`
    /// — plus, if `openai_compat_base_url` is `Some` and non-empty, one
    /// additional validated entry for the user-configured
    /// OpenAI-compatible endpoint.
    ///
    /// # Errors
    /// Returns [`NetError::Denied`] if `openai_compat_base_url` is
    /// present but invalid: not a URL, missing host/port, embedding
    /// credentials, non-`https` on a non-loopback host, or targeting a
    /// private or link-local address range.
    ///
    /// # Examples
    /// ```
    /// use hamnava_net::NetPolicy;
    ///
    /// let policy = NetPolicy::new(Some("http://127.0.0.1:1234"))
    ///     .expect("a loopback OpenAI-compatible endpoint (e.g. LM Studio) is valid");
    /// ```
    pub fn new(openai_compat_base_url: Option<&str>) -> Result<Self, NetError> {
        let mut entries = vec![
            PolicyEntry {
                host: "127.0.0.1".to_string(),
                port: 11434,
            },
            PolicyEntry {
                host: "api.anthropic.com".to_string(),
                port: 443,
            },
        ];

        if let Some(raw) = openai_compat_base_url.filter(|raw| !raw.is_empty()) {
            entries.push(validate_configured_entry(raw)?);
        }

        Ok(Self { entries })
    }

    /// Builds a policy admitting only a fixed custom API origin.
    ///
    /// # Errors
    /// Rejects unsafe destinations, URL credentials, query strings, fragments,
    /// and URL templates. Authentication belongs in keychain-backed headers.
    ///
    /// # Examples
    /// ```
    /// use hamnava_net::NetPolicy;
    /// assert!(NetPolicy::custom_endpoint("https://api.z.ai/api/paas/v4/chat/completions").is_ok());
    /// ```
    pub fn custom_endpoint(raw: &str) -> Result<Self, NetError> {
        if raw.contains(['{', '}']) {
            return Err(NetError::Denied("endpoint must be a fixed URL".into()));
        }
        let url = Url::parse(raw).map_err(|_| NetError::Denied("invalid endpoint URL".into()))?;
        if url.query().is_some() || url.fragment().is_some() {
            return Err(NetError::Denied(
                "endpoint must not contain query strings or fragments".into(),
            ));
        }
        let entry = validate_configured_entry(raw)?;
        if let Ok(ip) = entry.host.trim_matches(['[', ']']).parse::<IpAddr>() {
            if !ip.is_loopback() && !is_public_address(ip) {
                return Err(NetError::Denied(
                    "endpoint address is not public or loopback".into(),
                ));
            }
        }
        Ok(Self {
            entries: vec![entry],
        })
    }

    pub(crate) fn allows(&self, host: &str, port: u16) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.host == host && entry.port == port)
    }
}

fn validate_configured_entry(raw: &str) -> Result<PolicyEntry, NetError> {
    let url =
        Url::parse(raw).map_err(|err| NetError::Denied(format!("invalid base_url: {err}")))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(NetError::Denied(
            "base_url must not embed credentials".to_string(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| NetError::Denied("base_url has no host".to_string()))?
        .to_ascii_lowercase();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| NetError::Denied("base_url has no resolvable port".to_string()))?;

    let loopback = is_loopback_literal(&host);
    if !matches!(url.scheme(), "http" | "https") {
        return Err(NetError::Denied(
            "only http and https endpoints are permitted".into(),
        ));
    }
    if url.scheme() != "https" && !loopback {
        return Err(NetError::Denied(
            "base_url must use https unless the host is loopback".to_string(),
        ));
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if !loopback && is_private_or_link_local(ip) {
            return Err(NetError::Denied(
                "base_url must not target a private or link-local address".to_string(),
            ));
        }
    }

    Ok(PolicyEntry { host, port })
}

// Conservative public-address check used on the actual DNS connection
// results. IPv4-mapped IPv6 addresses cannot bypass the IPv4 restrictions.
pub fn is_public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_multicast()
                && !ip.is_broadcast()
                && !ip.is_unspecified()
                && a != 0
                && a < 240
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 192 && b == 0 && (c == 0 || c == 2))
                && !(a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                && !(a == 203 && b == 0 && c == 113)
        }
        IpAddr::V6(ip) => {
            if let Some(mapped) = ip.to_ipv4_mapped() {
                return is_public_address(IpAddr::V4(mapped));
            }
            let segments = ip.segments();
            segments[0] & 0xe000 == 0x2000
                && !(segments[0] == 0x2001 && (segments[1] == 0x0db8 || segments[1] < 0x0200))
                && segments[0] != 0x2002
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_admits_ollama_and_anthropic_only() {
        let policy = NetPolicy::new(None).unwrap();
        assert!(policy.allows("127.0.0.1", 11434));
        assert!(policy.allows("api.anthropic.com", 443));
        assert!(!policy.allows("example.com", 443));
    }

    #[test]
    fn rejects_a_private_range_openai_compat_base_url() {
        let err = NetPolicy::new(Some("https://10.0.0.5:8080")).unwrap_err();
        assert!(matches!(err, NetError::Denied(_)));
    }

    #[test]
    fn rejects_a_link_local_openai_compat_base_url() {
        let err = NetPolicy::new(Some("https://169.254.1.1:8080")).unwrap_err();
        assert!(matches!(err, NetError::Denied(_)));
    }

    #[test]
    fn accepts_a_loopback_openai_compat_base_url_over_http() {
        let policy = NetPolicy::new(Some("http://127.0.0.1:1234")).unwrap();
        assert!(policy.allows("127.0.0.1", 1234));
    }

    #[test]
    fn rejects_a_public_https_base_url_with_embedded_credentials() {
        let err = NetPolicy::new(Some("https://user:pw@my-endpoint.example.com")).unwrap_err();
        assert!(matches!(err, NetError::Denied(_)));
    }
}
