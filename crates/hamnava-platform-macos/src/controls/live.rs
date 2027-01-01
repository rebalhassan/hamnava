//! Reads real apps. Ignored, because they need a Mac with both permissions.
use std::collections::HashSet;

use hamnava_platform::{ControlRole, ControlSource, ControlVerb, WindowControls};

use super::MacControls;
use crate::live::TextEdit;
use crate::windows_list::on_screen;

fn report(what: &str, read: &WindowControls) {
    println!(
        "{what}: {} controls in {} ms, truncated: {}",
        read.nodes.len(),
        read.read_ms,
        read.truncated
    );
}

#[tokio::test]
#[ignore = "live: opens a TextEdit window of its own"]
async fn live_ci_reads_textedit() {
    let window = TextEdit::open();
    let read = MacControls::new().read(&window.id()).await.unwrap();
    report("TextEdit", &read);
    assert!(read
        .nodes
        .iter()
        .any(|node| node.role == ControlRole::Edit && node.verbs.contains(&ControlVerb::Fill)));
    // By place, so that it holds in any language: an entry has its menu's path.
    assert!(read
        .nodes
        .iter()
        .any(|node| node.role == ControlRole::MenuItem && node.name.contains(" > ")));
    assert!(read.nodes.iter().all(|node| node.role != ControlRole::Menu));
}

#[tokio::test]
#[ignore = "live: opens a TextEdit window of its own"]
async fn live_ci_reads_the_same_keys_twice() {
    let window = TextEdit::open();
    let controls = MacControls::new();
    // The first read may still see the window settle.
    controls.read(&window.id()).await.unwrap();
    let first = controls.read(&window.id()).await.unwrap();
    let second = controls.read(&window.id()).await.unwrap();
    report("first", &first);
    report("second", &second);
    let keys = |read: &WindowControls| -> HashSet<_> {
        read.nodes.iter().map(|node| node.key.clone()).collect()
    };
    let (before, after) = (keys(&first), keys(&second));
    println!("kept: {}", before.intersection(&after).count());
    assert_eq!(before.len(), first.nodes.len(), "no key twice");
    assert!(before == after, "the same controls have the same keys");
}

#[tokio::test]
#[ignore = "live: needs Chrome, just started, with a web page in front"]
async fn live_wakes_chrome() {
    let window = on_screen()
        .unwrap()
        .into_iter()
        .find(|window| window.app == "Google Chrome")
        .expect("Chrome has no window on the screen");
    let id = format!("{}:{}", window.pid, window.number);
    let controls = MacControls::new();
    let first = controls.read(&id).await.unwrap();
    report("first", &first);
    let page = first
        .nodes
        .iter()
        .position(|node| node.role == ControlRole::Document);
    assert!(page.is_some(), "no page");
    assert!(first.nodes.iter().any(|node| node.parent == page));
    let second = controls.read(&id).await.unwrap();
    report("second", &second);
    assert!(second.read_ms < 400, "{} ms", second.read_ms);
}
