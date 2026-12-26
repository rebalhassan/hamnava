#![cfg(feature = "test-server")]
use hamnava_mcp::{
    fixture::{online_reply, HttpFixture, Reply, Request},
    restore, sign_in, AuthError, CredentialStore, HttpClient,
    InMemoryCredentialStore as MemoryCredentials, McpError, SignInError, StoredCredentials,
};
use serde_json::Value;
use std::{collections::HashMap, future::Future, time::Duration};
use tokio::sync::oneshot;

const WAIT: Duration = Duration::from_secs(5);

/// A server that needs sign-in, with its own authorization endpoints.
fn service(expires_in: u32, renews: bool) -> impl Fn(&str, &Request) -> Reply {
    move |origin, request| online_reply(origin, request, &["echo"], expires_in, renews)
}

/// The parts of the authorization page's address a browser would act on.
struct Page {
    redirect: String,
    state: String,
}
impl Page {
    fn parse(address: &str) -> Self {
        let url = url::Url::parse(address).unwrap();
        let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(query["code_challenge_method"], "S256");
        Self {
            redirect: query["redirect_uri"].clone(),
            state: query["state"].clone(),
        }
    }
    fn approved(&self) -> String {
        format!("{}?code=code-1&state={}", self.redirect, self.state)
    }
}

async fn get(url: String) -> u16 {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(url)
        .send()
        .await
        .map_or(0, |reply| reply.status().as_u16())
}

/// Runs a sign-in whose browser does whatever `visit` does.
async fn run<F>(
    server: &HttpFixture,
    store: impl CredentialStore + 'static,
    visit: impl FnOnce(Page) -> F + Send,
) -> Result<(), SignInError>
where
    F: Future<Output = ()> + Send + 'static,
{
    let (_keep, cancel) = oneshot::channel();
    sign_in(
        &format!("{}/mcp", server.origin),
        store,
        |address| {
            tokio::spawn(visit(Page::parse(address)));
            Ok(())
        },
        cancel,
    )
    .await
}

async fn approve(page: Page) {
    assert_eq!(get(page.approved()).await, 200);
}

fn saved(credentials: &StoredCredentials) -> Value {
    serde_json::to_value(credentials).unwrap()["token_response"].clone()
}

#[tokio::test]
async fn sign_in_saves_credentials() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    let store = MemoryCredentials::new();
    run(&server, store.clone(), approve).await.unwrap();
    let credentials = store.load().await.unwrap().unwrap();
    assert_eq!(saved(&credentials)["access_token"], "access-1");
    let registration = server
        .requests()
        .into_iter()
        .find(|request| request.path == "/register")
        .unwrap();
    let registration: Value = serde_json::from_str(&registration.body).unwrap();
    assert_eq!(registration["client_name"], "Hamnava");
    let redirect = registration["redirect_uris"][0].as_str().unwrap();
    assert!(redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/callback"));
}

#[tokio::test]
async fn callback_with_wrong_state_is_ignored() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    run(&server, MemoryCredentials::new(), |page| async move {
        let forged = format!("{}?code=evil&state=guess", page.redirect);
        assert_eq!(get(forged).await, 400);
        let denied = format!("{}?error=access_denied&state=guess", page.redirect);
        assert_eq!(get(denied).await, 400);
        approve(page).await;
    })
    .await
    .unwrap();
    assert!(server.requests().iter().all(|r| !r.body.contains("evil")));
}

#[tokio::test]
async fn browser_noise_is_ignored() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    run(&server, MemoryCredentials::new(), |page| async move {
        let icon = page.redirect.replace("/callback", "/favicon.ico");
        assert_eq!(get(icon).await, 404);
        approve(page).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn denied_consent_is_reported() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    let store = MemoryCredentials::new();
    let result = run(&server, store.clone(), |page| async move {
        get(format!(
            "{}?error=access_denied&state={}",
            page.redirect, page.state
        ))
        .await;
    })
    .await;
    assert!(matches!(result, Err(SignInError::Denied)));
    assert!(store.load().await.unwrap().is_none());
}

#[tokio::test]
async fn cancel_frees_the_port() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    let (cancel, cancelled) = oneshot::channel();
    let mut redirect = None;
    let result = sign_in(
        &format!("{}/mcp", server.origin),
        MemoryCredentials::new(),
        |address| {
            redirect = Some(Page::parse(address).redirect);
            cancel.send(()).unwrap();
            Ok(())
        },
        cancelled,
    )
    .await;
    assert!(matches!(result, Err(SignInError::Cancelled)));
    let port = url::Url::parse(&redirect.unwrap()).unwrap().port().unwrap();
    assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
}

#[tokio::test]
async fn oversized_callback_is_refused() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    run(&server, MemoryCredentials::new(), |page| async move {
        let huge = format!("{}&pad={}", page.approved(), "x".repeat(9000));
        assert_eq!(get(huge).await, 400);
        approve(page).await;
    })
    .await
    .unwrap();
}

struct FullKeychain;
#[async_trait::async_trait]
impl CredentialStore for FullKeychain {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        Ok(None)
    }
    async fn save(&self, _: StoredCredentials) -> Result<(), AuthError> {
        Err(AuthError::CredentialStoreError("full".into()))
    }
    async fn clear(&self) -> Result<(), AuthError> {
        Ok(())
    }
}

#[tokio::test]
async fn failed_save_is_reported() {
    let server = HttpFixture::start(service(3600, true)).await.unwrap();
    let result = run(&server, FullKeychain, |page| async move {
        get(page.approved()).await;
    })
    .await;
    assert!(matches!(result, Err(SignInError::NotSaved)));
}

async fn reconnect(server: &HttpFixture, store: MemoryCredentials) -> Result<(), McpError> {
    let url = format!("{}/mcp", server.origin);
    let auth = restore(&url, store).await?;
    let client = HttpClient::connect(&url, Some(auth), WAIT).await?;
    assert_eq!(client.list_tools(WAIT).await?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn restore_refreshes_an_expired_token() {
    let server = HttpFixture::start(service(0, true)).await.unwrap();
    let store = MemoryCredentials::new();
    run(&server, store.clone(), approve).await.unwrap();
    reconnect(&server, store.clone()).await.unwrap();
    let credentials = store.load().await.unwrap().unwrap();
    assert_eq!(saved(&credentials)["refresh_token"], "refresh-2");
}

#[tokio::test]
async fn missing_or_rejected_sign_in_asks_again() {
    let server = HttpFixture::start(service(0, false)).await.unwrap();
    let store = MemoryCredentials::new();
    let missing = reconnect(&server, store.clone()).await;
    assert!(matches!(missing, Err(McpError::SignInRequired)));
    run(&server, store.clone(), approve).await.unwrap();
    let rejected = reconnect(&server, store).await;
    assert!(matches!(rejected, Err(McpError::SignInRequired)));
}
