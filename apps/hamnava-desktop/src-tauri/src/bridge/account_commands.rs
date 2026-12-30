//! Settings-window commands for the Hamnava account and starter credits.
use std::sync::Arc;

use hamnava_account::{AccountClient, AccountError, Project};
use hamnava_core::CoreCommand;
use tauri::{command, AppHandle, Emitter, Manager, State, Window};

use super::window_guard::{require_window, WindowError};
use crate::state::AppState;

const SETTINGS_ONLY: &[&str] = &["settings"];

/// The account client, absent when this build has no Supabase project.
pub struct Account(Option<Arc<AccountClient>>, tokio::sync::Mutex<()>);

impl Account {
    /// Builds the client from the build-time project, sharing the app's keyring.
    #[must_use]
    pub fn from_build(secrets: Arc<dyn hamnava_secrets::SecretStore>) -> Self {
        let client = Project::from_build().and_then(|project| {
            AccountClient::new(project, hamnava_net::NetClient::shared().ok()?, secrets).ok()
        });
        Self(client.map(Arc::new), tokio::sync::Mutex::new(()))
    }

    /// The shared client, when this build has a Supabase project.
    #[must_use]
    pub fn shared(&self) -> Option<Arc<AccountClient>> {
        self.0.clone()
    }

    fn client(&self) -> Result<&AccountClient, WindowError> {
        self.0.as_deref().ok_or_else(|| {
            WindowError::InvalidInput("Starter credits aren't available in this build.".into())
        })
    }
}

/// What the Account section shows.
#[derive(serde::Serialize)]
pub struct AccountView {
    configured: bool,
    email: Option<String>,
    credits_enabled: bool,
}

fn clean_email(raw: &str) -> Result<String, WindowError> {
    let email = raw.trim().to_lowercase();
    let valid = email.len() <= 254
        && email.split('@').count() == 2
        && email.split('@').all(|part| !part.is_empty())
        && !email.contains(char::is_whitespace)
        && !email.chars().any(char::is_control);
    valid
        .then_some(email)
        .ok_or_else(|| WindowError::InvalidInput("Enter a valid email address.".into()))
}

fn clean_code(raw: &str) -> Result<&str, WindowError> {
    let code = raw.trim();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
        .then_some(code)
        .ok_or_else(|| WindowError::InvalidInput("Enter the 6-digit code from the email.".into()))
}

fn clean_captcha(token: &str) -> Result<&str, WindowError> {
    (!token.is_empty() && token.len() <= 2048 && !token.chars().any(char::is_control))
        .then_some(token)
        .ok_or_else(|| WindowError::InvalidInput("Complete the captcha and try again.".into()))
}

async fn account_view(client: Option<&AccountClient>, enabled: bool) -> AccountView {
    let status = match client {
        Some(client) => client.status().await,
        None => {
            return AccountView {
                configured: false,
                email: None,
                credits_enabled: false,
            }
        }
    };
    AccountView {
        configured: status.configured,
        credits_enabled: enabled && status.email.is_some(),
        email: status.email,
    }
}

// Consumed by Result::map_err at the native command boundary.
#[allow(clippy::needless_pass_by_value)]
fn user_error(err: AccountError) -> WindowError {
    let message = match err {
        AccountError::NotConfigured => "Starter credits aren't available in this build.",
        AccountError::SignedOut => "You're signed out. Sign in again.",
        AccountError::InvalidCode => "That code is wrong or expired.",
        AccountError::RateLimited => "Too many attempts. Wait a few minutes and try again.",
        AccountError::Secrets(_) => "Hamnava couldn't use your system keychain.",
        // Known server codes get fixed copy; the server text itself never reaches the UI.
        AccountError::Rejected(code) if code.contains("not_activated") => {
            "Turn on starter credits again in Settings."
        }
        AccountError::Rejected(code) if code.contains("email_not_verified") => {
            "Confirm your email, then try again."
        }
        AccountError::Rejected(_) | AccountError::Net(_) | AccountError::BadResponse(_) => {
            "Couldn't reach your Hamnava account. Try again."
        }
    };
    WindowError::InvalidInput(message.into())
}

async fn set_credits(app: &AppHandle, state: &AppState, enabled: bool) -> Result<(), WindowError> {
    let speech = app
        .state::<Arc<crate::speech::SpeechController>>()
        .inner()
        .clone();
    crate::speech::update_config(
        hamnava_core::config_path(),
        state.config_write.clone(),
        speech.clone(),
        move |mut config| {
            config.provider.credits_enabled = enabled;
            Ok(config)
        },
    )
    .await
    .map_err(|_| WindowError::InvalidInput("Couldn't save settings.".into()))?;
    speech.set_credits(enabled);
    // Voice settings re-read status; the account view already refreshes itself.
    if let Err(error) = app.emit_to("settings", "credits-changed", enabled) {
        tracing::debug!(%error, "credits-changed not delivered");
    }
    let _ = state.commands.send(CoreCommand::ReloadConfig).await;
    Ok(())
}

fn credits_enabled() -> bool {
    hamnava_core::load_config(&hamnava_core::config_path())
        .is_ok_and(|c| c.provider.credits_enabled)
}

/// The account as Settings shows it; turns credits off if the session is gone.
///
/// # Errors
/// [`WindowError::Forbidden`] outside Settings; settings write failures.
#[command]
pub async fn account_status(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    account: State<'_, Account>,
) -> Result<AccountView, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    let enabled = credits_enabled();
    let view = account_view(account.0.as_deref(), enabled).await;
    if enabled && !view.credits_enabled {
        set_credits(&app, &state, false).await?;
    }
    Ok(view)
}

/// Runs the Cloudflare check in the user's browser and returns its token.
///
/// # Errors
/// Browser, timeout or replaced-attempt failures (curated).
#[command]
pub async fn account_browser_check(
    window: Window,
    check: State<'_, crate::captcha::BrowserCheck>,
    site_key: String,
) -> Result<String, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let browser = |page: &str| open::that_detached(page).map_err(|error| error.to_string());
    let token = check
        .run(&site_key, browser)
        .await
        .map_err(|error| WindowError::InvalidInput(error.to_string()))?;
    let _ = window.set_focus();
    Ok(token)
}

/// Emails a sign-in code.
///
/// # Errors
/// Invalid email, captcha/rate-limit refusals, transport errors (curated).
#[command]
pub async fn account_send_code(
    window: Window,
    account: State<'_, Account>,
    email: String,
    captcha_token: String,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    let email = clean_email(&email)?;
    account
        .client()?
        .send_code(&email, clean_captcha(&captcha_token)?)
        .await
        .map_err(user_error)
}

/// Signs in with the emailed code.
///
/// # Errors
/// Invalid or expired code, rate limits, keyring errors (curated).
#[command]
pub async fn account_verify_code(
    window: Window,
    account: State<'_, Account>,
    email: String,
    code: String,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    let email = clean_email(&email)?;
    account
        .client()?
        .verify_code(&email, clean_code(&code)?)
        .await
        .map(drop)
        .map_err(user_error)
}

/// Turns credits off, then signs out.
///
/// # Errors
/// Settings or keyring write failures.
#[command]
pub async fn account_sign_out(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    account: State<'_, Account>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    // Off first, so no request can leave between sign-out and the config write.
    set_credits(&app, &state, false).await?;
    account.client()?.sign_out().await.map_err(user_error)
}

/// Activates the account's starter credits and turns them on; returns the balance.
///
/// # Errors
/// Signed out or server refusals (curated).
#[command]
pub async fn credits_enable(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    account: State<'_, Account>,
) -> Result<i64, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    let balance = account.client()?.activate().await.map_err(user_error)?;
    set_credits(&app, &state, true).await?;
    Ok(balance)
}

/// Turns credits off; the account stays signed in.
///
/// # Errors
/// Settings write failures.
#[command]
pub async fn credits_disable(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    account: State<'_, Account>,
) -> Result<(), WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    set_credits(&app, &state, false).await
}

/// The remaining balance in micro-USD.
///
/// # Errors
/// Signed out or transport errors (curated).
#[command]
pub async fn credits_balance(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    account: State<'_, Account>,
) -> Result<i64, WindowError> {
    require_window(&window, SETTINGS_ONLY)?;
    let _operation = account.1.lock().await;
    let result = account.client()?.balance().await;
    if matches!(result, Err(AccountError::SignedOut)) && credits_enabled() {
        set_credits(&app, &state, false).await?;
    }
    result.map_err(user_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_and_codes_are_checked_before_any_network_call() {
        assert_eq!(clean_email("  Me@Example.com ").unwrap(), "me@example.com");
        assert!(clean_email("not-an-email").is_err());
        assert!(clean_email(&format!("{}@x.io", "a".repeat(260))).is_err());
        assert!(clean_code("123456").is_ok());
        assert!(clean_code("12345").is_err());
        assert!(clean_code("12345a").is_err());
    }

    #[test]
    fn captcha_is_bounded_before_network_calls() {
        assert!(clean_captcha("").is_err());
        assert!(clean_captcha(&"x".repeat(2049)).is_err());
        assert!(clean_captcha("one-time-token").is_ok());
    }

    #[tokio::test]
    async fn status_turns_credits_off_when_signed_out_or_not_configured() {
        let unconfigured = account_view(None, true).await;
        assert!(!unconfigured.configured);
        assert!(!unconfigured.credits_enabled);
        let secrets = Arc::new(hamnava_secrets::NullSecretStore::new());
        let client = AccountClient::new(
            Project::new("http://127.0.0.1:54321", "anon"),
            hamnava_net::NetClient::shared().unwrap(),
            secrets,
        )
        .unwrap();
        let signed_out = account_view(Some(&client), true).await;
        assert!(signed_out.configured);
        assert_eq!(signed_out.email, None);
        assert!(!signed_out.credits_enabled);
    }

    #[test]
    fn account_errors_never_leak_server_text() {
        let message = |e| match user_error(e) {
            WindowError::InvalidInput(m) => m,
            _ => String::new(),
        };
        assert_eq!(
            message(AccountError::InvalidCode),
            "That code is wrong or expired."
        );
        assert_eq!(
            message(AccountError::Rejected("raw <server> text".into())),
            "Couldn't reach your Hamnava account. Try again."
        );
        assert_eq!(
            message(AccountError::Rejected("not_activated".into())),
            "Turn on starter credits again in Settings."
        );
        assert_eq!(
            message(AccountError::Rejected("email_not_verified".into())),
            "Confirm your email, then try again."
        );
    }
}
