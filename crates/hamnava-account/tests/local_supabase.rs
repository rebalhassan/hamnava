//! Runs against `supabase start` (captcha disabled locally). Ignored by default:
//! `API_URL=... ANON_KEY=... MAILPIT_URL=http://127.0.0.1:54324 cargo test -p hamnava-account -- --ignored`
use std::sync::Arc;

use hamnava_account::{AccountClient, AccountError, Project};
use hamnava_secrets::NullSecretStore;

#[tokio::test]
#[ignore = "needs supabase start with email confirmation enabled"]
async fn password_signup_cannot_skip_email_verification() {
    let url = std::env::var("API_URL").unwrap();
    let anon = std::env::var("ANON_KEY").unwrap();
    let email = format!(
        "unverified-{}@example.com",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let response: serde_json::Value = reqwest::Client::new()
        .post(format!("{url}/auth/v1/signup"))
        .header("apikey", anon)
        .json(&serde_json::json!({ "email": email, "password": "integration-test-password-42" }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        response.get("access_token").is_none(),
        "unverified signup must not receive a session"
    );
    let user = response.get("user").unwrap_or(&response);
    assert!(user
        .get("email_confirmed_at")
        .map_or(true, serde_json::Value::is_null));
}

async fn latest_code(mailpit: &str, email: &str) -> String {
    let list: serde_json::Value = reqwest::get(format!("{mailpit}/api/v1/search?query=to:{email}"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = list["messages"][0]["ID"].as_str().unwrap().to_owned();
    let message: serde_json::Value = reqwest::get(format!("{mailpit}/api/v1/message/{id}"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = message["Text"].as_str().unwrap();
    text.split(|c: char| !c.is_ascii_digit())
        .find(|w| w.len() == 6)
        .unwrap()
        .to_owned()
}

#[tokio::test]
#[ignore = "needs `supabase start`"]
async fn sign_in_use_and_sign_out() {
    let url = std::env::var("API_URL").unwrap();
    let anon = std::env::var("ANON_KEY").unwrap();
    let mailpit = std::env::var("MAILPIT_URL").unwrap();
    let email = format!(
        "it-{}-{}@example.com",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let client = AccountClient::new(
        Project::new(&url, &anon),
        hamnava_net::NetClient::shared().unwrap(),
        Arc::new(NullSecretStore::new()),
    )
    .unwrap();

    client.send_code(&email, "").await.unwrap();
    assert!(matches!(
        client.verify_code(&email, "000000").await,
        Err(AccountError::InvalidCode)
    ));
    let code = latest_code(&mailpit, &email).await;
    assert_eq!(
        client
            .verify_code(&email, &code)
            .await
            .unwrap()
            .email
            .as_deref(),
        Some(email.as_str())
    );
    assert!(!client.access_token().await.unwrap().expose().is_empty());

    assert_eq!(client.balance().await.unwrap(), 0);
    assert_eq!(client.activate().await.unwrap(), 2_000_000);
    assert_eq!(client.activate().await.unwrap(), 2_000_000);
    assert_eq!(client.balance().await.unwrap(), 2_000_000);

    client.sign_out().await.unwrap();
    assert_eq!(client.status().await.email, None);
    assert!(matches!(
        client.access_token().await,
        Err(AccountError::SignedOut)
    ));
}
