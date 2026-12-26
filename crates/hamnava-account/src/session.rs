//! The keyring-held session and the auth server's token response.
use serde::{Deserialize, Serialize};

/// Tokens kept in the keyring. No `Debug`: tokens must never reach logs.
#[derive(Serialize, Deserialize)]
pub struct StoredSession {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    /// Unix seconds.
    pub(crate) expires_at: u64,
    pub(crate) email: String,
}

impl StoredSession {
    /// Refresh one minute early so a request never leaves with a dying token.
    pub(crate) const fn needs_refresh(&self, now: u64) -> bool {
        now.saturating_add(60) >= self.expires_at
    }
}

#[derive(Deserialize)]
pub struct AuthResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    user: AuthUser,
}

#[derive(Deserialize)]
struct AuthUser {
    email: Option<String>,
}

impl AuthResponse {
    pub(crate) fn into_session(self, now: u64, fallback_email: &str) -> StoredSession {
        StoredSession {
            access_token: self.access_token,
            refresh_token: self.refresh_token,
            expires_at: now.saturating_add(self.expires_in),
            email: self.user.email.unwrap_or_else(|| fallback_email.to_owned()),
        }
    }
}

/// Pulls the human message out of a Supabase error body.
pub fn error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            ["msg", "message", "error_description"]
                .iter()
                .find_map(|k| v.get(*k)?.as_str().map(str::to_owned))
        })
        .unwrap_or_else(|| "unexpected server response".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(expires_at: u64) -> StoredSession {
        StoredSession {
            access_token: "a".into(),
            refresh_token: "r".into(),
            expires_at,
            email: "me@example.com".into(),
        }
    }

    #[test]
    fn refreshes_a_minute_before_expiry() {
        assert!(!session(1_000).needs_refresh(939));
        assert!(session(1_000).needs_refresh(940));
        assert!(session(1_000).needs_refresh(5_000));
    }

    #[test]
    fn auth_response_becomes_a_session_with_absolute_expiry() {
        let json =
            r#"{"access_token":"a","refresh_token":"r","expires_in":3600,"user":{"email":null}}"#;
        let auth: AuthResponse = serde_json::from_str(json).unwrap();
        let s = auth.into_session(100, "typed@example.com");
        assert_eq!(s.expires_at, 3_700);
        assert_eq!(s.email, "typed@example.com");
    }

    #[test]
    fn server_error_message_is_extracted() {
        assert_eq!(
            error_message(r#"{"msg":"Token has expired"}"#),
            "Token has expired"
        );
        assert_eq!(error_message(r#"{"message":"nope"}"#), "nope");
        assert_eq!(error_message("<html>"), "unexpected server response");
    }
}
