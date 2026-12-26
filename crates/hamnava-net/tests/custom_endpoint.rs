use hamnava_net::{AllowedHost, NetPolicy};

#[test]
fn custom_policy_is_destination_scoped() {
    let policy =
        NetPolicy::custom_endpoint("https://generativelanguage.googleapis.com/v1beta/interactions")
            .unwrap();
    assert!(AllowedHost::parse(
        "https://generativelanguage.googleapis.com/v1beta/interactions",
        &policy
    )
    .is_ok());
    assert!(AllowedHost::parse("https://api.anthropic.com/v1/messages", &policy).is_err());
    assert!(
        AllowedHost::parse("https://generativelanguage.googleapis.com:8443/", &policy).is_err()
    );
}

#[test]
fn custom_policy_rejects_unsafe_destinations() {
    for endpoint in [
        "http://example.com/",
        "ftp://localhost/",
        "https://user:secret@example.com/",
        "https://10.0.0.1/",
        "https://169.254.169.254/",
        "https://0.0.0.0/",
        "https://100.64.0.1/",
        "https://224.0.0.1/",
        "https://[fd00::1]/",
        "https://[::ffff:10.0.0.1]/",
        "https://example.com/?key=secret",
        "https://example.com/#secret",
        "https://example.com/{{model}}",
    ] {
        assert!(
            NetPolicy::custom_endpoint(endpoint).is_err(),
            "accepted {endpoint}"
        );
    }
}

#[test]
fn custom_policy_allows_explicit_loopback_but_not_other_origins() {
    for endpoint in [
        "http://127.0.0.1:9876/infer",
        "http://localhost:9876/infer",
        "http://[::1]:9876/infer",
    ] {
        let policy = NetPolicy::custom_endpoint(endpoint).unwrap();
        assert!(
            AllowedHost::parse(endpoint, &policy).is_ok(),
            "rejected {endpoint}"
        );
        assert!(AllowedHost::parse("http://127.0.0.1:9877/infer", &policy).is_err());
    }
}
