//! Guarded web GET: `http`/`https` only, to public addresses only, checked
//! on the resolved address and again on every redirect, with no cookies,
//! credentials or custom headers.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

use crate::error::ToolsError;

/// The longest a request (all redirects included) may take.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// The largest page [`crate::web::fetch_page`] reads.
pub const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024;
/// The largest file [`crate::web::download`] saves.
pub const MAX_DOWNLOAD_BYTES: u64 = 25 * 1024 * 1024;
/// The most redirects one request follows.
pub const MAX_REDIRECTS: usize = 5;

/// Ports a URL may name; the scheme's default is always allowed.
const ALLOWED_PORTS: &[u16] = &[80, 443, 8080, 8443];
/// The fixed, generic user agent every request sends.
const USER_AGENT: &str = "Mozilla/5.0 (compatible; Hamnava)";

/// Whether `ip` is an ordinary public internet address.
///
/// Refused: loopback, private, link-local (cloud metadata included),
/// CGNAT, unique-local, multicast, unspecified, broadcast, reserved and
/// documentation ranges, and any IPv6 form wrapping one of those.
///
/// # Examples
/// ```
/// use hamnava_tools::net::is_public;
/// assert!(is_public("8.8.8.8".parse().unwrap()));
/// assert!(!is_public("169.254.169.254".parse().unwrap()));
/// assert!(!is_public("::ffff:127.0.0.1".parse().unwrap()));
/// ```
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    let refused = a == 0                                  // "this network"
        || a == 10                                        // private
        || a == 127                                       // loopback
        || (a == 100 && (64..=127).contains(&b))          // CGNAT
        || (a == 169 && b == 254)                         // link-local, metadata
        || (a == 172 && (16..=31).contains(&b))           // private
        || (a == 192 && b == 0 && c == 0)                 // IETF protocol assignments
        || (a == 192 && b == 0 && c == 2)                 // documentation
        || (a == 192 && b == 168)                         // private
        || (a == 198 && (18..=19).contains(&b))           // benchmarking
        || (a == 198 && b == 51 && c == 100)              // documentation
        || (a == 203 && b == 0 && c == 113)               // documentation
        || a >= 224; // multicast, reserved, broadcast
    !refused
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    let embedded = |high: usize| {
        let [x, y] = segments[high].to_be_bytes();
        let [z, w] = segments[high + 1].to_be_bytes();
        Ipv4Addr::new(x, y, z, w)
    };
    if ip.is_unspecified() || ip.is_loopback() {
        return false;
    }
    match segments {
        // IPv4-mapped ::ffff:a.b.c.d, the old IPv4-compatible ::a.b.c.d,
        // and NAT64 64:ff9b::a.b.c.d.
        [0, 0, 0, 0, 0, 0xffff | 0, _, _] | [0x64, 0xff9b, 0, 0, 0, 0, _, _] => {
            is_public_v4(embedded(6))
        }
        // 6to4 2002:a.b.c.d::.
        [0x2002, _, _, _, _, _, _, _] => is_public_v4(embedded(1)),
        // Teredo tunnels and documentation.
        [0x2001, 0 | 0xdb8, _, _, _, _, _, _] => false,
        [first, ..] => {
            let unique_local = first & 0xfe00 == 0xfc00;
            let link_local = first & 0xffc0 == 0xfe80;
            let site_local = first & 0xffc0 == 0xfec0;
            let multicast = first & 0xff00 == 0xff00;
            !(unique_local || link_local || site_local || multicast)
        }
    }
}

/// A fetched response body and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// The address after every redirect.
    pub final_url: String,
    /// The media type, lower-cased, without parameters (`text/html`).
    pub content_type: String,
    /// The body, at most the requested number of bytes.
    pub body: Vec<u8>,
}

/// Marks a resolver refusal inside reqwest's error chain.
#[derive(Debug)]
struct AddressRefused(String);

impl std::fmt::Display for AddressRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AddressRefused {}

/// Which addresses may be used, and how names become addresses.
#[derive(Clone, Copy)]
struct Rules {
    address_ok: fn(IpAddr) -> bool,
    resolve: Option<fn(&str) -> Vec<IpAddr>>,
    timeout: Duration,
    any_port: bool,
}

impl Rules {
    const PRODUCT: Self = Self {
        address_ok: is_public,
        resolve: None,
        timeout: FETCH_TIMEOUT,
        any_port: false,
    };
}

/// Resolves a name and refuses it unless every answer passes the check;
/// the connection then uses exactly these answers.
struct CheckedResolver {
    rules: Rules,
}

impl Resolve for CheckedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let rules = self.rules;
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses: Vec<IpAddr> = if let Some(resolve) = rules.resolve {
                resolve(&host)
            } else {
                let lookup = host.clone();
                tokio::task::spawn_blocking(move || {
                    use std::net::ToSocketAddrs as _;
                    (lookup.as_str(), 0)
                        .to_socket_addrs()
                        .map(|found| found.map(|address| address.ip()).collect())
                })
                .await
                .map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)??
            };
            if addresses.is_empty() {
                return Err(Box::new(AddressRefused(format!("{host} has no address."))) as _);
            }
            if addresses.iter().any(|ip| !(rules.address_ok)(*ip)) {
                return Err(Box::new(AddressRefused(format!(
                    "{host} points to a private or local network address."
                ))) as _);
            }
            let addrs: Addrs = Box::new(
                addresses
                    .into_iter()
                    .map(|ip| SocketAddr::new(ip, 0))
                    .collect::<Vec<_>>()
                    .into_iter(),
            );
            Ok(addrs)
        })
    }
}

/// An HTTP client that only performs guarded GETs.
#[derive(Clone)]
pub struct WebClient {
    inner: reqwest::Client,
    rules: Rules,
}

impl std::fmt::Debug for WebClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebClient").finish_non_exhaustive()
    }
}

/// Test-only replacements for the address check, the resolver, the
/// timeout and the port rule.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct TestHooks {
    pub address_ok: fn(IpAddr) -> bool,
    pub resolve: Option<fn(&str) -> Vec<IpAddr>>,
    pub timeout: Duration,
    pub any_port: bool,
}

impl WebClient {
    /// A client with the product rules.
    ///
    /// # Errors
    /// [`ToolsError::Io`] when the TLS backend cannot start.
    ///
    /// # Examples
    /// ```
    /// let _client = hamnava_tools::net::WebClient::new().unwrap();
    /// ```
    pub fn new() -> Result<Self, ToolsError> {
        Self::with_rules(Rules::PRODUCT)
    }

    #[cfg(test)]
    pub(crate) fn with_hooks(hooks: TestHooks) -> Result<Self, ToolsError> {
        Self::with_rules(Rules {
            address_ok: hooks.address_ok,
            resolve: hooks.resolve,
            timeout: hooks.timeout,
            any_port: hooks.any_port,
        })
    }

    /// A client that may reach loopback addresses on any port, for other
    /// crates' tests against a local server. Never built into the app.
    ///
    /// # Errors
    /// [`ToolsError::Io`] when the TLS backend cannot start.
    #[cfg(feature = "test-support")]
    pub fn for_local_tests() -> Result<Self, ToolsError> {
        Self::with_rules(Rules {
            address_ok: |ip| ip.is_loopback() || is_public(ip),
            resolve: None,
            timeout: Duration::from_secs(5),
            any_port: true,
        })
    }

    fn with_rules(rules: Rules) -> Result<Self, ToolsError> {
        let inner = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            // A proxy would make the connection go somewhere unchecked.
            .no_proxy()
            .dns_resolver(Arc::new(CheckedResolver { rules }))
            .user_agent(USER_AGENT)
            .timeout(rules.timeout)
            .build()
            .map_err(|error| ToolsError::Io(std::io::Error::other(error)))?;
        Ok(Self { inner, rules })
    }

    /// GETs `url`, following up to [`MAX_REDIRECTS`] redirects, each one
    /// checked like the first, and reads at most `max_bytes` of the body.
    ///
    /// # Errors
    /// [`ToolsError::UrlRefused`] for a refused address or too many
    /// redirects, [`ToolsError::Timeout`], [`ToolsError::Http`] for an
    /// error status, [`ToolsError::TooLarge`] past `max_bytes`, or
    /// [`ToolsError::Io`] for a network failure.
    ///
    /// # Examples
    /// ```
    /// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
    /// use hamnava_tools::{net::WebClient, ToolsError};
    /// let client = WebClient::new().unwrap();
    /// let refused = client.get("http://127.0.0.1/", 1024).await;
    /// assert!(matches!(refused, Err(ToolsError::UrlRefused(_))));
    /// # });
    /// ```
    pub async fn get(&self, url: &str, max_bytes: u64) -> Result<Fetched, ToolsError> {
        let started = tokio::time::Instant::now();
        let mut current = self.checked(url)?;
        let mut hops = 0;
        loop {
            let remaining = self
                .rules
                .timeout
                .checked_sub(started.elapsed())
                .ok_or(ToolsError::Timeout)?;
            let response = self
                .inner
                .get(current.clone())
                .timeout(remaining)
                .send()
                .await
                .map_err(|error| transport(&error))?;
            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| ToolsError::UrlRefused("a redirect had no address.".into()))?;
                hops += 1;
                if hops > MAX_REDIRECTS {
                    return Err(ToolsError::UrlRefused(format!(
                        "it redirected more than {MAX_REDIRECTS} times."
                    )));
                }
                let next = current.join(location).map_err(|_| {
                    ToolsError::UrlRefused("a redirect address is not valid.".into())
                })?;
                current = self.checked(next.as_str())?;
                continue;
            }
            if !status.is_success() {
                return Err(ToolsError::Http(status.as_u16()));
            }
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .map(|value| value.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let body = read_capped(response, max_bytes).await?;
            return Ok(Fetched {
                final_url: current.into(),
                content_type,
                body,
            });
        }
    }

    /// `url` parsed and checked: scheme, userinfo, port, and a literal IP
    /// host (names are checked when they resolve).
    fn checked(&self, url: &str) -> Result<url::Url, ToolsError> {
        let parsed = url::Url::parse(url.trim())
            .map_err(|_| ToolsError::UrlRefused("it is not a valid web address.".into()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(ToolsError::UrlRefused(
                "only http and https addresses can be fetched.".into(),
            ));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(ToolsError::UrlRefused(
                "addresses with a user name or password are not fetched.".into(),
            ));
        }
        if let Some(port) = parsed.port() {
            if !self.rules.any_port && !ALLOWED_PORTS.contains(&port) {
                return Err(ToolsError::UrlRefused(format!(
                    "port {port} is not a web port."
                )));
            }
        }
        let literal = match parsed.host() {
            Some(url::Host::Ipv4(v4)) => Some(IpAddr::V4(v4)),
            Some(url::Host::Ipv6(v6)) => Some(IpAddr::V6(v6)),
            Some(url::Host::Domain(_)) => None,
            None => {
                return Err(ToolsError::UrlRefused("it has no host.".into()));
            }
        };
        if let Some(ip) = literal {
            if !(self.rules.address_ok)(ip) {
                return Err(ToolsError::UrlRefused(
                    "it points to a private or local network address.".into(),
                ));
            }
        }
        Ok(parsed)
    }
}

/// Reads at most `max_bytes` of the body.
async fn read_capped(
    mut response: reqwest::Response,
    max_bytes: u64,
) -> Result<Vec<u8>, ToolsError> {
    let too_large = ToolsError::TooLarge { limit: max_bytes };
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return Err(too_large);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| transport(&error))? {
        body.extend_from_slice(&chunk);
        if u64::try_from(body.len()).map_or(true, |length| length > max_bytes) {
            return Err(ToolsError::TooLarge { limit: max_bytes });
        }
    }
    Ok(body)
}

/// A transport error as a [`ToolsError`]: a refusal from the resolver, a
/// timeout, or a plain network failure.
fn transport(error: &reqwest::Error) -> ToolsError {
    if error.is_timeout() {
        return ToolsError::Timeout;
    }
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if let Some(refused) = current.downcast_ref::<AddressRefused>() {
            return ToolsError::UrlRefused(refused.0.clone());
        }
        source = current.source();
    }
    ToolsError::Io(std::io::Error::other(
        "the website could not be reached".to_owned(),
    ))
}

#[cfg(test)]
mod tests;
