//! Reads real apps. Ignored, because they need a Mac with both permissions.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use hamnava_platform::worker::Caller;
use hamnava_platform::{
    ActOutcome, ControlNode, ControlRole, ControlSource, ControlTarget, ControlVerb,
    InputSafetySnapshot, InputSensitivity, WindowControls, WindowManager,
};

use super::act::measure_fill;
use super::read::Session;
use super::MacControls;
use crate::geometry::{displays, rect_to_bounds};
use crate::live::{wait, Chrome, Form, TextEdit};
use crate::windows_list::{on_screen, MacWindowManager, Window};

fn report(what: &str, read: &WindowControls) {
    println!(
        "{what}: {} controls in {} ms, truncated: {}, menus cut: {}",
        read.nodes.len(),
        read.read_ms,
        read.truncated,
        read.menus_cut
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
    if first.menus_cut || second.menus_cut {
        println!("menus not compared: a read was not complete");
    } else {
        assert!(menus == keys(&second, true), "other keys in the menus");
    }
}

/// Brings a window to the front, and checks that the look before every step names
/// it, whatever has the keyboard there.
async fn in_front(what: &str, window: &Window) -> InputSafetySnapshot {
    let id = window.id();
    MacWindowManager.focus(&id).await.unwrap();
    let seen = crate::input_safety::snapshot().await.unwrap();
    println!(
        "{what}: {:?}, a field: {}",
        seen.sensitivity,
        !seen.focus_id.is_empty()
    );
    assert!(seen.window_id == Some(id), "another window or none");
    let app = seen
        .foreground
        .as_ref()
        .and_then(|front| front.app_id.as_ref());
    assert!(app == Some(&window.app), "another app or none");
    seen
}

#[tokio::test]
#[ignore = "live: opens a window of its own; needs Accessibility"]
async fn live_ci_a_window_without_a_focused_control_is_found_and_read() {
    let form = Form::open_bare();
    let seen = in_front("bare window", &form.window).await;
    assert_ne!(seen.sensitivity, InputSensitivity::NonPassword);
    let read = MacControls::new().read(&form.id()).await.unwrap();
    report("bare window", &read);
}

#[tokio::test]
#[ignore = "live: opens Chrome with a profile of its own, if it is installed"]
async fn live_ci_chrome_is_found_before_it_is_woken() {
    let Some(chrome) = Chrome::open() else {
        println!("Chrome is not installed: nothing was checked");
        return;
    };
    let window = chrome.window().expect("Chrome opened no window");
    chrome.report("as soon as a window is there");
    let id = Some(window.id());
    let mut fronts = vec![focus_chrome(&chrome, "at once").await];
    tokio::time::sleep(Duration::from_secs(4)).await;
    chrome.report("four seconds later");
    fronts.push(focus_chrome(&chrome, "later").await);
    let form = Form::open();
    chrome.report("with another program in front");
    println!(
        "the other program: {:?}",
        MacWindowManager.focus(&form.id()).await
    );
    fronts.push(focus_chrome(&chrome, "from another program").await);
    if fronts.contains(&None) {
        chrome.ask_for_front(window.number);
        tokio::time::sleep(Duration::from_secs(1)).await;
        chrome.report("after each request on its own");
    }
    let window = chrome.window().expect("Chrome closed its window");
    let controls = MacControls::new();
    let mut pages = Vec::new();
    for what in ["first read", "second read", "third read"] {
        match controls.read(&window.id()).await {
            Ok(read) => {
                report(what, &read);
                let count = |role| read.nodes.iter().filter(|node| node.role == role).count();
                let (page, buttons) = (count(ControlRole::Document), count(ControlRole::Button));
                println!("{what}: {page} pages, {buttons} buttons");
                pages.push(page);
            }
            Err(error) => println!("{what}: {error}"),
        }
    }
    fronts.push(focus_chrome(&chrome, "after the reads").await);
    assert!(
        fronts.iter().all(|front| *front == id),
        "Chrome was not found in front"
    );
    assert!(pages.len() == 3 && pages.iter().all(|page| *page > 0));
}

/// Brings Chrome's window to the front and prints how that went and what the look
/// before every step says then. Gives the window that it names.
async fn focus_chrome(chrome: &Chrome, what: &str) -> Option<String> {
    let id = chrome.window()?.id();
    let started = Instant::now();
    let focused = MacWindowManager.focus(&id).await;
    println!(
        "focus {what}: {focused:?} in {} ms",
        started.elapsed().as_millis()
    );
    println!(
        "foreground: it is this window: {:?}",
        MacWindowManager
            .foreground()
            .await
            .map(|front| front.map(|front| front == id))
    );
    let seen = crate::input_safety::snapshot().await.unwrap();
    println!(
        "inspect: {:?}, a field: {}, this window: {}, Hamnava: {}",
        seen.sensitivity,
        !seen.focus_id.is_empty(),
        seen.window_id.as_ref() == Some(&id),
        seen.own_window_focused
    );
    if focused.is_err() {
        chrome.report(what);
    }
    focused.ok().and(seen.window_id)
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
        let target = target_of(&id, node);
        let filled = controls.act(&target, ControlVerb::Fill, Some("x")).await;
        println!("{name}: {filled:?}");
        assert_eq!(filled.unwrap(), ActOutcome::Unsupported);
    }
}

fn target_of(window_id: &str, node: &ControlNode) -> ControlTarget {
    ControlTarget {
        window_id: window_id.to_owned(),
        key: node.key.clone(),
        role: node.role,
        name: node.name.clone(),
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
            return target_of(window_id, node);
        }
        report("the control to use is not in", &read);
        let entries = read.nodes.iter().filter(|node| node.name.contains(" > "));
        println!("menu entries in it: {}", entries.count());
        if !(read.truncated || read.menus_cut) {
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

/// Fills the field with this value in a new window, and says whether its app noticed:
/// whether each of `counts` went up within a second.
fn notices(value: &str, counts: &[&str], typed: bool) -> bool {
    let form = Form::open_more();
    let mut session = Session::default();
    let read = session.read(&form.id(), &Caller::default()).unwrap();
    let is_it = |node: &&ControlNode| {
        node.role == ControlRole::Edit && node.value.as_deref() == Some(value)
    };
    let node = read.nodes.iter().find(is_it).expect("the field is missing");
    let outcome = measure_fill(&session, &target_of(&form.id(), node), "new", typed);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let counted: Vec<_> = counts.iter().map(|what| (what, form.count(what))).collect();
    println!("{value}, typed over: {typed}: {outcome:?}, noticed: {counted:?}");
    matches!(outcome, Ok(ActOutcome::Sent)) && counted.iter().all(|(_, times)| *times > 0)
}

/// Says for a text field and a text view which way of filling the app notices: by
/// the handler that apps use, and by a bound value.
#[test]
#[ignore = "live: opens windows of its own"]
fn live_ci_an_app_notices_a_fill() {
    let fields: [(&str, &[&str]); 2] = [("bound", &["changed", "bound"]), ("page", &["viewed"])];
    let noticed = fields.map(|(value, counts)| {
        let direct = notices(value, counts, false);
        let typed = notices(value, counts, true);
        println!("{value}: a new value is noticed: {direct}, text typed over: {typed}");
        typed
    });
    assert_eq!(noticed, [true, true], "set APPS_NOTICE to false");
}

/// The button "Delete" in the row with this name.
fn delete_in(window_id: &str, read: &WindowControls, row: &str) -> ControlTarget {
    let in_row = |node: &ControlNode| {
        let mut above = node.parent;
        while let Some(parent) = above.and_then(|at| read.nodes.get(at)) {
            if parent.role == ControlRole::ListItem {
                return parent.name == row;
            }
            above = parent.parent;
        }
        false
    };
    let mut nodes = read.nodes.iter();
    let button = nodes.find(|node| node.name == "Delete" && in_row(node));
    target_of(window_id, button.expect("no button in that row"))
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_presses_a_button_in_a_row_only_while_the_row_is_the_same() {
    let form = Form::open_more();
    let (controls, id) = (MacControls::new(), form.id());
    let read = controls.read(&id).await.unwrap();
    let (first, second) = (
        delete_in(&id, &read, "Alpha"),
        delete_in(&id, &read, "Beta"),
    );
    let pressed = act_on(&controls, &first, ControlVerb::Press, None).await;
    assert_eq!(pressed, ActOutcome::Sent);
    assert!(wait(|| (form.count("removed") == 1).then_some(())).is_some());
    // The rows now show other items in the same views, and the button is the same.
    let refused = controls.act(&second, ControlVerb::Press, None).await;
    println!("in a changed row: {refused:?}");
    let error = refused.unwrap_err().to_string();
    assert!(
        error.contains("list has changed"),
        "refused for another reason"
    );
    assert_eq!(form.count("removed"), 1, "the wrong item was used");
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_opens_and_closes_a_triangle() {
    let form = Form::open_more();
    let (controls, id) = (MacControls::new(), form.id());
    let triangle = can(ControlRole::Button, ControlVerb::Collapse);
    let triangle = target(&controls, &id, triangle).await;
    // It counts its presses: what is closed already is not pressed.
    for (verb, presses) in [
        (ControlVerb::Expand, 1),
        (ControlVerb::Collapse, 2),
        (ControlVerb::Collapse, 2),
    ] {
        let done = act_on(&controls, &triangle, verb, None).await;
        assert_eq!(done, ActOutcome::Confirmed);
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(form.count("used"), presses, "{verb:?}");
    }
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_refuses_a_password_field_and_a_disabled_button() {
    let form = Form::open_more();
    let (controls, id) = (MacControls::new(), form.id());
    let password = target(&controls, &id, |node| node.password).await;
    let off = target(&controls, &id, named(ControlRole::Button, "Off")).await;
    let filled = controls.act(&password, ControlVerb::Fill, Some("x")).await;
    let pressed = controls.act(&off, ControlVerb::Press, None).await;
    println!("password field: {filled:?}, disabled button: {pressed:?}");
    assert!(filled.is_err() && pressed.is_err());
    assert_eq!(form.count("used"), 0);
}

#[tokio::test]
#[ignore = "live: opens a window of its own"]
async fn live_ci_menus_belong_to_an_open_sheet() {
    let form = Form::open_more();
    let (controls, id) = (MacControls::new(), form.id());
    let entry = || named(ControlRole::MenuItem, "Tools > Use");
    let pressed = act(&controls, &id, entry(), ControlVerb::Press, None).await;
    assert_eq!(pressed, ActOutcome::Sent);
    assert!(wait(|| (form.count("used") == 1).then_some(())).is_some());

    let button = named(ControlRole::Button, "Sheet");
    act(&controls, &id, button, ControlVerb::Press, None).await;
    let sheet = wait(|| {
        let mut windows = form.windows().into_iter();
        windows.find(|window| window.title == "Hamnava live sheet")
    });
    let sheet = sheet.expect("the sheet did not open").id();
    // Until it has slid down.
    std::thread::sleep(std::time::Duration::from_secs(1));
    let behind = target(&controls, &id, entry()).await;
    let refused = controls.act(&behind, ControlVerb::Press, None).await;
    println!("for the window behind the sheet: {refused:?}");
    assert!(refused.is_err());
    let pressed = act(&controls, &sheet, entry(), ControlVerb::Press, None).await;
    assert_eq!(pressed, ActOutcome::Sent);
    assert!(wait(|| (form.count("used") == 2).then_some(())).is_some());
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
    // The button counts its presses in the title of its window, which can follow late.
    let shown = wait(|| Some(form.count("asked")).filter(|times| *times > 0));
    println!("presses counted at first: {shown:?}");
    assert!(shown.is_some(), "the press was not counted");
    // A second press would be harmful, so it gets time to show.
    let mut most = 0;
    for _ in 0..30 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        most = most.max(form.count("asked"));
    }
    println!("most presses counted in 3 s: {most}");
    assert_eq!(most, 1, "pressed more than once");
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
    // No window of this process is there, and the form is another program's.
    let pixel = rect_to_bounds(&displays().unwrap(), 300.0, 300.0, 1.0, 1.0).unwrap();
    let own = controls.hamnava_takes_click(pixel.x, pixel.y).await;
    assert!(!own.unwrap(), "only Hamnava's own windows count");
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
