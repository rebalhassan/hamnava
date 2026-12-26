//! Supabase Auth + REST calls for the Hamnava account.
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hamnava_net::{AllowedHost, NetClient, NetPolicy};
use hamnava_secrets::{Secret, SecretKey, SecretStore};
use serde::Serialize;
use serde_json::json;

use crate::error::AccountError;
use crate::session::{error_message, AuthResponse, StoredSession};

/// The Supabase project Hamnava talks to.
#[derive(Debug, Clone)]
pub struct Project {
    url: String,
    anon_key: String,
}

impl Project {
    /// The project baked in at build time, if any.
    ///
    /// # Examples
    /// ```
    /// let _ = hamnava_account::Project::from_build();
    /// ```
    #[must_use]
    pub fn from_build() -> Option<Self> {
        Some(Self::new(
            option_env!("HAMNAVA_SUPABASE_URL")?,
            option_env!("HAMNAVA_SUPABASE_ANON_KEY")?,
        ))
    }

    /// A project at `url` with its public anon key.
    ///
    /// # Examples
    /// ```
    /// let _ = hamnava_account::Project::new("https://abc.supabase.co/", "anon");
    /// ```
    #[must_use]
    pub fn new(url: &str, anon_key: &str) -> Self {
        Self {
            url: url.trim_end_matches('/').to_owned(),
            anon_key: anon_key.to_owned(),
        }
    }
}

/// What Settings may know about the account. Never contains tokens.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AccountStatus {
    /// Whether this build can use starter credits at all.
    pub configured: bool,
    /// The signed-in email, if any.
    pub email: Option<String>,
}

/// Signs in with emailed codes and hands out fresh access tokens.
pub struct AccountClient {
    project: Project,
    net: Arc<NetClient>,
    policy: NetPolicy,
    secrets: Arc<dyn SecretStore>,
    refresh: &'static tokio::sync::Mutex<()>,
}

// One keyring slot is shared by the registry and Settings clients.
static SESSION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl AccountClient {
    /// Builds a client allowed to reach only `project`'s origin.
    ///
    /// # Errors
    /// Returns [`AccountError::Net`] if the project URL is not an allowed destination.
    ///
    /// # Examples
    /// ```
    /// use std::sync::Arc;
    /// let net = hamnava_net::NetClient::shared().unwrap();
    /// let secrets = Arc::new(hamnava_secrets::KeyringSecretStore::new());
    /// let project = hamnava_account::Project::new("https://abc.supabase.co", "anon");
    /// assert!(hamnava_account::AccountClient::new(project, net, secrets).is_ok());
    /// ```
    pub fn new(
        project: Project,
        net: Arc<NetClient>,
        secrets: Arc<dyn SecretStore>,
    ) -> Result<Self, AccountError> {
        let policy = NetPolicy::custom_endpoint(&project.url)?;
        Ok(Self {
            project,
            net,
            policy,
            secrets,
            refresh: &SESSION_LOCK,
        })
    }

    /// Where the starter-credits proxy lives.
    #[must_use]
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// assert!(client.proxy_url().ends_with("/functions/v1/proxy"));
    /// # Ok(()) }
    /// ```
    pub fn proxy_url(&self) -> String {
        format!("{}/functions/v1/proxy", self.project.url)
    }

    /// Where the starter-credits voice route lives.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// assert!(client.voice_url().ends_with("/functions/v1/proxy/voice"));
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn voice_url(&self) -> String {
        format!("{}/voice", self.proxy_url())
    }

    async fn post(
        &self,
        path: &str,
        body: &serde_json::Value,
        bearer: Option<&str>,
    ) -> Result<(u16, String), AccountError> {
        let host = AllowedHost::parse(&format!("{}{path}", self.project.url), &self.policy)?;
        let bytes =
            serde_json::to_vec(body).map_err(|e| AccountError::BadResponse(e.to_string()))?;
        let auth = bearer.map(|token| format!("Bearer {token}"));
        let mut headers = vec![("apikey", self.project.anon_key.as_str())];
        if let Some(auth) = auth.as_deref() {
            headers.push(("authorization", auth));
        }
        let response = self
            .net
            .post_json_with_headers(&host, &bytes, &headers)
            .await?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| AccountError::BadResponse(e.to_string()))?;
        Ok((status, text))
    }

    async fn load(&self) -> Result<Option<StoredSession>, AccountError> {
        let secrets = Arc::clone(&self.secrets);
        // Keyring access blocks (zbus on Linux); keep it off Tokio workers.
        let stored = tokio::task::spawn_blocking(move || secrets.get(SecretKey::AccountSession))
            .await
            .map_err(|e| AccountError::BadResponse(e.to_string()))??;
        Ok(stored.and_then(|s| serde_json::from_str(s.expose()).ok()))
    }

    async fn store(&self, session: &StoredSession) -> Result<(), AccountError> {
        let json =
            serde_json::to_string(session).map_err(|e| AccountError::BadResponse(e.to_string()))?;
        let secrets = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || {
            secrets.set(SecretKey::AccountSession, &Secret::new(json))
        })
        .await
        .map_err(|e| AccountError::BadResponse(e.to_string()))??;
        Ok(())
    }

    async fn forget(&self) -> Result<(), AccountError> {
        let secrets = Arc::clone(&self.secrets);
        tokio::task::spawn_blocking(move || secrets.delete(SecretKey::AccountSession))
            .await
            .map_err(|e| AccountError::BadResponse(e.to_string()))??;
        Ok(())
    }

    /// Emails a 6-digit sign-in code, creating the account on first use.
    ///
    /// # Errors
    /// [`AccountError::RateLimited`], [`AccountError::Rejected`] (bad captcha, bad email), or transport errors.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// client.send_code("me@example.com", "captcha-token").await?;
    /// # Ok(()) }
    /// ```
    pub async fn send_code(&self, email: &str, captcha_token: &str) -> Result<(), AccountError> {
        let body = json!({
            "email": email,
            "create_user": true,
            "gotrue_meta_security": { "captcha_token": captcha_token },
        });
        let (status, text) = self.post("/auth/v1/otp", &body, None).await?;
        match status {
            200..=299 => Ok(()),
            429 => Err(AccountError::RateLimited),
            _ => Err(AccountError::Rejected(error_message(&text))),
        }
    }

    /// Exchanges the emailed code for a session and keeps it in the keyring.
    ///
    /// # Errors
    /// [`AccountError::InvalidCode`], [`AccountError::RateLimited`], keyring or transport errors.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// let status = client.verify_code("me@example.com", "123456").await?;
    /// assert!(status.email.is_some());
    /// # Ok(()) }
    /// ```
    pub async fn verify_code(
        &self,
        email: &str,
        code: &str,
    ) -> Result<AccountStatus, AccountError> {
        let _session_operation = self.refresh.lock().await;
        let body = json!({ "type": "email", "email": email, "token": code });
        let (status, text) = self.post("/auth/v1/verify", &body, None).await?;
        match status {
            200..=299 => {}
            429 => return Err(AccountError::RateLimited),
            400 | 401 | 403 => return Err(AccountError::InvalidCode),
            _ => return Err(AccountError::Rejected(error_message(&text))),
        }
        let auth: AuthResponse =
            serde_json::from_str(&text).map_err(|e| AccountError::BadResponse(e.to_string()))?;
        let session = auth.into_session(now(), email);
        self.store(&session).await?;
        Ok(AccountStatus {
            configured: true,
            email: Some(session.email),
        })
    }

    /// A valid access token, refreshing it first when it is about to expire.
    ///
    /// # Errors
    /// [`AccountError::SignedOut`] when there is no session or the server revoked it (the session is then deleted).
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// let token = client.access_token().await?;
    /// // Pass the token only to native HTTP code; never to a webview.
    /// # Ok(()) }
    /// ```
    pub async fn access_token(&self) -> Result<Secret, AccountError> {
        let _one_refresh_at_a_time = self.refresh.lock().await;
        let session = self.load().await?.ok_or(AccountError::SignedOut)?;
        if !session.needs_refresh(now()) {
            return Ok(Secret::new(session.access_token));
        }
        let body = json!({ "refresh_token": session.refresh_token });
        let (status, text) = self
            .post("/auth/v1/token?grant_type=refresh_token", &body, None)
            .await?;
        match status {
            200..=299 => {}
            400 | 401 | 403 => {
                self.forget().await?;
                return Err(AccountError::SignedOut);
            }
            429 => return Err(AccountError::RateLimited),
            _ => return Err(AccountError::Rejected(error_message(&text))),
        }
        let auth: AuthResponse =
            serde_json::from_str(&text).map_err(|e| AccountError::BadResponse(e.to_string()))?;
        let refreshed = auth.into_session(now(), &session.email);
        let token = Secret::new(refreshed.access_token.clone());
        self.store(&refreshed).await?;
        Ok(token)
    }

    /// Who is signed in, read from the keyring only (no network).
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// let status = client.status().await;
    /// assert!(status.configured);
    /// # Ok(()) }
    /// ```
    pub async fn status(&self) -> AccountStatus {
        let email = self.load().await.ok().flatten().map(|s| s.email);
        AccountStatus {
            configured: true,
            email,
        }
    }

    /// Turns starter credits on for this account and returns the balance (granting them once per email).
    ///
    /// # Errors
    /// [`AccountError::SignedOut`], or [`AccountError::Rejected`] with the server reason (`email_not_verified`).
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// let balance = client.activate().await?;
    /// assert!(balance >= 0);
    /// # Ok(()) }
    /// ```
    pub async fn activate(&self) -> Result<i64, AccountError> {
        let token = self.access_token().await?;
        let (status, text) = self
            .post(
                "/rest/v1/rpc/activate_credits",
                &json!({}),
                Some(token.expose()),
            )
            .await?;
        match status {
            200..=299 => text
                .trim()
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .ok_or_else(|| AccountError::BadResponse("invalid balance".into())),
            401 => {
                self.forget_token(&token).await?;
                Err(AccountError::SignedOut)
            }
            _ => Err(AccountError::Rejected(error_message(&text))),
        }
    }

    /// The server-held balance in micro-USD (0 before activation).
    ///
    /// # Errors
    /// [`AccountError::SignedOut`] or transport errors.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// let balance = client.balance().await?;
    /// assert!(balance >= 0);
    /// # Ok(()) }
    /// ```
    pub async fn balance(&self) -> Result<i64, AccountError> {
        let token = self.access_token().await?;
        let url = format!(
            "{}/rest/v1/credit_accounts?select=balance_micros",
            self.project.url
        );
        let host = AllowedHost::parse(&url, &self.policy)?;
        let auth = format!("Bearer {}", token.expose());
        let headers = [
            ("apikey", self.project.anon_key.as_str()),
            ("authorization", auth.as_str()),
        ];
        let response = self.net.get_with_headers(&host, &headers).await?;
        if response.status().as_u16() == 401 {
            self.forget_token(&token).await?;
            return Err(AccountError::SignedOut);
        }
        if !response.status().is_success() {
            return Err(AccountError::Rejected("balance unavailable".into()));
        }
        let text = response
            .text()
            .await
            .map_err(|e| AccountError::BadResponse(e.to_string()))?;
        parse_balance(&text)
    }
    async fn forget_token(&self, rejected: &Secret) -> Result<(), AccountError> {
        let _session_operation = self.refresh.lock().await;
        if self
            .load()
            .await?
            .is_some_and(|s| s.access_token == rejected.expose())
        {
            self.forget().await?;
        }
        Ok(())
    }

    /// Revokes the session server-side (best effort) and deletes it locally.
    ///
    /// # Errors
    /// Keyring errors while deleting; server errors are ignored.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &hamnava_account::AccountClient) -> Result<(), hamnava_account::AccountError> {
    /// client.sign_out().await?;
    /// # Ok(()) }
    /// ```
    pub async fn sign_out(&self) -> Result<(), AccountError> {
        let _session_operation = self.refresh.lock().await;
        let session = self.load().await?;
        self.forget().await?;
        if let Some(session) = session {
            let _ = self
                .post("/auth/v1/logout", &json!({}), Some(&session.access_token))
                .await;
        }
        Ok(())
    }
}

fn parse_balance(text: &str) -> Result<i64, AccountError> {
    #[derive(serde::Deserialize)]
    struct Row {
        balance_micros: i64,
    }
    let rows: Vec<Row> =
        serde_json::from_str(text).map_err(|e| AccountError::BadResponse(e.to_string()))?;
    let balance = rows.first().map_or(0, |r| r.balance_micros);
    if balance < 0 || rows.len() > 1 {
        return Err(AccountError::BadResponse("invalid balance".into()));
    }
    Ok(balance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_secrets::NullSecretStore;
    use std::io::{BufRead, Read, Write};

    fn server(status: u16, response: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let task = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if line.to_ascii_lowercase().starts_with("content-length:") {
                    length = line.split(':').nth(1).unwrap().trim().parse().unwrap();
                }
                request.push_str(&line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            request.push_str(&String::from_utf8(body).unwrap());
            write!(stream, "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{response}", response.len()).unwrap();
            request
        });
        (address, task)
    }

    fn client(url: &str, secrets: Arc<NullSecretStore>) -> AccountClient {
        AccountClient::new(
            Project::new(url, "anon"),
            NetClient::shared().unwrap(),
            secrets,
        )
        .unwrap()
    }

    #[test]
    fn balance_rows_parse_and_missing_row_is_zero() {
        assert_eq!(parse_balance(r#"[{"balance_micros":123}]"#).unwrap(), 123);
        assert_eq!(parse_balance("[]").unwrap(), 0);
        assert!(parse_balance("{}").is_err());
        assert!(parse_balance(r#"[{"balance_micros":-1}]"#).is_err());
    }

    fn expired(secrets: &NullSecretStore) {
        secrets.set(SecretKey::AccountSession, &Secret::new(
            r#"{"access_token":"old","refresh_token":"refresh","expires_at":0,"email":"me@example.com"}"#.into()
        )).unwrap();
    }

    #[tokio::test]
    async fn balance_rejection_forgets_the_session() {
        let (url, server) = server(401, "{}");
        let secrets = Arc::new(NullSecretStore::new());
        secrets.set(SecretKey::AccountSession, &Secret::new(
            r#"{"access_token":"valid","refresh_token":"refresh","expires_at":18446744073709551615,"email":"me@example.com"}"#.into()
        )).unwrap();
        let account = client(&url, secrets.clone());
        assert!(matches!(
            account.balance().await,
            Err(AccountError::SignedOut)
        ));
        assert!(secrets.get(SecretKey::AccountSession).unwrap().is_none());
        server.join().unwrap();
    }

    fn signed_in() -> Arc<NullSecretStore> {
        let secrets = Arc::new(NullSecretStore::new());
        secrets.set(SecretKey::AccountSession, &Secret::new(
            r#"{"access_token":"valid","refresh_token":"refresh","expires_at":18446744073709551615,"email":"me@example.com"}"#.into()
        )).unwrap();
        secrets
    }

    #[test]
    fn voice_url_is_beside_the_proxy() {
        let account = client("https://abc.supabase.co/", Arc::new(NullSecretStore::new()));
        assert_eq!(
            account.voice_url(),
            "https://abc.supabase.co/functions/v1/proxy/voice"
        );
    }

    #[tokio::test]
    async fn activate_posts_the_rpc_and_parses_the_balance() {
        let (url, server) = server(200, "2000000");
        assert_eq!(
            client(&url, signed_in()).activate().await.unwrap(),
            2_000_000
        );
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /rest/v1/rpc/activate_credits "));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer valid"));
    }

    #[tokio::test]
    async fn activate_rejection_signs_out() {
        let (url, server) = server(401, "{}");
        let secrets = signed_in();
        assert!(matches!(
            client(&url, secrets.clone()).activate().await,
            Err(AccountError::SignedOut)
        ));
        assert!(secrets.get(SecretKey::AccountSession).unwrap().is_none());
        server.join().unwrap();
    }

    #[tokio::test]
    async fn failed_balance_response_is_not_a_zero_balance() {
        let (url, server) = server(503, "[]");
        let secrets = Arc::new(NullSecretStore::new());
        secrets.set(SecretKey::AccountSession, &Secret::new(
            r#"{"access_token":"valid","refresh_token":"refresh","expires_at":18446744073709551615,"email":"me@example.com"}"#.into()
        )).unwrap();
        assert!(client(&url, secrets).balance().await.is_err());
        server.join().unwrap();
    }

    proptest::proptest! {
        #[test]
        fn balance_integer_roundtrip(value in 0_i64..=i64::MAX) {
            let row = serde_json::json!([{ "balance_micros": value }]);
            proptest::prop_assert_eq!(parse_balance(&row.to_string()).unwrap(), value);
        }
    }

    #[tokio::test]
    async fn refresh_failure_forgets_the_session() {
        let (url, server) = server(400, r#"{"msg":"revoked"}"#);
        let secrets = Arc::new(NullSecretStore::new());
        expired(&secrets);
        let account = client(&url, secrets.clone());
        assert!(matches!(
            account.access_token().await,
            Err(AccountError::SignedOut)
        ));
        assert!(secrets.get(SecretKey::AccountSession).unwrap().is_none());
        assert_eq!(account.status().await.email, None);
        assert!(matches!(
            account.access_token().await,
            Err(AccountError::SignedOut)
        ));
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /auth/v1/token?grant_type=refresh_token "));
        assert!(request.contains(r#""refresh_token":"refresh""#));
    }

    #[tokio::test]
    async fn concurrent_clients_refresh_only_once() {
        let (url, server) = server(
            200,
            r#"{"access_token":"fresh","refresh_token":"rotated","expires_in":3600,"user":{"email":"me@example.com"}}"#,
        );
        let secrets = Arc::new(NullSecretStore::new());
        expired(&secrets);
        let first = client(&url, secrets.clone());
        let second = client(&url, secrets.clone());
        let (a, b) = tokio::join!(first.access_token(), second.access_token());
        assert_eq!(a.unwrap().expose(), "fresh");
        assert_eq!(b.unwrap().expose(), "fresh");
        assert!(secrets
            .get(SecretKey::AccountSession)
            .unwrap()
            .unwrap()
            .expose()
            .contains("rotated"));
        server.join().unwrap();
    }

    #[tokio::test]
    async fn refresh_rate_limit_keeps_the_session_for_a_later_attempt() {
        let (url, server) = server(429, "{}");
        let secrets = Arc::new(NullSecretStore::new());
        expired(&secrets);
        let account = client(&url, secrets.clone());
        assert!(matches!(
            account.access_token().await,
            Err(AccountError::RateLimited)
        ));
        assert!(secrets.get(SecretKey::AccountSession).unwrap().is_some());
        server.join().unwrap();
    }
}
