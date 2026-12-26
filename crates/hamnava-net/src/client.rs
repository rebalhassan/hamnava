//! The single process-wide HTTP client. See `DESIGN_Core.md` §8.1.

use std::future::Future;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_core::Stream;
use reqwest::Response;

use crate::allowed_host::AllowedHost;
use crate::error::NetError;

// Idle limits, not a total deadline: streamed LLM replies, TTS audio and model
// downloads legitimately run far longer than any fixed request budget.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const WARM_UP_TIMEOUT: Duration = Duration::from_secs(3);
// A new connection costs about 250 ms, so idle ones are kept and pinged; a
// peer that stops answering is dropped from the pool within 30 seconds.
const HTTP2_PING_INTERVAL: Duration = Duration::from_secs(20);
const HTTP2_PING_TIMEOUT: Duration = Duration::from_secs(10);
const TCP_KEEP_ALIVE: Duration = Duration::from_secs(30);

/// One `reqwest::Client` for the whole process.
///
/// Uses `rustls` with HTTP/2 negotiation and HTTP/1.1 fallback, no redirects,
/// a 15-second connect timeout and a 60-second per-read idle timeout (no total deadline, so
/// long streams and downloads survive as long as bytes keep arriving). Every request goes through [`AllowedHost`], so this type
/// never sees a URL that hasn't already cleared policy.
///
/// Deliberately does **not** set `reqwest::ClientBuilder::https_only` —
/// see Global Constraints on why that would break the loopback Ollama
/// exemption. Scheme enforcement lives entirely in
/// [`AllowedHost::parse`], which runs before any request this client
/// sends is even constructible.
pub struct NetClient {
    inner: reqwest::Client,
    /// The same guards over HTTP/1.1 only, which a `WebSocket` upgrade needs.
    pub(crate) upgradable: reqwest::Client,
}

/// Every client this crate builds starts here, so none can miss a guard.
fn guarded() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        // Proxies can bypass destination DNS checks. Product egress must
        // connect directly to the vetted destination.
        .no_proxy()
        .dns_resolver(std::sync::Arc::new(crate::dns::GuardedResolver))
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
}

impl NetClient {
    /// Returns the one process-wide client shared by providers and model setup.
    ///
    /// # Errors
    /// Returns the same TLS initialization failure as `new`.
    pub fn shared() -> Result<std::sync::Arc<Self>, NetError> {
        use std::sync::{Arc, Mutex, OnceLock, PoisonError};
        static CLIENT: OnceLock<Arc<NetClient>> = OnceLock::new();
        static INIT: Mutex<()> = Mutex::new(());
        if let Some(client) = CLIENT.get() {
            return Ok(client.clone());
        }
        let _guard = INIT.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(client) = CLIENT.get() {
            return Ok(client.clone());
        }
        let client = Arc::new(Self::new()?);
        let _ = CLIENT.set(client.clone());
        Ok(client)
    }

    /// Builds the process-wide client.
    ///
    /// # Errors
    /// Returns [`NetError::Request`] if the underlying TLS backend fails
    /// to initialize (not expected in ordinary operation).
    ///
    /// # Examples
    /// ```
    /// use hamnava_net::NetClient;
    ///
    /// let _client = NetClient::new().expect("rustls backend initializes");
    /// ```
    pub fn new() -> Result<Self, NetError> {
        let inner = guarded()
            .pool_idle_timeout(None)
            .http2_keep_alive_interval(HTTP2_PING_INTERVAL)
            .http2_keep_alive_timeout(HTTP2_PING_TIMEOUT)
            .http2_keep_alive_while_idle(true)
            .tcp_keepalive(TCP_KEEP_ALIVE)
            .build()?;
        Ok(Self {
            inner,
            upgradable: guarded().http1_only().build()?,
        })
    }

    /// Warms the shared pool with an unauthenticated `HEAD /` to a validated HTTPS origin.
    /// Any response status means headers arrived; it does not guarantee the socket stays open.
    ///
    /// # Errors
    /// Rejects non-HTTPS URLs and returns transport errors, including timeouts.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_net::{AllowedHost, NetClient, NetError, NetPolicy};
    /// # async fn example() -> Result<(), NetError> {
    /// let host = AllowedHost::parse("https://api.anthropic.com/", &NetPolicy::new(None)?)?;
    /// NetClient::shared()?.warm_up(&host).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn warm_up(&self, host: &AllowedHost) -> Result<(), NetError> {
        let request = self.warm_up_request(host)?;
        let started = Instant::now();
        match request.send().await {
            Ok(response) => {
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis(),
                    http_version = ?response.version(),
                    status = response.status().as_u16(),
                    "LLM connection warm-up received headers"
                );
                Ok(())
            }
            Err(error) => {
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis(),
                    timeout = error.is_timeout(),
                    connect_error = error.is_connect(),
                    "LLM connection warm-up did not receive headers"
                );
                Err(error.into())
            }
        }
    }

    /// Makes sure a live connection to `host` is pooled before a request that
    /// is about to need it, replacing one that died while idle.
    ///
    /// Sends the same unauthenticated `HEAD /` as [`Self::warm_up`]. A plain
    /// `http` host (loopback only, by policy) has no handshake worth saving,
    /// so nothing is sent to it.
    ///
    /// # Errors
    /// Returns transport errors, including the three-second timeout.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_net::{AllowedHost, NetClient, NetError, NetPolicy};
    /// # async fn example() -> Result<(), NetError> {
    /// let host = AllowedHost::parse("https://api.anthropic.com/", &NetPolicy::new(None)?)?;
    /// NetClient::shared()?.revive(&host).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn revive(&self, host: &AllowedHost) -> Result<(), NetError> {
        if host.url().scheme() != "https" {
            return Ok(());
        }
        self.warm_up(host).await
    }

    fn warm_up_request(&self, host: &AllowedHost) -> Result<reqwest::RequestBuilder, NetError> {
        let mut url = host.url().clone();
        if url.scheme() != "https" {
            return Err(NetError::Denied("connection warm-up requires HTTPS".into()));
        }
        url.set_path("/");
        url.set_query(None);
        url.set_fragment(None);
        Ok(self.inner.head(url).timeout(WARM_UP_TIMEOUT))
    }

    /// GETs a policy-validated model URL with optional resume headers.
    ///
    /// # Errors
    /// Returns the existing transport error; redirects remain disabled.
    pub async fn get_with_headers(
        &self,
        host: &AllowedHost,
        headers: &[(&str, &str)],
    ) -> Result<Response, NetError> {
        let mut request = self.inner.get(host.url().clone());
        for (name, value) in headers {
            request = request.header(*name, sensitive_header_value(value)?);
        }
        Ok(request.send().await?)
    }

    /// POSTs `body` as `application/json` to `host` with no extra
    /// headers. Most callers want [`Self::post_json_with_headers`]
    /// instead — every real backend needs at least one auth header.
    ///
    /// # Errors
    /// Returns [`NetError::Request`] if the request fails to send or the
    /// connection fails; a non-2xx HTTP status is **not** an error here —
    /// callers inspect `Response::status()` themselves, since the right
    /// `ProviderError` variant (`Auth` vs. `RateLimit` vs. `BadResponse`)
    /// depends on the provider's own status-code conventions.
    pub async fn post_json(&self, host: &AllowedHost, body: &[u8]) -> Result<Response, NetError> {
        self.post_json_with_headers(host, body, &[]).await
    }

    /// As [`Self::post_json`], with additional request headers — the
    /// mechanism every backend uses for its auth header
    /// (`x-api-key`/`Authorization: Bearer`) and `anthropic-version`.
    /// This method is not in `DESIGN_Core.md` §8.1's minimal snippet;
    /// it's an additive extension this plan needs because §8.1's
    /// `post_json(&self, host, body)` alone has no way to carry an API
    /// key. Flagged here rather than silently added.
    ///
    /// # Errors
    /// Returns [`NetError::Request`] on a transport-level failure.
    pub async fn post_json_with_headers(
        &self,
        host: &AllowedHost,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<Response, NetError> {
        let request = self.json_post(host, body.to_vec().into(), headers)?;
        let started = Instant::now();
        let response = request.send().await?;
        tracing::debug!(
            elapsed_ms = started.elapsed().as_millis(),
            http_version = ?response.version(),
            status = response.status().as_u16(),
            "API POST received response headers"
        );
        Ok(response)
    }

    /// As [`Self::post_json_with_headers`], sending `body` piece by piece as
    /// the stream produces it. The request is complete when the stream ends;
    /// an `Err` item, or dropping the returned future, abandons it.
    ///
    /// `headers` are copied before this returns, so the caller need not keep
    /// a credential for as long as the request stays open. Nothing is sent
    /// until the future is polled. The client's 60-second wait for response
    /// headers includes the time the body takes.
    ///
    /// # Errors
    /// The future returns [`NetError::Denied`] for an invalid header value
    /// and [`NetError::Request`] on a transport-level failure, including an
    /// abandoned body.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_net::{AllowedHost, NetClient, NetError, NetPolicy};
    /// # async fn example(
    /// #     body: impl futures_core::Stream<Item = Result<bytes::Bytes, std::io::Error>> + Send + 'static,
    /// # ) -> Result<(), NetError> {
    /// let policy = NetPolicy::new(None)?;
    /// let host = AllowedHost::parse("https://api.anthropic.com/v1/messages", &policy)?;
    /// let headers = [("anthropic-version", "2023-06-01")];
    /// let _response = NetClient::shared()?
    ///     .post_json_stream_with_headers(&host, body, &headers)
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn post_json_stream_with_headers<S>(
        &self,
        host: &AllowedHost,
        body: S,
        headers: &[(&str, &str)],
    ) -> impl Future<Output = Result<Response, NetError>> + Send + 'static
    where
        S: Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
    {
        let request = self.json_post(host, reqwest::Body::wrap_stream(body), headers);
        async move {
            let response = request?.send().await?;
            tracing::debug!(
                http_version = ?response.version(),
                status = response.status().as_u16(),
                "streamed API POST received response headers"
            );
            Ok(response)
        }
    }

    fn json_post(
        &self,
        host: &AllowedHost,
        body: reqwest::Body,
        headers: &[(&str, &str)],
    ) -> Result<reqwest::RequestBuilder, NetError> {
        let mut request = self
            .inner
            .post(host.url().clone())
            .header("content-type", "application/json")
            .body(body);
        // Custom auth header names are not enumerable. Mark every supplied
        // header sensitive rather than risk exposing a credential in Debug.
        for (name, value) in headers {
            request = request.header(*name, sensitive_header_value(value)?);
        }
        Ok(request)
    }
}

pub fn sensitive_header_value(value: &str) -> Result<reqwest::header::HeaderValue, NetError> {
    let mut value = reqwest::header::HeaderValue::from_str(value)
        .map_err(|_| NetError::Denied("invalid request header value".into()))?;
    value.set_sensitive(true);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_and_provider_share_one_client() {
        let a = NetClient::shared().unwrap();
        let b = NetClient::shared().unwrap();
        assert!(std::sync::Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn get_headers_are_sensitive_and_redacted() {
        let value = sensitive_header_value("secret-api-key").expect("valid header value");

        assert!(value.is_sensitive());
        assert!(!format!("{value:?}").contains("secret-api-key"));
    }

    #[test]
    fn warm_up_requests_only_the_https_origin_without_credentials() {
        let client = NetClient::new().unwrap();
        let policy = crate::NetPolicy::new(None).unwrap();
        let host = AllowedHost::parse(
            "https://api.anthropic.com/v1/messages?key=secret#fragment",
            &policy,
        )
        .unwrap();
        let request = client.warm_up_request(&host).unwrap().build().unwrap();
        assert_eq!(request.method(), reqwest::Method::HEAD);
        assert_eq!(request.url().as_str(), "https://api.anthropic.com/");
        assert!(request.headers().is_empty());
        assert!(request.body().is_none());
        assert_eq!(request.timeout(), Some(&Duration::from_secs(3)));

        let local = AllowedHost::parse("http://127.0.0.1:11434/", &policy).unwrap();
        assert!(matches!(
            client.warm_up_request(&local),
            Err(NetError::Denied(_))
        ));
    }

    #[tokio::test]
    async fn reviving_a_loopback_host_sends_nothing() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let policy = crate::NetPolicy::custom_endpoint(&url).unwrap();
        let host = AllowedHost::parse(&url, &policy).unwrap();

        NetClient::new().unwrap().revive(&host).await.unwrap();

        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    /// Reads from `socket` until `end` has arrived; everything read so far.
    fn read_until(socket: &mut std::net::TcpStream, seen: &mut Vec<u8>, end: &[u8]) {
        use std::io::Read as _;
        let mut chunk = [0; 1024];
        while !seen.windows(end.len()).any(|window| window == end) {
            let count = socket.read(&mut chunk).unwrap();
            assert!(count > 0 && seen.len() < 65_536, "request ended early");
            seen.extend_from_slice(&chunk[..count]);
        }
    }

    #[tokio::test]
    async fn a_streamed_post_sends_each_piece_as_it_is_produced() {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (first_arrived, first_seen) = tokio::sync::oneshot::channel();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut seen = Vec::new();
            read_until(&mut socket, &mut seen, b"[1,");
            first_arrived.send(()).unwrap();
            read_until(&mut socket, &mut seen, b"\r\n0\r\n\r\n");
            socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                .unwrap();
            String::from_utf8(seen).unwrap()
        });
        let policy = crate::NetPolicy::custom_endpoint(&url).unwrap();
        let host = AllowedHost::parse(&url, &policy).unwrap();
        let (pieces, receiver) = tokio::sync::mpsc::unbounded_channel();
        let body = futures_util::stream::unfold(receiver, |mut receiver| async move {
            receiver.recv().await.map(|piece| (piece, receiver))
        });
        let request = tokio::spawn(NetClient::new().unwrap().post_json_stream_with_headers(
            &host,
            body,
            &[("x-api-key", "k")],
        ));

        pieces.send(Ok(Bytes::from_static(b"[1,"))).unwrap();
        // The body is still open here: `pieces` has not been dropped.
        tokio::time::timeout(Duration::from_secs(5), first_seen)
            .await
            .unwrap()
            .unwrap();
        pieces.send(Ok(Bytes::from_static(b"2]"))).unwrap();
        drop(pieces);

        assert_eq!(request.await.unwrap().unwrap().status(), 200);
        let sent = server.join().unwrap().to_ascii_lowercase();
        assert!(sent.starts_with("post /v1 "));
        assert!(sent.contains("content-type: application/json"));
        assert!(sent.contains("x-api-key: k"));
    }

    #[test]
    fn every_supplied_post_header_is_sensitive() {
        let policy = crate::NetPolicy::new(None).unwrap();
        let host = AllowedHost::parse("https://api.anthropic.com/v1/messages", &policy).unwrap();
        let request = NetClient::new()
            .unwrap()
            .json_post(&host, "{}".into(), &[("x-api-key", "secret")])
            .unwrap()
            .build()
            .unwrap();
        assert!(request.headers()["x-api-key"].is_sensitive());
    }

    #[test]
    fn new_builds_a_client_without_panicking() {
        NetClient::new().expect("client builds");
    }
}
