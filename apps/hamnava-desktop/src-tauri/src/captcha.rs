//! The Cloudflare sign-in check, done in the user's own browser.
//!
//! Cloudflare can refuse the app's embedded web view, as it does on some Macs.
//! The browser then shows the check on a page served from this computer, which
//! hands back the one-time token.
use std::time::Duration;

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinSet,
};

/// How long the user has to finish in the browser.
const ATTEMPT: Duration = Duration::from_secs(300);
/// How long one browser connection may stay open.
const CONNECTION: Duration = Duration::from_secs(10);
/// Largest request accepted from the browser.
const MAX_REQUEST: usize = 16_384;
/// Browsers open spare connections; more than this at once is not a browser.
const MAX_CONNECTIONS: usize = 32;

/// Why no token came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CaptchaError {
    /// A newer attempt replaced this one.
    #[error("The browser check was cancelled.")]
    Cancelled,
    /// Nobody finished in time.
    #[error("The browser check timed out. Try again.")]
    TimedOut,
    /// The browser could not be opened.
    #[error("Couldn't open your browser.")]
    Browser,
    /// Anything else, such as no free port.
    #[error("The browser check failed. Try again.")]
    Failed,
}

/// The attempt in progress, so a new one can replace it.
#[derive(Default)]
pub struct BrowserCheck(std::sync::Mutex<Option<oneshot::Sender<()>>>);

impl BrowserCheck {
    /// Shows the check for `site_key` in the browser and returns its token.
    ///
    /// # Errors
    /// Returns why the attempt ended without a token.
    pub async fn run(
        &self,
        site_key: &str,
        open_browser: impl FnOnce(&str) -> Result<(), String> + Send,
    ) -> Result<String, CaptchaError> {
        let (replaced, cancel) = oneshot::channel();
        // Dropping the previous sender ends the previous attempt.
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(replaced);
        tokio::select! {
            biased;
            _ = cancel => Err(CaptchaError::Cancelled),
            result = tokio::time::timeout(ATTEMPT, attempt(site_key, open_browser)) => {
                result.unwrap_or(Err(CaptchaError::TimedOut))
            }
        }
    }
}

/// What this computer serves for one attempt.
#[derive(Clone)]
struct Page {
    /// `localhost:<port>`, the only name the browser may use for it.
    host: String,
    /// Unguessable, so other pages and programs cannot answer.
    secret: String,
    site_key: String,
}

async fn attempt(
    site_key: &str,
    open_browser: impl FnOnce(&str) -> Result<(), String> + Send,
) -> Result<String, CaptchaError> {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    if site_key.is_empty() || site_key.len() > 64 || !site_key.bytes().all(plain) {
        return Err(CaptchaError::Failed);
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| CaptchaError::Failed)?;
    let port = listener
        .local_addr()
        .map_err(|_| CaptchaError::Failed)?
        .port();
    // The name, not 127.0.0.1: Cloudflare only accepts names on the key's list.
    let page = Page {
        host: format!("localhost:{port}"),
        secret: uuid::Uuid::new_v4().simple().to_string(),
        site_key: site_key.to_owned(),
    };
    open_browser(&format!("http://{}/{}", page.host, page.secret))
        .map_err(|_| CaptchaError::Browser)?;

    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let (stream, _) = accepted.map_err(|_| CaptchaError::Failed)?;
                let page = page.clone();
                connections.spawn(async move {
                    let served = tokio::time::timeout(CONNECTION, serve(stream, &page));
                    served.await.ok().flatten()
                });
            }
            Some(done) = connections.join_next() => {
                if let Ok(Some(token)) = done {
                    return Ok(token);
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Show,
    Token(String),
}

/// Answers one request, returning the token if it carried one.
async fn serve(mut stream: TcpStream, page: &Page) -> Option<String> {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).await.ok()?;
        request.extend_from_slice(chunk.get(..read).filter(|bytes| !bytes.is_empty())?);
        if request.len() > MAX_REQUEST {
            reply(
                &mut stream,
                "400 Bad Request",
                "",
                &message("Request too large."),
            )
            .await;
            return None;
        }
    }
    match parse(&String::from_utf8_lossy(&request), page) {
        Ok(Request::Show) => {
            let nonce = uuid::Uuid::new_v4().simple().to_string();
            let policy = format!(
                "default-src 'none'; script-src 'nonce-{nonce}' https://challenges.cloudflare.com; \
                 frame-src https://challenges.cloudflare.com; \
                 connect-src https://challenges.cloudflare.com; style-src 'unsafe-inline'; \
                 base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
            );
            reply(&mut stream, "200 OK", &policy, &check_page(page, &nonce)).await;
            None
        }
        Ok(Request::Token(token)) => {
            let done = message("Verified. You can close this tab and go back to Hamnava.");
            reply(&mut stream, "200 OK", "", &done).await;
            Some(token)
        }
        Err(status) => {
            reply(&mut stream, status, "", &message("Nothing to see here.")).await;
            None
        }
    }
}

/// What the browser asked for, or the status to refuse it with.
fn parse(request: &str, page: &Page) -> Result<Request, &'static str> {
    let mut lines = request.lines();
    let mut line = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (line.next(), line.next().unwrap_or_default());
    let host = lines
        .filter_map(|header| header.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.trim());
    if method != Some("GET") || host != Some(page.host.as_str()) {
        return Err("400 Bad Request");
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path.strip_prefix('/') != Some(page.secret.as_str()) {
        return Err("404 Not Found");
    }
    let Some(token) = query.strip_prefix("token=") else {
        return Ok(Request::Show);
    };
    // Cloudflare's tokens need no escaping, so anything else is not one.
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    if token.is_empty() || token.len() > 2048 || !token.bytes().all(plain) {
        return Err("400 Bad Request");
    }
    Ok(Request::Token(token.to_owned()))
}

const STYLE: &str = "font:18px system-ui;margin:20vh auto;max-width:28em;text-align:center";

fn message(text: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><title>Hamnava</title>\
         <body style=\"{STYLE}\"><p>{text}</p>"
    )
}

/// The page with the check. `site_key` was limited to plain characters.
fn check_page(page: &Page, nonce: &str) -> String {
    let Page {
        secret, site_key, ..
    } = page;
    format!(
        "<!doctype html><meta charset=utf-8><title>Sign in to Hamnava</title>\
         <body style=\"{STYLE}\"><p>Complete this check to sign in to Hamnava.</p>\
         <div id=check></div><p id=note></p>\
         <script nonce=\"{nonce}\">\
         const note = text => document.getElementById('note').textContent = text;\
         function ready() {{ turnstile.render('#check', {{ sitekey: '{site_key}',\
         callback: token => location.replace('/{secret}?token=' + token),\
         'error-callback': code => {{ note('Cloudflare could not verify this browser (code ' + code + ').'); return true; }} }}); }}\
         </script>\
         <script nonce=\"{nonce}\" async \
         src=\"https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit&onload=ready\"></script>"
    )
}

/// Answers and closes, reading what is left so the answer is not cut off.
async fn reply(stream: &mut TcpStream, status: &str, policy: &str, body: &str) {
    let policy = if policy.is_empty() {
        "default-src 'none'; style-src 'unsafe-inline'"
    } else {
        policy
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\n\
         content-length: {}\r\ncontent-security-policy: {policy}\r\ncache-control: no-store\r\n\
         referrer-policy: strict-origin\r\nx-content-type-options: nosniff\r\n\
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

    fn page() -> Page {
        Page {
            host: "localhost:5".into(),
            secret: "abc".into(),
            site_key: "0x4key".into(),
        }
    }

    fn ask(target: &str, host: &str) -> Result<Request, &'static str> {
        parse(
            &format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            &page(),
        )
    }

    #[test]
    fn only_the_secret_page_on_the_right_host_is_served() {
        assert_eq!(ask("/abc", "localhost:5"), Ok(Request::Show));
        assert_eq!(ask("/", "localhost:5"), Err("404 Not Found"));
        assert_eq!(ask("/abcd?token=t", "localhost:5"), Err("404 Not Found"));
        assert_eq!(ask("/abc", "evil.example:5"), Err("400 Bad Request"));
        assert_eq!(
            parse("POST /abc HTTP/1.1\r\nHost: localhost:5\r\n\r\n", &page()),
            Err("400 Bad Request")
        );
        assert_eq!(parse("", &page()), Err("400 Bad Request"));
    }

    #[test]
    fn tokens_are_plain_and_bounded() {
        assert_eq!(
            ask("/abc?token=0.aB-_9", "localhost:5"),
            Ok(Request::Token("0.aB-_9".into()))
        );
        for bad in ["", "a%0Ab", "a&b=1", &"x".repeat(2049)] {
            let target = format!("/abc?token={bad}");
            assert_eq!(ask(&target, "localhost:5"), Err("400 Bad Request"));
        }
    }

    async fn get(url: &str) -> String {
        let rest = url.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let port = host.strip_prefix("localhost:").unwrap();
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).await.unwrap();
        answer
    }

    #[tokio::test]
    async fn the_browser_hands_back_the_token() {
        let (sender, receiver) = oneshot::channel();
        let browser = tokio::spawn(async move {
            let url: String = receiver.await.unwrap();
            let shown = get(&url).await;
            let done = get(&format!("{url}?token=one-time")).await;
            (shown, done)
        });
        let token = BrowserCheck::default()
            .run("0x4key", move |url| sender.send(url.to_owned()))
            .await;
        assert_eq!(token, Ok("one-time".into()));
        let (shown, done) = browser.await.unwrap();
        assert!(shown.contains("sitekey: '0x4key'"));
        assert!(done.contains("Verified."));
    }

    #[tokio::test]
    async fn a_new_attempt_replaces_the_old_one() {
        let check = std::sync::Arc::new(BrowserCheck::default());
        let (opened, first_open) = oneshot::channel();
        let first = tokio::spawn({
            let check = check.clone();
            async move {
                check
                    .run("0x4key", |_| opened.send(()).map_err(|()| String::new()))
                    .await
            }
        });
        first_open.await.unwrap();
        let second = check.run("0x4key", |_| Err("no browser".into())).await;
        assert_eq!(second, Err(CaptchaError::Browser));
        assert_eq!(first.await.unwrap(), Err(CaptchaError::Cancelled));
    }

    #[tokio::test]
    async fn an_odd_site_key_opens_nothing() {
        for key in ["", "a'b", "</script>"] {
            let result = BrowserCheck::default()
                .run(key, |_| panic!("opened a browser"))
                .await;
            assert_eq!(result, Err(CaptchaError::Failed));
        }
    }
}
