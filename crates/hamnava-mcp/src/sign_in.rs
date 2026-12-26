//! Signing in to an online app through the user's own browser.
use crate::McpError;
use rmcp::transport::{
    auth::OAuthState, AuthError, AuthorizationManager, AuthorizationRequest, CredentialStore,
};
use std::{collections::HashMap, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinSet,
};
use url::Url;

/// How long the user has to finish in the browser.
const ATTEMPT: Duration = Duration::from_secs(300);
/// Largest request accepted from the browser.
const MAX_REQUEST: usize = 8192;
/// How long one browser connection may stay open.
const CONNECTION: Duration = Duration::from_secs(10);
/// Browsers open spare connections; more than this at once is not a browser.
const MAX_CONNECTIONS: usize = 32;

/// Why a sign-in did not finish. Never carries codes, tokens or addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    /// The caller cancelled.
    #[error("sign-in was cancelled")]
    Cancelled,
    /// The user declined in the browser.
    #[error("access was declined")]
    Denied,
    /// Nobody finished in time.
    #[error("sign-in timed out")]
    TimedOut,
    /// The browser could not be opened.
    #[error("the browser could not be opened")]
    Browser,
    /// Signed in, but the credentials could not be stored.
    #[error("the sign-in could not be saved")]
    NotSaved,
    /// Anything else, such as no connection.
    #[error("sign-in failed")]
    Failed,
}

impl From<AuthError> for SignInError {
    fn from(error: AuthError) -> Self {
        match error {
            AuthError::CredentialStoreError(_) => Self::NotSaved,
            _ => Self::Failed,
        }
    }
}

/// Signs in to the server at `url` and saves the result in `store`.
///
/// `open_browser` receives the page to show. Sending on `cancel`, or dropping
/// its sender, ends the attempt.
///
/// # Errors
/// Returns why the attempt ended without a saved sign-in.
pub async fn sign_in(
    url: &str,
    store: impl CredentialStore + 'static,
    open_browser: impl FnOnce(&str) -> Result<(), String> + Send,
    cancel: oneshot::Receiver<()>,
) -> Result<(), SignInError> {
    tokio::select! {
        biased;
        _ = cancel => Err(SignInError::Cancelled),
        result = tokio::time::timeout(ATTEMPT, attempt(url, store, open_browser)) => {
            result.unwrap_or(Err(SignInError::TimedOut))
        }
    }
}

/// Loads a saved sign-in, renewing it if it has expired.
///
/// # Errors
/// Returns `SignInRequired` when nothing usable is saved, or `Unreachable`
/// when the app's sign-in service did not answer.
pub async fn restore(
    url: &str,
    store: impl CredentialStore + 'static,
) -> Result<AuthorizationManager, McpError> {
    let mut manager = manager(url, store).await.map_err(|e| restore_error(&e))?;
    let found = manager.initialize_from_store().await;
    if !found.map_err(|e| restore_error(&e))? {
        return Err(McpError::SignInRequired);
    }
    manager
        .get_access_token()
        .await
        .map_err(|e| restore_error(&e))?;
    Ok(manager)
}

fn restore_error(error: &AuthError) -> McpError {
    match error {
        AuthError::AuthorizationRequired | AuthError::TokenRefreshRejected(_) => {
            McpError::SignInRequired
        }
        // The library passes these on as text only. The service no longer
        // knows this registration, so renewing can never work again.
        AuthError::TokenRefreshFailed(reason)
            if ["invalid_client", "unauthorized_client"]
                .iter()
                .any(|code| reason.contains(code)) =>
        {
            McpError::SignInRequired
        }
        _ => McpError::Unreachable,
    }
}

async fn manager(
    url: &str,
    store: impl CredentialStore + 'static,
) -> Result<AuthorizationManager, AuthError> {
    let mut manager = AuthorizationManager::new(url).await?;
    manager.set_credential_store(store);
    Ok(manager)
}

async fn attempt(
    url: &str,
    store: impl CredentialStore + 'static,
    open_browser: impl FnOnce(&str) -> Result<(), String> + Send,
) -> Result<(), SignInError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| SignInError::Failed)?;
    let port = listener
        .local_addr()
        .map_err(|_| SignInError::Failed)?
        .port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let mut session = OAuthState::Unauthorized(manager(url, store).await?);
    session
        .start_authorization(AuthorizationRequest::new(&redirect).with_client_name("Hamnava"))
        .await?;
    let page = session.get_authorization_url().await?;
    let state = page_state(url, &page).ok_or(SignInError::Failed)?;
    open_browser(&page).map_err(|_| SignInError::Browser)?;

    let (mut browser, query) = wait_for_callback(&listener, &state).await?;
    let result = if query.contains_key("code") {
        let callback = Url::parse_with_params(&redirect, &query);
        let callback = callback.map_err(|_| SignInError::Failed)?;
        session
            .handle_callback_url(callback.as_str())
            .await
            .map_err(SignInError::from)
    } else if query.get("error").map(String::as_str) == Some("access_denied") {
        Err(SignInError::Denied)
    } else {
        Err(SignInError::Failed)
    };
    let message = if result.is_ok() {
        "Connected. You can close this tab and go back to Hamnava."
    } else {
        "Not connected. You can close this tab and go back to Hamnava."
    };
    reply(&mut browser, "200 OK", message).await;
    result
}

/// The `state` in the sign-in page's address, if that page is safe to open:
/// HTTPS, or on this computer when the app itself is.
fn page_state(url: &str, page: &str) -> Option<String> {
    let loopback = |url: &Url| match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    let (url, page) = (Url::parse(url).ok()?, Url::parse(page).ok()?);
    let safe =
        page.scheme() == "https" || (page.scheme() == "http" && loopback(&page) && loopback(&url));
    let state = page.query_pairs().find(|(name, _)| name == "state")?.1;
    (safe && !state.is_empty()).then(|| state.into_owned())
}

type Callback = (TcpStream, HashMap<String, String>);

/// Waits for the one request that carries `state`. Connections are served side
/// by side, because browsers open spare ones that never send anything.
async fn wait_for_callback(listener: &TcpListener, state: &str) -> Result<Callback, SignInError> {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let (stream, _) = accepted.map_err(|_| SignInError::Failed)?;
                let state = state.to_owned();
                connections.spawn(async move {
                    let handled = tokio::time::timeout(CONNECTION, receive(stream, &state));
                    handled.await.ok().flatten()
                });
            }
            Some(done) = connections.join_next() => {
                if let Ok(Some(callback)) = done {
                    return Ok(callback);
                }
            }
        }
    }
}

/// Reads one request, answering anything that is not the callback itself.
async fn receive(mut stream: TcpStream, state: &str) -> Option<Callback> {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).await.ok()?;
        request.extend_from_slice(chunk.get(..read).filter(|bytes| !bytes.is_empty())?);
        if request.len() > MAX_REQUEST {
            reply(&mut stream, "400 Bad Request", "Request too large.").await;
            return None;
        }
    }
    match callback_query(&String::from_utf8_lossy(&request), state) {
        Ok(query) => Some((stream, query)),
        Err(status) => {
            reply(&mut stream, status, "Nothing to see here.").await;
            None
        }
    }
}

/// The callback's parameters, or the status to refuse the request with.
fn callback_query(request: &str, state: &str) -> Result<HashMap<String, String>, &'static str> {
    let mut line = request.lines().next().unwrap_or_default().split(' ');
    let (method, target) = (line.next(), line.next().unwrap_or_default());
    let url = Url::parse("http://127.0.0.1")
        .and_then(|base| base.join(target))
        .map_err(|_| "400 Bad Request")?;
    if url.path() != "/callback" {
        return Err("404 Not Found");
    }
    let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
    let answered = query.contains_key("code") || query.contains_key("error");
    if method == Some("GET") && answered && query.get("state").is_some_and(|s| s == state) {
        Ok(query)
    } else {
        Err("400 Bad Request")
    }
}

/// Answers and closes, reading what is left so the answer is not cut off.
async fn reply(stream: &mut TcpStream, status: &str, message: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Hamnava</title>\
         <body style=\"font:18px system-ui;margin:20vh auto;max-width:28em;text-align:center\">\
         <p>{message}</p>"
    );
    let answer = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\n\
         content-length: {}\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\n\
         connection: close\r\n\r\n{body}",
        body.len()
    );
    let finish = async {
        stream.write_all(answer.as_bytes()).await?;
        stream.shutdown().await?;
        let mut rest = stream.take(65_536);
        tokio::io::copy(&mut rest, &mut tokio::io::sink()).await
    };
    let _ = tokio::time::timeout(Duration::from_secs(1), finish).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_pages_are_opened() {
        let online = "https://mcp.example.com/mcp";
        let state = |url, page| page_state(url, page).is_some();
        assert!(state(online, "https://example.com/authorize?state=abc"));
        assert!(!state(online, "http://example.com/authorize?state=abc"));
        assert!(!state(online, "http://127.0.0.1/authorize?state=abc"));
        assert!(!state(
            online,
            "file:///C:/Windows/system32/calc.exe?state=abc"
        ));
        assert!(!state(online, "https://example.com/authorize"));
        assert!(state(
            "http://127.0.0.1:1/mcp",
            "http://127.0.0.1:1/authorize?state=abc"
        ));
    }

    #[test]
    fn callback_needs_the_right_state() {
        let query = |line: &str| callback_query(&format!("{line} HTTP/1.1\r\n\r\n"), "abc");
        assert!(query("GET /callback?code=1&state=abc").is_ok());
        assert!(query("GET /callback?error=access_denied&state=abc").is_ok());
        assert_eq!(
            query("GET /callback?code=1&state=x"),
            Err("400 Bad Request")
        );
        assert_eq!(query("GET /callback?code=1"), Err("400 Bad Request"));
        assert_eq!(query("GET /callback?state=abc"), Err("400 Bad Request"));
        assert_eq!(
            query("POST /callback?code=1&state=abc"),
            Err("400 Bad Request")
        );
        assert_eq!(query("GET /favicon.ico"), Err("404 Not Found"));
        assert_eq!(query(""), Err("404 Not Found"));
    }
}
