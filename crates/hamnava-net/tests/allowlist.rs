//! Black-box allowlist tests against `hamnava-net`'s public API only —
//! no access to private policy internals. §11: "Assert `AllowedHost::parse`
//! rejects private ranges, plain HTTP, and embedded credentials."

use hamnava_net::{AllowedHost, NetError, NetPolicy};

#[test]
fn elevenlabs_policy_is_https_fixed_origin_only_and_does_not_change_llm_policy() {
    let policy = NetPolicy::elevenlabs();
    assert!(AllowedHost::parse("https://api.elevenlabs.io/v2/voices", &policy).is_ok());
    assert!(AllowedHost::parse(
        "https://api.elevenlabs.io:443/v1/text-to-speech/voice_1/stream",
        &policy
    )
    .is_ok());
    for raw in [
        "http://api.elevenlabs.io/v2/voices",
        "http://api.elevenlabs.io:443/v2/voices",
        "https://api.elevenlabs.io:444/v2/voices",
        "https://api.us.elevenlabs.io/v2/voices",
        "https://api.elevenlabs.io.evil.test/v2/voices",
        "https://secret@api.elevenlabs.io/v2/voices",
        "https://api.anthropic.com/v1/messages",
        "http://127.0.0.1:11434/api/chat",
        "https://example.com/preview.mp3",
    ] {
        assert!(
            AllowedHost::parse(raw, &policy).is_err(),
            "unexpectedly admitted {raw}"
        );
    }
    let llm_policy = NetPolicy::new(None).unwrap();
    assert!(AllowedHost::parse("https://api.elevenlabs.io/v2/voices", &llm_policy).is_err());
    assert!(AllowedHost::parse("https://api.anthropic.com/v1/messages", &llm_policy).is_ok());
}

#[test]
fn rejects_private_range_base_url_at_policy_construction() {
    let err = NetPolicy::new(Some("https://192.168.1.50:8080")).unwrap_err();
    assert!(matches!(err, NetError::Denied(_)));
}

#[test]
fn rejects_plain_http_against_a_public_host() {
    let policy = NetPolicy::new(None).expect("default policy is valid");
    let err = AllowedHost::parse("http://api.anthropic.com/v1/messages", &policy).unwrap_err();
    assert!(matches!(err, NetError::Denied(_)));
}

#[test]
fn rejects_embedded_credentials_even_against_an_allowlisted_host() {
    let policy = NetPolicy::new(None).expect("default policy is valid");
    let err = AllowedHost::parse("https://key:secret@api.anthropic.com/v1/messages", &policy)
        .unwrap_err();
    assert!(matches!(err, NetError::Denied(_)));
}

#[test]
fn rejects_a_host_outside_the_default_allowlist() {
    let policy = NetPolicy::new(None).expect("default policy is valid");
    let err = AllowedHost::parse("https://not-allowlisted.example.com/", &policy).unwrap_err();
    assert!(matches!(err, NetError::Denied(_)));
}

#[test]
fn accepts_the_configured_openai_compat_entry_and_nothing_else() {
    let policy = NetPolicy::new(Some("https://my-llm-proxy.example.com"))
        .expect("a valid public https base_url is accepted");
    assert!(
        AllowedHost::parse("https://my-llm-proxy.example.com/chat/completions", &policy).is_ok()
    );
    assert!(AllowedHost::parse("https://a-different-host.example.com/", &policy).is_err());
}

#[test]
fn rejects_a_non_http_scheme() {
    let policy = NetPolicy::new(None).expect("default policy is valid");
    let err = AllowedHost::parse("file:///etc/passwd", &policy).unwrap_err();
    assert!(matches!(err, NetError::Denied(_)));
}
