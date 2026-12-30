use super::*;
use proptest::prelude::*;

#[test]
fn a_url_in_prose_followed_by_a_full_stop_is_known_without_the_stop() {
    let mut known = KnownUrls::default();
    known.learn_text("See https://a.example/page. Then continue.");
    assert!(known.is_known("https://a.example/page"));
}

#[test]
fn trailing_punctuation_is_trimmed_when_extracting() {
    for tail in [".", ",", ";", ":", "!", "?", ")", "]", "}", "'", "\""] {
        let mut known = KnownUrls::default();
        known.learn_text(&format!("look at https://b.example/x{tail} ok"));
        assert!(known.is_known("https://b.example/x"), "tail {tail:?}");
    }
}

#[test]
fn every_url_in_a_text_is_learned() {
    let mut known = KnownUrls::default();
    known.learn_text("a http://one.example/a and (https://two.example/b?q=1) done");
    assert!(known.is_known("http://one.example/a"));
    assert!(known.is_known("https://two.example/b?q=1"));
}

#[test]
fn a_differing_query_string_is_not_known() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x?id=1");
    assert!(!known.is_known("https://a.example/x?id=2"));
    assert!(!known.is_known("https://a.example/x"));
}

#[test]
fn a_known_url_without_a_query_does_not_make_one_with_a_secret_known() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x");
    assert!(!known.is_known("https://a.example/x?d=secret"));
}

#[test]
fn a_differing_path_is_not_known() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x");
    assert!(!known.is_known("https://a.example/y"));
    assert!(!known.is_known("https://a.example/X"));
    assert!(!known.is_known("https://a.example/x/"));
}

#[test]
fn a_differing_fragment_is_known() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x#top");
    assert!(known.is_known("https://a.example/x#bottom"));
    assert!(known.is_known("https://a.example/x"));
}

#[test]
fn scheme_and_host_case_do_not_matter() {
    let mut known = KnownUrls::default();
    known.learn("HTTPS://A.Example/Path");
    assert!(known.is_known("https://a.example/Path"));
    assert!(known.is_known("https://A.EXAMPLE/Path"));
}

#[test]
fn a_default_port_is_dropped_but_another_port_is_not() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example:443/x");
    assert!(known.is_known("https://a.example/x"));
    known.learn("http://b.example/x");
    assert!(known.is_known("http://b.example:80/x"));
    assert!(!known.is_known("http://b.example:8080/x"));
}

#[test]
fn a_different_scheme_is_not_known() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x");
    assert!(!known.is_known("http://a.example/x"));
}

#[test]
fn a_url_that_fails_to_parse_is_never_known() {
    let mut known = KnownUrls::default();
    known.learn("not a url");
    known.learn("http://");
    assert!(!known.is_known("not a url"));
    assert!(!known.is_known("http://"));
    assert!(!known.is_known(""));
}

#[test]
fn text_without_urls_learns_nothing() {
    let mut known = KnownUrls::default();
    known.learn_text("no links here, only example.com and ftp://x.example/y");
    assert!(!known.is_known("https://example.com"));
    assert!(!known.is_known("ftp://x.example/y"));
}

#[test]
fn a_clone_keeps_what_was_learned() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x");
    let copy = known.clone();
    assert!(copy.is_known("https://a.example/x"));
}

#[test]
fn the_oldest_urls_are_dropped_past_the_capacity() {
    let mut known = KnownUrls::default();
    for i in 0..=MAX_KNOWN {
        known.learn(&format!("https://a.example/{i}"));
    }
    assert!(!known.is_known("https://a.example/0"));
    assert!(known.is_known("https://a.example/1"));
    assert!(known.is_known(&format!("https://a.example/{MAX_KNOWN}")));
}

proptest! {
    #[test]
    fn any_url_not_learned_is_never_known(
        learned in proptest::collection::vec("[a-z]{1,8}", 0..10),
        probe in "[a-z]{1,8}",
        query in proptest::option::of("[a-z0-9=&]{1,12}"),
    ) {
        let mut known = KnownUrls::default();
        for host in &learned {
            known.learn(&format!("https://{host}.example/p"));
        }
        let url = query.as_ref().map_or_else(
            || format!("https://{probe}.example/other"),
            |q| format!("https://{probe}.example/other?{q}"),
        );
        prop_assert!(!known.is_known(&url));
    }
}

#[test]
fn named_in_vouches_only_for_addresses_that_are_both_known_and_named() {
    let mut known = KnownUrls::default();
    known.learn("https://a.example/x");
    known.learn("https://a.example/unnamed");
    let named = known.named_in("Read https://a.example/x, then https://a.example/x?d=secret.");
    assert!(named.is_known("https://a.example/x"));
    assert!(!named.is_known("https://a.example/x?d=secret"));
    assert!(!named.is_known("https://a.example/unnamed"));
}
