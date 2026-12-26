//! Connecting and disconnecting apps from the Connectors page.
use super::{by_id, Access, Connector, ConnectorState, KeychainCredentials, Link};
use hamnava_mcp::{
    restore, sign_in, CredentialStore, HttpClient, InMemoryCredentialStore, McpError, SignInError,
};
use hamnava_secrets::SecretStore;
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::sync::{oneshot, Notify};

/// Longest the check of a newly connected app may take, per step.
const CHECK: Duration = Duration::from_secs(15);
/// Longest disconnecting waits for a sign-in renewal to finish.
const RENEWAL_WAIT: Duration = Duration::from_secs(5);

/// One app as the Connectors page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectorCard {
    /// Catalogue id, sent back to connect or disconnect.
    pub id: &'static str,
    /// Name shown to the user.
    pub name: &'static str,
    /// Whether the user connected it.
    pub connected: bool,
    /// Whether it is connected but its sign-in stopped working.
    pub needs_sign_in: bool,
    /// Whether it is being connected right now.
    pub connecting: bool,
    /// How many actions the user chose to always allow.
    pub always_allowed: usize,
}

/// Why connecting or disconnecting did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum ConnectFailure {
    /// The app on this computer is closed or not set up.
    #[error("the app did not answer")]
    NotReachable,
    /// The user cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The user declined in the browser.
    #[error("access was declined")]
    Denied,
    /// The sign-in was not finished in time.
    #[error("sign-in was not finished")]
    TimedOut,
    /// The online app could not be reached.
    #[error("the service could not be reached")]
    Offline,
    /// Unknown app, or a version without any action Hamnava knows.
    #[error("this app or version is not supported")]
    Unsupported,
    /// The sign-in or the settings could not be saved.
    #[error("the connection could not be saved")]
    NotSaved,
    /// Another app is being connected.
    #[error("another app is being connected")]
    Busy,
    /// Asked from a window that may not change connections.
    #[error("not allowed from this window")]
    Forbidden,
}

impl From<SignInError> for ConnectFailure {
    fn from(error: SignInError) -> Self {
        match error {
            SignInError::Cancelled => Self::Cancelled,
            SignInError::Denied => Self::Denied,
            SignInError::TimedOut | SignInError::Browser => Self::TimedOut,
            SignInError::NotSaved => Self::NotSaved,
            SignInError::Failed => Self::Offline,
        }
    }
}

/// Connects, disconnects and lists apps, one connection attempt at a time.
pub struct Connectors {
    config_path: PathBuf,
    config_write: Arc<tokio::sync::Mutex<()>>,
    secrets: Arc<dyn SecretStore>,
    catalogue: &'static [Connector],
    /// The app being connected and what cancels it.
    attempt: Mutex<Option<(&'static str, Arc<Notify>)>>,
}

/// Marks the attempt finished, however it ends.
struct Attempt<'a>(&'a Connectors);
impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        self.0.current().take();
    }
}

impl Connectors {
    /// Manages the connectors saved in the config at `config_path`, writing
    /// it only while holding `config_write`.
    #[must_use]
    pub fn new(
        config_path: PathBuf,
        config_write: Arc<tokio::sync::Mutex<()>>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            config_path,
            config_write,
            secrets,
            catalogue: super::catalogue(),
            attempt: Mutex::new(None),
        }
    }

    fn current(&self) -> std::sync::MutexGuard<'_, Option<(&'static str, Arc<Notify>)>> {
        self.attempt.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn find(&self, id: &str) -> Result<&'static Connector, ConnectFailure> {
        let mut catalogue = self.catalogue.iter();
        catalogue
            .find(|connector| connector.id == id)
            .ok_or(ConnectFailure::Unsupported)
    }

    /// Every app, with its saved state.
    pub async fn list(&self) -> Vec<ConnectorCard> {
        let path = self.config_path.clone();
        let saved = tokio::task::spawn_blocking(move || crate::load_config(&path))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
            .mcp
            .connectors;
        let connecting = self.current().as_ref().map(|(id, _)| *id);
        let mut cards = Vec::new();
        for connector in self.catalogue {
            let state = saved.iter().find(|state| state.id == connector.id);
            let needs_sign_in = match connector.link {
                Link::SignIn { secret, .. } if state.is_some() => {
                    let session = KeychainCredentials::new(Arc::clone(&self.secrets), secret);
                    matches!(session.load().await, Ok(None))
                }
                _ => false,
            };
            cards.push(ConnectorCard {
                id: connector.id,
                name: connector.name,
                connected: state.is_some(),
                needs_sign_in,
                connecting: connecting == Some(connector.id),
                always_allowed: state.map_or(0, always_allowed),
            });
        }
        cards
    }

    /// Connects an app: signs in if it needs that, checks that it offers
    /// actions Hamnava knows, and only then saves anything.
    ///
    /// # Errors
    /// Returns why the app is not connected; nothing was changed.
    pub async fn connect(
        &self,
        id: &str,
        open_browser: impl FnOnce(&str) -> Result<(), String> + Send,
    ) -> Result<(), ConnectFailure> {
        let connector = self.find(id)?;
        let cancel = Arc::new(Notify::new());
        {
            let mut current = self.current();
            if current.is_some() {
                return Err(ConnectFailure::Busy);
            }
            *current = Some((connector.id, Arc::clone(&cancel)));
        }
        let _attempt = Attempt(self);
        let session = InMemoryCredentialStore::new();
        tokio::select! {
            biased;
            () = cancel.notified() => return Err(ConnectFailure::Cancelled),
            checked = check(connector, session.clone(), open_browser) => checked?,
        }
        // Past this point the attempt finishes even if cancel is pressed.
        if let Link::SignIn { secret, .. } = connector.link {
            let session = session.load().await.ok().flatten();
            let keychain = KeychainCredentials::new(Arc::clone(&self.secrets), secret);
            let saved = async {
                let _renewal = keychain.acquire_refresh_guard().await?;
                match session {
                    Some(session) => keychain.save(session).await,
                    None => Err(hamnava_mcp::AuthError::AuthorizationRequired),
                }
            };
            saved.await.map_err(|_| ConnectFailure::NotSaved)?;
        }
        let id = connector.id.to_owned();
        let saved = self.update(move |connectors| {
            if !connectors.iter().any(|state| state.id == id) {
                connectors.push(ConnectorState {
                    id,
                    auto_tools: Vec::new(),
                });
            }
        });
        if let Err(error) = saved.await {
            let _ = self.forget(connector).await;
            return Err(error);
        }
        Ok(())
    }

    /// Cancels the attempt in progress, if any.
    pub fn cancel(&self) {
        if let Some((_, cancel)) = self.current().as_ref() {
            cancel.notify_one();
        }
    }

    /// Forgets an app: its sign-in and its place in the config. Works offline.
    ///
    /// # Errors
    /// Returns `NotSaved` when either could not be removed. The app then stays
    /// listed as connected, so the user can try again.
    pub async fn disconnect(&self, id: &str) -> Result<(), ConnectFailure> {
        let connector = self.find(id)?;
        self.forget(connector).await?;
        self.update(|connectors| connectors.retain(|s| s.id != connector.id))
            .await
    }

    /// Makes every action of an app ask again.
    ///
    /// # Errors
    /// Returns `NotSaved` when the config could not be written.
    pub async fn reset_permissions(&self, id: &str) -> Result<(), ConnectFailure> {
        let id = self.find(id)?.id;
        self.update(move |connectors| {
            for state in connectors.iter_mut().filter(|state| state.id == id) {
                state.auto_tools.clear();
            }
        })
        .await
    }

    async fn forget(&self, connector: &Connector) -> Result<(), ConnectFailure> {
        let Link::SignIn { secret, .. } = connector.link else {
            return Ok(());
        };
        let keychain = KeychainCredentials::new(Arc::clone(&self.secrets), secret);
        // A renewal in progress would save a new sign-in after the deletion.
        let _renewal = tokio::time::timeout(RENEWAL_WAIT, keychain.acquire_refresh_guard()).await;
        keychain.clear().await.map_err(|_| ConnectFailure::NotSaved)
    }

    async fn update(
        &self,
        change: impl FnOnce(&mut Vec<ConnectorState>) + Send + 'static,
    ) -> Result<(), ConnectFailure> {
        let gate = Arc::clone(&self.config_write).lock_owned().await;
        let path = self.config_path.clone();
        let saved = tokio::task::spawn_blocking(move || {
            let _gate = gate;
            let mut config = crate::load_config(&path).ok()?;
            change(&mut config.mcp.connectors);
            crate::save_config(&path, &config).ok()
        });
        let saved = saved.await.ok().flatten();
        saved.ok_or(ConnectFailure::NotSaved)
    }
}

/// Saved choices that have an effect.
fn always_allowed(state: &ConnectorState) -> usize {
    by_id(&state.id).map_or(0, |connector| {
        let chosen = connector.tools.iter();
        chosen
            .filter(|rule| rule.access == Access::Ask && state.runs_unasked(rule))
            .count()
    })
}

/// Signs in if needed and confirms the app offers at least one known action.
// The lint treats a connection like a held lock; it must live this long.
#[allow(clippy::significant_drop_tightening)]
async fn check(
    connector: &Connector,
    session: InMemoryCredentialStore,
    open_browser: impl FnOnce(&str) -> Result<(), String> + Send,
) -> Result<(), ConnectFailure> {
    let silent = match connector.link {
        Link::Local { .. } => ConnectFailure::NotReachable,
        Link::SignIn { .. } => ConnectFailure::Offline,
    };
    let failure = |error: McpError| match error {
        McpError::Unreachable | McpError::Timeout(_) | McpError::Closed => silent,
        _ => ConnectFailure::Unsupported,
    };
    let (url, auth) = match connector.link {
        Link::Local { url } => (url, None),
        Link::SignIn { url, .. } => {
            // Cancelling drops this whole future, which closes the listener.
            let (_running, never) = oneshot::channel();
            sign_in(url, session.clone(), open_browser, never).await?;
            (url, Some(restore(url, session).await.map_err(failure)?))
        }
    };
    let client = HttpClient::connect(url, auth, CHECK)
        .await
        .map_err(failure)?;
    let offered = client.list_tools(CHECK).await;
    client.shutdown().await;
    let offered = offered.map_err(failure)?;
    if offered
        .iter()
        .any(|tool| connector.rule(&tool.name).is_some())
    {
        Ok(())
    } else {
        Err(ConnectFailure::Unsupported)
    }
}

#[cfg(test)]
// The lint treats a connection like a held lock; it must live this long.
#[allow(clippy::significant_drop_tightening)]
mod tests {
    use super::*;
    use hamnava_mcp::fixture::{answer_sign_in, mcp_reply, online_reply, HttpFixture, Reply};
    use hamnava_secrets::{NullSecretStore, SecretKey};

    struct Setup {
        connectors: Arc<Connectors>,
        secrets: Arc<NullSecretStore>,
        _dir: tempfile::TempDir,
    }
    impl Setup {
        /// The real connector `id`, reached at `origin`.
        fn new(id: &str, origin: &str) -> Self {
            let mut connector = *by_id(id).unwrap();
            let url: &'static str = Box::leak(format!("{origin}/mcp").into_boxed_str());
            connector.link = match connector.link {
                Link::Local { .. } => Link::Local { url },
                Link::SignIn { secret, .. } => Link::SignIn { url, secret },
            };
            let dir = tempfile::tempdir().unwrap();
            let secrets = Arc::new(NullSecretStore::new());
            let mut connectors = Connectors::new(
                dir.path().join("config.toml"),
                Arc::default(),
                Arc::clone(&secrets) as Arc<dyn SecretStore>,
            );
            crate::save_config(&connectors.config_path, &crate::Config::default()).unwrap();
            connectors.catalogue = Box::leak(Box::new([connector]));
            Self {
                connectors: Arc::new(connectors),
                secrets,
                _dir: dir,
            }
        }
        fn saved(&self) -> Vec<ConnectorState> {
            let config = crate::load_config(&self.connectors.config_path).unwrap();
            config.mcp.connectors
        }
        fn signed_in(&self) -> bool {
            self.secrets
                .get(SecretKey::NotionSession)
                .unwrap()
                .is_some()
        }
        async fn card(&self) -> ConnectorCard {
            self.connectors.list().await.remove(0)
        }
    }

    fn no_browser(_: &str) -> Result<(), String> {
        panic!("a local app must not open the browser")
    }
    fn answering(answer: &'static str) -> impl FnOnce(&str) -> Result<(), String> + Send {
        move |page| {
            let page = page.to_owned();
            tokio::spawn(async move { answer_sign_in(&page, answer).await });
            Ok(())
        }
    }
    async fn local(tools: &'static [&'static str]) -> HttpFixture {
        HttpFixture::start(move |_, request| mcp_reply(request, tools, false))
            .await
            .unwrap()
    }
    async fn online(tools: &'static [&'static str]) -> HttpFixture {
        HttpFixture::start(move |origin, request| online_reply(origin, request, tools, 3600, true))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn connect_saves_only_after_tools_are_found() {
        let app = local(&["list_decks"]).await;
        let setup = Setup::new("anki", &app.origin);
        assert!(!setup.card().await.connected);
        setup.connectors.connect("anki", no_browser).await.unwrap();
        setup.connectors.connect("anki", no_browser).await.unwrap();
        assert_eq!(setup.saved().len(), 1);
        assert!(setup.card().await.connected);
    }

    #[tokio::test]
    async fn signing_in_connects_and_keeps_the_sign_in() {
        let app = online(&["notion-search"]).await;
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
        assert!(setup.signed_in());
        let card = setup.card().await;
        assert!(card.connected && !card.needs_sign_in);
    }

    #[tokio::test]
    async fn no_matching_tools_is_unsupported() {
        let app = local(&["renamed"]).await;
        let setup = Setup::new("anki", &app.origin);
        let result = setup.connectors.connect("anki", no_browser).await;
        assert_eq!(result, Err(ConnectFailure::Unsupported));
        assert_eq!(setup.saved().len(), 0);
    }

    #[tokio::test]
    async fn failed_check_after_sign_in_removes_credentials() {
        let app = online(&["renamed"]).await;
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        let result = setup.connectors.connect("notion", browser).await;
        assert_eq!(result, Err(ConnectFailure::Unsupported));
        assert!(!setup.signed_in());
        assert_eq!(setup.saved().len(), 0);
    }

    #[tokio::test]
    async fn declining_is_reported() {
        let app = online(&["notion-search"]).await;
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("error=access_denied");
        let result = setup.connectors.connect("notion", browser).await;
        assert_eq!(result, Err(ConnectFailure::Denied));
        assert!(!setup.signed_in() && setup.saved().is_empty());
    }

    #[tokio::test]
    async fn closed_app_is_not_reachable() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let setup = Setup::new("fusion", &format!("http://{port}"));
        let result = setup.connectors.connect("fusion", no_browser).await;
        assert_eq!(result, Err(ConnectFailure::NotReachable));
        assert_eq!(setup.saved().len(), 0);
    }

    #[tokio::test]
    async fn cancel_returns_to_available() {
        let app = online(&["notion-search"]).await;
        let setup = Setup::new("notion", &app.origin);
        setup.connectors.cancel();
        let (opened, page_open) = oneshot::channel();
        let connectors = Arc::clone(&setup.connectors);
        let first = tokio::spawn(async move {
            let browser = |_: &str| opened.send(()).map_err(|()| String::new());
            connectors.connect("notion", browser).await
        });
        page_open.await.unwrap();
        // The page may have been left and opened again meanwhile.
        assert!(setup.card().await.connecting);
        let busy = setup.connectors.connect("notion", no_browser).await;
        assert_eq!(busy, Err(ConnectFailure::Busy));
        setup.connectors.cancel();
        assert_eq!(first.await.unwrap(), Err(ConnectFailure::Cancelled));
        assert!(!setup.card().await.connecting);
        assert!(!setup.signed_in() && setup.saved().is_empty());
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
    }

    #[tokio::test]
    async fn disconnect_works_offline() {
        let app = online(&["notion-search"]).await;
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
        drop(app);
        setup.connectors.disconnect("notion").await.unwrap();
        assert!(!setup.signed_in() && setup.saved().is_empty());
        assert!(!setup.card().await.connected);
    }

    #[tokio::test]
    async fn rejected_sign_in_sets_needs_sign_in() {
        let app = online(&["notion-search"]).await;
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
        // The user removes Hamnava's access in the app: every call is refused.
        let revoked = HttpFixture::start(|origin, request| {
            if request.path == "/mcp" {
                Reply::status(401).header("www-authenticate", "Bearer")
            } else {
                online_reply(origin, request, &[], 3600, true)
            }
        })
        .await
        .unwrap();
        let moved = setup
            .secrets
            .get(SecretKey::NotionSession)
            .unwrap()
            .unwrap()
            .expose()
            .replace(&app.origin, &revoked.origin);
        setup
            .secrets
            .set(
                SecretKey::NotionSession,
                &hamnava_secrets::Secret::new(moved),
            )
            .unwrap();
        let mut connector = *setup.connectors.find("notion").unwrap();
        connector.link = Link::SignIn {
            url: Box::leak(format!("{}/mcp", revoked.origin).into_boxed_str()),
            secret: SecretKey::NotionSession,
        };
        let secrets = Arc::clone(&setup.secrets) as Arc<dyn SecretStore>;
        let result = super::super::open(&connector, secrets, CHECK).await;
        assert!(matches!(result, Err(McpError::SignInRequired)));
        let card = setup.card().await;
        assert!(card.connected && card.needs_sign_in);
    }

    /// Makes the saved access token look long expired.
    fn expire(setup: &Setup, keep_refresh_token: bool) {
        let key = SecretKey::NotionSession;
        let saved = setup.secrets.get(key).unwrap().unwrap();
        let mut saved: serde_json::Value = serde_json::from_str(saved.expose()).unwrap();
        saved["token_received_at"] = 1.into();
        if !keep_refresh_token {
            let token = saved["token_response"].as_object_mut().unwrap();
            assert!(token.remove("refresh_token").is_some());
        }
        let saved = hamnava_secrets::Secret::new(saved.to_string());
        setup.secrets.set(key, &saved).unwrap();
    }

    async fn open_saved(setup: &Setup) -> Result<hamnava_mcp::Connection, McpError> {
        let connector = setup.connectors.find("notion").unwrap();
        let secrets = Arc::clone(&setup.secrets) as Arc<dyn SecretStore>;
        super::super::open(connector, secrets, CHECK).await
    }

    #[tokio::test]
    async fn expired_sign_in_without_renewal_sets_needs_sign_in() {
        let app = online(&["notion-search"]).await;
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
        expire(&setup, false);
        let result = open_saved(&setup).await;
        assert!(matches!(result, Err(McpError::SignInRequired)));
        assert!(setup.card().await.needs_sign_in);
    }

    #[tokio::test]
    async fn removed_registration_sets_needs_sign_in() {
        let app = HttpFixture::start(|origin, request| {
            if request.body.contains("grant_type=refresh_token") {
                Reply::json(401, &serde_json::json!({"error": "invalid_client"}))
            } else {
                online_reply(origin, request, &["notion-search"], 3600, true)
            }
        })
        .await
        .unwrap();
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
        expire(&setup, true);
        let result = open_saved(&setup).await;
        assert!(matches!(result, Err(McpError::SignInRequired)));
        assert!(setup.card().await.needs_sign_in);
    }

    #[tokio::test]
    async fn failed_renewal_keeps_the_sign_in() {
        let app = HttpFixture::start(|origin, request| {
            if request.body.contains("grant_type=refresh_token") {
                Reply::json(
                    503,
                    &serde_json::json!({"error": "temporarily_unavailable"}),
                )
            } else {
                online_reply(origin, request, &["notion-search"], 3600, true)
            }
        })
        .await
        .unwrap();
        let setup = Setup::new("notion", &app.origin);
        let browser = answering("code=1");
        setup.connectors.connect("notion", browser).await.unwrap();
        expire(&setup, true);
        assert!(open_saved(&setup).await.is_err());
        assert!(!setup.card().await.needs_sign_in);
    }

    #[tokio::test]
    async fn disconnect_can_be_retried_when_the_keychain_is_locked() {
        let mut setup = Setup::new("notion", "http://127.0.0.1:9");
        let connectors = Arc::get_mut(&mut setup.connectors).unwrap();
        connectors.secrets = Arc::new(NullSecretStore::unavailable());
        let change = |connectors: &mut Vec<ConnectorState>| {
            connectors.push(ConnectorState {
                id: "notion".into(),
                auto_tools: Vec::new(),
            });
        };
        setup.connectors.update(change).await.unwrap();
        let result = setup.connectors.disconnect("notion").await;
        assert_eq!(result, Err(ConnectFailure::NotSaved));
        assert!(setup.card().await.connected);
    }

    #[tokio::test]
    async fn permissions_are_counted_and_reset() {
        let setup = Setup::new("anki", "http://127.0.0.1:9");
        let change = |connectors: &mut Vec<ConnectorState>| {
            connectors.push(ConnectorState {
                id: "anki".into(),
                auto_tools: vec!["add_note".into(), "update_note_fields".into()],
            });
        };
        setup.connectors.update(change).await.unwrap();
        assert_eq!(setup.card().await.always_allowed, 1);
        setup.connectors.reset_permissions("anki").await.unwrap();
        assert_eq!(setup.saved()[0].auto_tools.len(), 0);
        assert!(setup.card().await.connected);
    }

    #[tokio::test]
    async fn unknown_id_is_rejected() {
        let setup = Setup::new("anki", "http://127.0.0.1:9");
        let unsupported = Err(ConnectFailure::Unsupported);
        assert_eq!(
            setup.connectors.connect("resolve", no_browser).await,
            unsupported
        );
        assert_eq!(setup.connectors.disconnect("resolve").await, unsupported);
    }

    #[test]
    fn failures_serialize_as_the_page_expects() {
        let text = serde_json::to_string(&ConnectFailure::NotReachable).unwrap();
        assert_eq!(text, "\"not_reachable\"");
    }
}
