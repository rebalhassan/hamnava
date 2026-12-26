//! Opening a connection to one connected app.
use super::{Connector, KeychainCredentials, Link};
use hamnava_mcp::{restore, Connection, CredentialStore, HttpClient, McpError};
use hamnava_secrets::SecretStore;
use std::{sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::Instant};

/// Longest a sign-in renewal may take once started.
const RENEW: Duration = Duration::from_secs(30);

/// Taken while loading a sign-in, so runs starting together renew it once:
/// the second one finds the first one's fresh sign-in.
static LOADING: Mutex<()> = Mutex::const_new(());

/// Connects to `connector`, using the saved sign-in when it needs one. A
/// sign-in the app no longer accepts is deleted, which is how the Connectors
/// page knows to offer signing in again.
///
/// # Errors
/// Returns `SignInRequired` when the user must sign in again, and
/// `Unreachable` or `Timeout` when the app did not answer.
pub async fn open(
    connector: &Connector,
    secrets: Arc<dyn SecretStore>,
    timeout: Duration,
) -> Result<Connection, McpError> {
    let deadline = Instant::now() + timeout;
    let (url, secret) = match connector.link {
        Link::Local { url } => {
            return HttpClient::connect(url, None, timeout)
                .await
                .map(Into::into);
        }
        Link::SignIn { url, secret } => (url, secret),
    };
    let saved = KeychainCredentials::new(secrets, secret);
    let used = saved.load().await.ok().flatten();
    let connected = connect(url, saved.clone(), deadline).await;
    if let (Err(McpError::SignInRequired), Some(used)) = (&connected, used) {
        if saved.forget(&used.client_id).await.is_err() {
            tracing::warn!("a rejected sign-in could not be deleted");
        }
    }
    connected.map(Into::into)
}

async fn connect(
    url: &'static str,
    saved: KeychainCredentials,
    deadline: Instant,
) -> Result<HttpClient, McpError> {
    // Kept apart from this caller's time limit: a renewal cut off half way
    // could spend the refresh token without saving its successor, which would
    // sign the user out. It ends by itself after `RENEW`.
    let loading = tokio::spawn(load(url, saved));
    let auth = tokio::time::timeout_at(deadline, loading)
        .await
        .map_err(|_| McpError::Timeout("sign-in"))?
        .map_err(|_| McpError::Closed)??;
    let left = deadline.saturating_duration_since(Instant::now());
    HttpClient::connect(url, Some(auth), left).await
}

async fn load(
    url: &'static str,
    saved: KeychainCredentials,
) -> Result<hamnava_mcp::AuthorizationManager, McpError> {
    let restoring = async {
        let _turn = LOADING.lock().await;
        restore(url, saved).await
    };
    tokio::time::timeout(RENEW, restoring)
        .await
        .map_err(|_| McpError::Timeout("sign-in"))?
}
