//! Reads real apps. Ignored, because they need a Mac with both permissions.
use std::collections::HashSet;

use hamnava_platform::{
    ActOutcome, ControlNode, ControlRole, ControlSource, ControlTarget, ControlVerb, WindowControls,
};

use super::MacControls;
use crate::geometry::{displays, rect_to_bounds};
use crate::live::{wait, Form, TextEdit};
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
    let in_menus =
        |node: &ControlNode| matches!(node.role, ControlRole::MenuBar | ControlRole::MenuItem);
    let keys = |read: &WindowControls, menus: bool| -> HashSet<_> {
        let nodes = read.nodes.iter().filter(|node| in_menus(node) == menus);
        nodes.map(|node| node.key.clone()).collect()
    };
    let (window, menus) = (keys(&first, false), keys(&first, true));
    assert_eq!(
        window.len() + menus.len(),
        first.nodes.len(),
        "no key twice"
    );
    assert!(!window.is_empty() && window == keys(&second, false));
    // A slow moment can cost a read its menu entries, and it then says so.
    if first.truncated || second.truncated {
        println!("menus not compared: a read was not complete");
    } else {
        assert!(menus == keys(&second, true), "other keys in the menus");
    }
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

#[tokio::test]
#[ignore = "live: needs Chrome in front with the test page of the guide"]
async fn live_leaves_fields_of_a_page_to_typing() {
    let window = on_screen().unwrap().into_iter().next();
    let window = window.filter(|window| window.app == "Google Chrome");
    let id = window.expect("Chrome is not in front").id();
    let controls = MacControls::new();
    let read = controls.read(&id).await.unwrap();
    report("Chrome", &read);
    // The names that the test page gives its two fields.
    for name in ["plain test field", "editable test part"] {
        let node = read
            .nodes
            .iter()
            .find(|node| node.name == name && node.verbs.contains(&ControlVerb::Fill));
        let node = node.expect("a field of the test page was not read");
        let target = ControlTarget {
            window_id: id.clone(),
            key: node.key.clone(),
            role: node.role,
            name: node.name.clone(),
        };
        let filled = controls.act(&target, ControlVerb::Fill, Some("x")).await;
        println!("{name}: {filled:?}");
        assert_eq!(filled.unwrap(), ActOutcome::Unsupported);
    }
}

/// The first control that `is_it` finds. As the core does, it reads once more when
/// the first read was not complete.
async fn target(
    controls: &MacControls,
    window_id: &str,
    is_it: impl Fn(&ControlNode) -> bool,
) -> ControlTarget {
    for _ in 0..2 {
        let read = controls.read(window_id).await.unwrap();
        if let Some(node) = read.nodes.iter().find(|node| is_it(node)) {
            return ControlTarget {
                window_id: window_id.to_owned(),
                key: node.key.clone(),
                role: node.role,
                name: node.name.clone(),
            };
        }
        report("the control to use is not in", &read);
        let entries = read.nodes.iter().filter(|node| node.name.contains(" > "));
        println!("menu entries in it: {}", entries.count());
        if !read.truncated {
            break;
        }
    }
    panic!("the control to use was not read");
}

/// Does `verb` to a control, and says how it ended.
async fn act_on(
    controls: &MacControls,
    target: &ControlTarget,
    verb: ControlVerb,
    text: Option<&str>,
) -> ActOutcome {
    let started = std::time::Instant::now();
    let outcome = controls.act(target, verb, text).await.unwrap();
    let ms = started.elapsed().as_millis();
    println!("{:?} {verb:?}: {outcome:?} in {ms} ms", target.role);
    outcome
}

/// Both of these, one after the other.
async fn act(
    controls: &MacControls,
    window_id: &str,
    is_it: impl Fn(&ControlNode) -> bool,
    verb: ControlVerb,
    text: Option<&str>,
) -> ActOutcome {
    let target = target(controls, window_id, is_it).await;
    act_on(controls, &target, verb, text).await
}

fn can(role: ControlRole, verb: ControlVerb) -> impl Fn(&ControlNode) -> bool {
    move |node| node.role == role && node.verbs.contains(&verb)
}

fn named(role: ControlRole, name: &'static str) -> impl Fn(&ControlNode) -> bool {
    move |node| node.role == role && node.name == name
}

#[tokio::test]
#[ignore = "live: opens a TextEdit window of its own"]
async fn live_ci_fills_textedit() {
    let window = TextEdit::open();
    let controls = MacControls::new();
    let field = can(ControlRole::Edit, ControlVerb::Fill);
    let text = "hello\nsecond line";
    let filled = act(
        &controls,
        &window.id(),
        &field,
        ControlVerb::Fill,
        Some(text),
    )
    .await;
    assert_eq!(filled, ActOutcome::Confirmed);
    let read = controls.read(&window.id()).await.unwrap();
    let value = read.nodes.iter().find(|node| field(node)).unwrap();
    assert!(value.value.as_deref() == Some(text), "another text");
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_uses_every_kind_of_control() {
    let form = Form::open();
    let (controls, id) = (MacControls::new(), form.id());
    for _ in 0..2 {
        let is_box = named(ControlRole::CheckBox, "Box");
        let toggled = act(&controls, &id, is_box, ControlVerb::Toggle, None).await;
        assert_eq!(toggled, ActOutcome::Confirmed);
    }
    let two = named(ControlRole::Radio, "Two");
    let chosen = act(&controls, &id, two, ControlVerb::Select, None).await;
    assert_eq!(chosen, ActOutcome::Confirmed);
    let field = can(ControlRole::Edit, ControlVerb::Fill);
    let filled = act(&controls, &id, &field, ControlVerb::Fill, Some("new")).await;
    assert_eq!(filled, ActOutcome::Confirmed);
    let focused = act(&controls, &id, &field, ControlVerb::Focus, None).await;
    assert_eq!(focused, ActOutcome::Confirmed);
    // Last, because its open menu keeps the window busy.
    let list = can(ControlRole::ComboBox, ControlVerb::Expand);
    let opened = act(&controls, &id, list, ControlVerb::Expand, None).await;
    assert_ne!(opened, ActOutcome::Unsupported);
    let read = controls.read(&id).await.unwrap();
    report("with an open menu", &read);
    assert!(read.nodes.iter().any(|node| node.role == ControlRole::Menu));
    let second = named(ControlRole::MenuItem, "Second");
    let picked = act(&controls, &id, second, ControlVerb::Press, None).await;
    assert_eq!(picked, ActOutcome::Sent);
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_selecting_a_row_lets_go_of_the_other() {
    let form = Form::open();
    let (controls, id) = (MacControls::new(), form.id());
    for name in ["Alpha", "Beta"] {
        let row = named(ControlRole::ListItem, name);
        let selected = act(&controls, &id, row, ControlVerb::Select, None).await;
        assert_eq!(selected, ActOutcome::Confirmed, "{name}");
    }
    let read = controls.read(&id).await.unwrap();
    let state = |name| {
        let is_it = named(ControlRole::ListItem, name);
        read.nodes.iter().find(|node| is_it(node)).unwrap().checked
    };
    assert_eq!((state("Alpha"), state("Beta")), (Some(false), Some(true)));
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_an_app_notices_a_direct_fill() {
    let form = Form::open();
    let (controls, id) = (MacControls::new(), form.id());
    let field = can(ControlRole::Edit, ControlVerb::Fill);
    let filled = act(&controls, &id, field, ControlVerb::Fill, Some("new")).await;
    assert_eq!(filled, ActOutcome::Confirmed);
    // The field's own handler counts in the window's title.
    let noticed = wait(|| {
        let windows = form.windows();
        let mut titles = windows.iter().map(|window| &window.title);
        titles
            .any(|title| title.contains("changed 1"))
            .then_some(())
    });
    assert!(noticed.is_some(), "the app was not told of the new text");
}

#[tokio::test]
#[ignore = "live: opens a TextEdit window of its own; macOS in English"]
async fn live_ci_presses_a_closed_menu_entry() {
    let window = TextEdit::open();
    let entry = named(ControlRole::MenuItem, "Window > Minimize");
    let controls = MacControls::new();
    let entry = target(&controls, &window.id(), entry).await;
    // The entry works on the app's front window, which has to be the test's own.
    let front = on_screen().unwrap().into_iter().next();
    let front = front.map(|front| front.id());
    assert!(front == Some(window.id()), "another window is in front");
    let pressed = act_on(&controls, &entry, ControlVerb::Press, None).await;
    assert_eq!(pressed, ActOutcome::Sent);
    assert!(wait(|| window.frame().is_none().then_some(())).is_some());
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_a_press_that_opens_an_alert_is_sent_once() {
    let form = Form::open();
    let ask = named(ControlRole::Button, "Ask");
    let controls = MacControls::new();
    let pressed = act(&controls, &form.id(), ask, ControlVerb::Press, None).await;
    assert_eq!(pressed, ActOutcome::Sent);
    let windows = wait(|| Some(form.windows()).filter(|windows| windows.len() > 1));
    assert!(windows.is_some(), "no alert opened");
    // The button counts its presses in the title of its window.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let counts = |ending: &str| form.windows().iter().any(|w| w.title.ends_with(ending));
    assert!(counts("asked 1") && !counts("asked 2"));
}

#[tokio::test]
#[ignore = "live: opens three windows of its own, one over the other"]
async fn live_ci_a_covered_point_does_not_take_the_click() {
    let form = Form::open_at(200, 200, false, 0);
    let (controls, id) = (MacControls::new(), form.id());
    let look = |what: &'static str, x: f64, y: f64| {
        let (controls, id) = (&controls, &id);
        let pixel = rect_to_bounds(&displays().unwrap(), x, y, 1.0, 1.0).unwrap();
        async move {
            let started = std::time::Instant::now();
            let takes = controls.takes_click(id, pixel.x, pixel.y).await;
            println!("{what}: {takes:?} in {} ms", started.elapsed().as_millis());
            takes.unwrap()
        }
    };
    assert!(look("open", 300.0, 300.0).await);
    assert!(!look("beside it", 20.0, 300.0).await);
    {
        let _overlay = Form::open_at(200, 200, true, 25);
        assert!(look("under a click-through window", 300.0, 300.0).await);
    }
    {
        let _cover = Form::open_at(200, 200, false, 25);
        assert!(!look("under an ordinary window", 300.0, 300.0).await);
    }
    drop(form);
    let gone = wait(|| {
        let windows = on_screen().ok()?;
        let there = windows
            .iter()
            .any(|window| format!("{}:{}", window.pid, window.number) == id);
        (!there).then_some(())
    });
    assert!(gone.is_some());
    assert!(controls.takes_click(&id, 300, 300).await.is_err());
    assert!(controls.takes_click("odd", 300, 300).await.is_err());
}
