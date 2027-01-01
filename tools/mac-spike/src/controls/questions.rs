//! Asks each question and prints its answers.
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use accessibility_sys::{error_string, AXError, AXIsProcessTrusted};
use core_graphics::access::ScreenCaptureAccess;

use super::form::{show_if_asked, Cover, Form};
use super::native::{processes, program, read, windows, Element, Read, TIMEOUT};
use super::{
    app_folder, compare, identify, public_role, reads_until_page, same_frame, shared_hashes,
    system_program, Listed, Plan, QUESTIONS,
};

/// How often the app reads a window again while it wakes, and for how long.
const AGAIN: Duration = Duration::from_millis(250);
const WAKE: Duration = Duration::from_secs(2);

type Answer = Result<(), String>;

pub fn run(arguments: &[String]) -> ExitCode {
    show_if_asked(arguments);
    let plan = match Plan::parse(arguments) {
        Ok(plan) => plan,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "Prints roles, counts, codes and times only. Presses only what is in its own windows."
    );
    println!("macOS {}, {}", macos_version(), std::env::consts::ARCH);
    for question in &QUESTIONS {
        if !plan.questions.contains(&question.number) {
            continue;
        }
        let number = question.number;
        println!("\n== {number}. {} ==", question.title);
        println!("WHAT TO DO: {}", question.todo);
        println!("(at most {} s)", question.seconds);
        if number != 1 && !trusted() {
            say(
                number,
                "no answer: Accessibility is not granted to this terminal",
            );
            continue;
        }
        ask(
            number,
            plan.unattended,
            Duration::from_secs(question.seconds),
        );
    }
    println!("\ndone");
    ExitCode::SUCCESS
}

/// Runs one question on its own thread, so that an app which never answers
/// cannot hold up the next one.
fn ask(number: u8, unattended: bool, limit: Duration) {
    let started = Instant::now();
    let deadline = started + limit;
    let (done, answer) = channel();
    std::thread::spawn(move || {
        let _ = done.send(match number {
            1 => permissions(),
            2 => read_times(deadline),
            3 => fresh_starts(deadline),
            4 => hashes(deadline),
            5 => save_panel(deadline),
            6 => menus(unattended, deadline),
            7 => alerts(deadline),
            8 => system_programs(deadline),
            _ => point(),
        });
    });
    // A little longer, for the last call to end by itself.
    match answer.recv_timeout(limit + Duration::from_secs(5)) {
        Ok(Ok(())) => {}
        Ok(Err(why)) => say(number, format!("no full answer: {why}")),
        Err(RecvTimeoutError::Timeout) => say(number, "no full answer: the time is up"),
        Err(RecvTimeoutError::Disconnected) => say(number, "no full answer: the probe failed"),
    }
    println!("(took {} s)", started.elapsed().as_secs());
}

fn say(number: u8, answer: impl std::fmt::Display) {
    println!("answer {number}: {answer}");
}

fn trusted() -> bool {
    // SAFETY: takes no arguments and only reads this process's trust state.
    unsafe { AXIsProcessTrusted() }
}

fn macos_version() -> String {
    Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map_or_else(|| "(unknown)".into(), |version| version.trim().to_owned())
}

fn code(error: AXError) -> String {
    format!(
        "{error} {}",
        error_string(error).trim_start_matches("kAXError")
    )
}

fn yes(is: bool) -> &'static str {
    if is {
        "yes"
    } else {
        "no"
    }
}

/// Waits for `look` to find something.
fn wait<T>(deadline: Instant, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Role and subrole, as far as they may be printed.
fn kind(element: &Element) -> String {
    let role = element.text("AXRole").unwrap_or_default();
    public_kind(&match element.text("AXSubrole") {
        Some(subrole) => format!("{role}/{subrole}"),
        None => role,
    })
}

fn public_kind(kind: &str) -> String {
    kind.split('/')
        .map(public_role)
        .collect::<Vec<_>>()
        .join("/")
}

/// The most frequent roles and how often each is there.
fn roles(read: &Read) -> String {
    let mut counts = BTreeMap::new();
    for control in &read.controls {
        *counts.entry(public_kind(&control.role)).or_insert(0_usize) += 1;
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| Reverse(*count));
    let listed: Vec<_> = counts
        .iter()
        .take(25)
        .map(|(role, count)| format!("{role} {count}"))
        .collect();
    listed.join(", ")
}

/// The window the app would read.
fn front_window(app: &Element) -> Option<Element> {
    ["AXFocusedWindow", "AXMainWindow"]
        .iter()
        .find_map(|name| app.element(name).ok())
        .or_else(|| app.elements("AXWindows").into_iter().next())
}

// ---- 1

fn permissions() -> Answer {
    say(1, format!("Accessibility: {}", yes(trusted())));
    let screen = ScreenCaptureAccess.preflight();
    say(1, format!("Screen Recording: {}", yes(screen)));
    Ok(())
}

// ---- 2 and 4

/// The apps to read, each with the end of its program's path.
const APPS: [(&str, &str); 4] = [
    ("TextEdit", "/TextEdit.app/Contents/MacOS/TextEdit"),
    ("Finder", "/CoreServices/Finder.app/Contents/MacOS/Finder"),
    (
        "System Settings",
        "/System Settings.app/Contents/MacOS/System Settings",
    ),
    ("Chrome", CHROME),
];
const CHROME: &str = "/Google Chrome.app/Contents/MacOS/Google Chrome";

fn running(is_it: impl Fn(&str) -> bool) -> Vec<i32> {
    processes()
        .into_iter()
        .filter(|pid| program(*pid).is_some_and(|path| is_it(&path)))
        .collect()
}

fn open_app(path_end: &str) -> Option<(Element, Element)> {
    running(|path| path.ends_with(path_end))
        .into_iter()
        .find_map(|pid| {
            let app = Element::app(pid)?;
            // First of all, because it is what wakes some apps.
            let _ = app.text("AXRole");
            let window = front_window(&app)?;
            Some((app, window))
        })
}

fn timing(read: &Read) -> String {
    let (count, ms) = (read.controls.len(), read.took.as_millis());
    let goal = read.took.as_secs_f64() * 1000.0 * 331.0 / count.max(1) as f64;
    format!(
        "{count} controls in {ms} ms (331 would take {goal:.0} ms), {} without an answer, stopped early: {}",
        read.failed,
        yes(read.stopped)
    )
}

fn read_times(deadline: Instant) -> Answer {
    for (name, path_end) in APPS {
        let Some((app, window)) = open_app(path_end) else {
            say(2, format!("{name}: not open, skipped"));
            continue;
        };
        let end = || deadline.min(Instant::now() + Duration::from_secs(6));
        say(
            2,
            format!("{name}, window: {}", timing(&read(&window, &[], end()))),
        );
        std::thread::sleep(Duration::from_secs(1));
        let again = read(&window, &[], end());
        say(2, format!("{name}, window again: {}", timing(&again)));
        say(2, format!("{name}, roles: {}", roles(&again)));
        match app.element("AXMenuBar") {
            Ok(bar) => say(
                2,
                format!("{name}, menu bar: {}", timing(&read(&bar, &[], end()))),
            ),
            Err(error) => say(2, format!("{name}, menu bar: {}", code(error))),
        }
    }
    Ok(())
}

fn hashes(deadline: Instant) -> Answer {
    for (name, path_end) in APPS {
        let Some((_, window)) = open_app(path_end) else {
            say(4, format!("{name}: not open, skipped"));
            continue;
        };
        let end = || deadline.min(Instant::now() + Duration::from_secs(5));
        // Once to wake it, then twice to compare.
        read(&window, &[], end());
        std::thread::sleep(Duration::from_secs(1));
        let first = read(&window, &[], end());
        std::thread::sleep(Duration::from_millis(500));
        let second = read(&window, &[], end());
        let compared = compare(&first.controls, &second.controls);
        let kept = first
            .elements
            .iter()
            .zip(&second.elements)
            .filter(|(before, now)| before == now)
            .count();
        say(
            4,
            format!(
                "{name}: {} and {} controls, {} at the same place, of these {} with the same hash; \
                 {kept} equal elements in the same order; hashes used twice in one read: {}",
                first.controls.len(),
                second.controls.len(),
                compared.matched,
                compared.same_hash,
                shared_hashes(&first.controls),
            ),
        );
    }
    Ok(())
}

// ---- 3

fn is_electron(path: &str) -> bool {
    app_folder(path).is_some_and(|folder| {
        Path::new(folder)
            .join("Contents/Frameworks/Electron Framework.framework")
            .exists()
    })
}

fn fresh_starts(deadline: Instant) -> Answer {
    let half = Instant::now() + deadline.saturating_duration_since(Instant::now()) / 2;
    println!(">>> NOW: quit Chrome completely (Cmd+Q), then open it again with any web page.");
    fresh_start("Chrome", |path| path.ends_with(CHROME), false, half);
    println!(">>> NOW: quit an Electron app completely (VS Code, Slack, Discord, Notion...),");
    println!(
        ">>> then open it again. Any one will do, except the one this runs in. If it shows no"
    );
    println!(
        ">>> page by itself, the probe sets its accessibility switch, which lasts until it quits."
    );
    fresh_start("Electron app", is_electron, true, deadline);
    Ok(())
}

fn fresh_start(name: &str, is_it: impl Fn(&str) -> bool, backup: bool, deadline: Instant) {
    let before: BTreeSet<_> = running(&is_it).into_iter().collect();
    let started = wait(deadline, || {
        running(&is_it)
            .into_iter()
            .find(|pid| !before.contains(pid))
    });
    let Some(app) = started.and_then(Element::app) else {
        say(3, format!("{name}: no fresh start seen, skipped"));
        return;
    };
    println!(">>> Seen. Please leave it alone for ten seconds.");
    let opened = wait(deadline, || {
        let _ = app.text("AXRole");
        front_window(&app)
    });
    if opened.is_none() {
        say(3, format!("{name}: it opened no window, skipped"));
        return;
    }
    // The app tries for two seconds. Chrome is watched longer, to learn how
    // long it would have needed.
    let watch = if backup { WAKE } else { WAKE * 3 };
    let reads = reads_to_page(&app, watch);
    report_wake(name, "reading roles only", &reads);
    if backup && reads_until_page(&reads).is_none() {
        let result = app.turn_on("AXManualAccessibility");
        say(
            3,
            format!("{name}: AXManualAccessibility set, {}", code(result)),
        );
        report_wake(name, "after that", &reads_to_page(&app, WAKE * 3));
    }
}

/// Reads the front window every 250 ms until a page with content is in it.
fn reads_to_page(app: &Element, watch: Duration) -> Vec<(usize, bool)> {
    let started = Instant::now();
    let mut reads = Vec::new();
    while started.elapsed() < watch {
        let next = Instant::now() + AGAIN;
        if let Some(window) = front_window(app) {
            let read = read(&window, &[], started + watch);
            reads.push((read.controls.len(), read.page));
            if read.page {
                break;
            }
        }
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    reads
}

fn report_wake(name: &str, how: &str, reads: &[(usize, bool)]) {
    let counts: Vec<_> = reads.iter().map(|(count, _)| count.to_string()).collect();
    let page = reads_until_page(reads).map_or_else(
        || format!("no page in {} reads", reads.len()),
        |read| format!("page there at read {read}"),
    );
    say(
        3,
        format!(
            "{name}, {how}: {page}; controls per read, 250 ms apart: {}",
            counts.join(" ")
        ),
    );
}

// ---- 5

fn save_panel(deadline: Instant) -> Answer {
    let form = Form::open()?;
    let (pressed, took) = form
        .control("save")?
        .perform("AXPress", Duration::from_secs(1));
    say(
        5,
        format!("the press: {} after {} ms", code(pressed), took.as_millis()),
    );
    let until = deadline.min(Instant::now() + Duration::from_secs(8));
    let sheet = wait(until, || {
        let inside = form.window.elements("AXChildren");
        let focused = form.app.element("AXFocusedWindow").ok();
        inside
            .into_iter()
            .chain(form.app.elements("AXWindows"))
            .chain(focused)
            .find(|element| {
                *element != form.window
                    && matches!(
                        element.text("AXRole").as_deref(),
                        Some("AXSheet" | "AXWindow")
                    )
            })
    })
    .ok_or("no Save panel appeared")?;
    // Let it slide in and fill.
    std::thread::sleep(Duration::from_millis(1500));

    let owner = |element: &Element| match element.pid() {
        Some(pid) if pid == form.pid => "the app",
        Some(_) => "another process",
        None => "unknown",
    };
    say(
        5,
        format!("the panel is {}, owned by {}", kind(&sheet), owner(&sheet)),
    );
    match form.app.element("AXFocusedWindow") {
        Ok(window) => say(
            5,
            format!(
                "AXFocusedWindow is the panel: {} ({})",
                yes(window == sheet),
                kind(&window)
            ),
        ),
        Err(error) => say(5, format!("AXFocusedWindow: {}", code(error))),
    }
    let listed = form.app.elements("AXWindows").contains(&sheet);
    say(5, format!("AXWindows lists it: {}", yes(listed)));
    if let Some(frame) = sheet.frame() {
        let all = windows();
        let own: Vec<Listed> = all
            .iter()
            .filter(|window| window.pid == form.pid && window.layer == 0)
            .map(|window| Listed {
                frame: window.listed.frame,
                title: window.listed.title.clone(),
            })
            .collect();
        let found = identify(&own, frame, sheet.text("AXTitle").as_deref());
        say(5, format!("identify gives it an id: {found:?}"));
        let others = all
            .iter()
            .filter(|w| w.pid != form.pid && same_frame(w.listed.frame, frame))
            .count();
        say(
            5,
            format!("windows of other processes with the same frame: {others}"),
        );
    }
    let inside = read(&sheet, &[], deadline);
    say(5, format!("its controls: {}", timing(&inside)));
    say(5, format!("roles: {}", roles(&inside)));
    let foreign = inside
        .elements
        .iter()
        .filter(|element| element.pid() != Some(form.pid))
        .count();
    say(5, format!("controls of another process: {foreign}"));
    match sheet.element("AXDefaultButton") {
        Ok(save) => {
            let reached = inside.elements.contains(&save);
            say(
                5,
                format!(
                    "the Save button: {}, owned by {}, reached by the read: {}",
                    kind(&save),
                    owner(&save),
                    yes(reached)
                ),
            );
        }
        Err(error) => say(5, format!("the Save button: {}", code(error))),
    }
    let name = inside
        .elements
        .iter()
        .find(|element| element.text("AXRole").as_deref() == Some("AXTextField"));
    match name {
        Some(field) => say(
            5,
            format!(
                "the name field: {}, owned by {}, can be filled directly: {}",
                kind(field),
                owner(field),
                yes(field.settable("AXValue"))
            ),
        ),
        None => say(5, "the name field: not found"),
    }
    let focus = |from: Option<Element>| {
        from.and_then(|from| from.element("AXFocusedUIElement").ok())
            .map_or_else(
                || "none".into(),
                |element| format!("{}, owned by {}", kind(&element), owner(&element)),
            )
    };
    say(
        5,
        format!("focus, asked of the app: {}", focus(Some(form.app.clone()))),
    );
    say(
        5,
        format!("focus, asked of the system: {}", focus(Element::system())),
    );
    Ok(())
}

// ---- 6

/// Every open menu of an app outside its menu bar, and the roles above it.
fn open_menus(app: &Element, deadline: Instant) -> Vec<(String, Element)> {
    let read = read(app, &["AXMenuBar"], deadline);
    read.paths
        .iter()
        .zip(read.elements)
        .filter(|(path, _)| path.last().is_some_and(|role| role == "AXMenu"))
        .map(|(path, element)| {
            let roles: Vec<_> = path.iter().map(|role| public_role(role)).collect();
            (roles.join(" > "), element)
        })
        .collect()
}

/// The window layers a process has on the screen now.
fn layers(pid: i32) -> Vec<i32> {
    windows()
        .iter()
        .filter(|window| window.pid == pid)
        .map(|window| window.layer)
        .collect()
}

fn menus(unattended: bool, deadline: Instant) -> Answer {
    for (what, id, action) in [
        ("pop-up list", "popup", "AXPress"),
        ("context menu", "menu", "AXShowMenu"),
    ] {
        // A new window each time: a menu that stays open would be in the way.
        let form = Form::open()?;
        let end = || deadline.min(Instant::now() + Duration::from_secs(5));
        let closed = open_menus(&form.app, end()).len();
        say(
            6,
            format!("{what}, menus seen while it is closed: {closed}"),
        );
        let control = form.control(id)?;
        let (opened, took) = control.perform(action, Duration::from_secs(1));
        let ms = took.as_millis();
        say(
            6,
            format!("{what}, {action}: {} after {ms} ms", code(opened)),
        );
        let until = end();
        let found = wait(until, || {
            let found = open_menus(&form.app, until);
            (found.len() > closed).then_some(found)
        });
        say(
            6,
            format!("{what}, window layers of the app: {:?}", layers(form.pid)),
        );
        let Some(found) = found else {
            say(6, format!("{what}: not found under the app"));
            continue;
        };
        let focus = form.app.element("AXFocusedUIElement");
        let focus = focus.map_or_else(code, |element| kind(&element));
        say(6, format!("{what}, focus while open: {focus}"));
        for (path, menu) in &found {
            say(6, format!("{what}, place: {path}"));
            let (closed, _) = menu.perform("AXCancel", Duration::from_secs(1));
            say(6, format!("{what}, AXCancel: {}", code(closed)));
        }
    }
    if unattended {
        return Ok(());
    }
    let Some((chrome, _)) = open_app(CHROME) else {
        say(6, "Chrome: not open, skipped");
        return Ok(());
    };
    println!(
        ">>> NOW: right-click an empty part of the web page in Chrome and leave the menu open."
    );
    let until = deadline.min(Instant::now() + Duration::from_secs(30));
    let found = wait(until, || {
        let found = open_menus(&chrome, until);
        (!found.is_empty()).then_some(found)
    });
    match found {
        Some(found) => {
            for (path, _) in found {
                say(6, format!("Chrome's context menu, place: {path}"));
            }
        }
        None => say(6, "Chrome's context menu: not found under the app"),
    }
    println!(">>> You can close the menu now.");
    Ok(())
}

// ---- 7

fn alerts(deadline: Instant) -> Answer {
    let form = Form::open()?;
    for timeout in [TIMEOUT, Duration::from_secs(1), Duration::from_secs(4)] {
        let ms = timeout.as_millis();
        let (pressed, took) = form.control("ask")?.perform("AXPress", timeout);
        say(
            7,
            format!(
                "waiting at most {ms} ms: {} after {} ms",
                code(pressed),
                took.as_millis()
            ),
        );
        let until = deadline.min(Instant::now() + Duration::from_secs(5));
        let alert = wait(until, || {
            let focused = form.app.element("AXFocusedWindow").ok();
            form.app
                .elements("AXWindows")
                .into_iter()
                .chain(focused)
                .find(|window| *window != form.window)
        });
        let Some(alert) = alert else {
            // Some apps answer nothing until the press has returned.
            let windows = layers(form.pid).len();
            let answer = form.app.element("AXFocusedWindow");
            let answer = answer.map_or_else(code, |window| kind(&window));
            return Err(format!(
                "no alert could be read; windows on the screen: {windows}, the app answers: {answer}"
            ));
        };
        let inside = read(&alert, &[], until);
        say(
            7,
            format!("the alert is {}: {}", kind(&alert), timing(&inside)),
        );
        let button = alert
            .element("AXDefaultButton")
            .map_err(|error| format!("the alert has no default button, {}", code(error)))?;
        let (closed, took) = button.perform("AXPress", Duration::from_secs(1));
        say(
            7,
            format!("closing it: {} after {} ms", code(closed), took.as_millis()),
        );
        let gone = wait(until, || {
            (!form.app.elements("AXWindows").contains(&alert)).then_some(())
        });
        if gone.is_none() {
            return Err("the alert did not close".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

// ---- 8

/// Programs that are known to show prompts. They run as other users, so their
/// paths may not be readable.
const KNOWN: [&str; 7] = [
    "SecurityAgent",
    "loginwindow",
    "coreauthd",
    "coreautha",
    "CoreServicesUIAgent",
    "UserNotificationCenter",
    "universalAccessAuthWarn",
];

fn program_name(pid: i32, owner: &str) -> String {
    let path = program(pid).unwrap_or_default();
    system_program(&path)
        .or_else(|| KNOWN.into_iter().find(|known| *known == owner))
        .unwrap_or("(not a program of macOS)")
        .to_owned()
}

/// A prompt the probe asks for, taken back when this is dropped.
struct Prompt(Child);

impl Prompt {
    fn ask(script: &str) -> Result<Self, String> {
        Command::new("/usr/bin/osascript")
            .args(["-e", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct Shown {
    layers: BTreeSet<i32>,
    windows: BTreeSet<i64>,
    focused: bool,
}

/// Notes which programs show new windows or take the keyboard.
fn watch(what: &str, before: &BTreeSet<i64>, front: Option<i32>, until: Instant) {
    let mut shown: BTreeMap<String, Shown> = BTreeMap::new();
    let mut refused = BTreeSet::new();
    while Instant::now() < until {
        for window in windows() {
            if !before.contains(&window.number) {
                let name = program_name(window.pid, &window.owner);
                let entry = shown.entry(name).or_default();
                entry.layers.insert(window.layer);
                entry.windows.insert(window.number);
            }
        }
        let focused = Element::system().map(|system| system.element("AXFocusedApplication"));
        match focused {
            Some(Ok(app)) => {
                if let Some(pid) = app.pid().filter(|pid| Some(*pid) != front) {
                    shown.entry(program_name(pid, "")).or_default().focused = true;
                }
            }
            Some(Err(error)) => {
                refused.insert(error);
            }
            None => {}
        }
        std::thread::sleep(AGAIN);
    }
    if shown.is_empty() {
        say(8, format!("{what}: nothing new appeared"));
    }
    for (name, seen) in shown {
        say(
            8,
            format!(
                "{what}: {name}, {} new windows on layers {:?}, had the keyboard: {}",
                seen.windows.len(),
                seen.layers,
                yes(seen.focused)
            ),
        );
    }
    for error in refused {
        say(
            8,
            format!(
                "{what}: asking for the front app sometimes gave {}",
                code(error)
            ),
        );
    }
}

fn system_programs(deadline: Instant) -> Answer {
    let before: BTreeSet<_> = windows().iter().map(|window| window.number).collect();
    let front = Element::system()
        .and_then(|system| system.element("AXFocusedApplication").ok())
        .and_then(|app| app.pid());
    let watch = |what: &str, seconds: u64| {
        let until = deadline.min(Instant::now() + Duration::from_secs(seconds));
        watch(what, &before, front, until);
    };

    println!(
        ">>> NOW: a password prompt opens. Look at it, then click Cancel. Do not type a password."
    );
    {
        let _prompt =
            Prompt::ask("do shell script \"/usr/bin/true\" with administrator privileges")?;
        watch("password prompt", 25);
    }
    println!(
        ">>> NOW: a question about controlling \"System Events\" may open. Look at it, then click"
    );
    println!(
        ">>> Don't Allow. (To change that later: System Settings, Privacy & Security, Automation.)"
    );
    println!(">>> If none opens, you have answered it before; that is fine.");
    {
        let _prompt = Prompt::ask("tell application \"System Events\" to get UI elements enabled")?;
        watch("permission prompt", 25);
    }
    println!(">>> NOW: lock the screen with Ctrl+Cmd+Q, wait five seconds, and unlock it again.");
    watch("lock screen", 60);
    Ok(())
}

// ---- 9

fn point() -> Answer {
    let form = Form::open()?;
    let frame = form.window.frame().ok_or("the test window has no frame")?;
    let [left, top, width, height] = form
        .control("ask")?
        .frame()
        .ok_or("the button has no frame")?;
    let (x, y) = (left + width / 2.0, top + height / 2.0);
    let system = Element::system().ok_or("no system-wide element")?;
    let look = |what: &str, cover: Option<&Cover>| {
        let started = Instant::now();
        let found = system.at(x, y);
        let ms = started.elapsed().as_millis();
        let found = match found {
            Ok(element) => {
                let owner = match element.pid() {
                    Some(pid) if pid == form.pid => "the window below",
                    Some(pid) if cover.is_some_and(|cover| cover.pid == pid) => "the cover",
                    Some(_) => "another program",
                    None => "unknown",
                };
                format!("{owner}, {}", kind(&element))
            }
            Err(error) => code(error),
        };
        say(9, format!("{what}: {found}, in {ms} ms"));
    };
    look("no cover", None);
    for (what, click_through) in [("click-through cover", true), ("ordinary cover", false)] {
        let cover = Cover::open(frame, click_through)?;
        let until = Instant::now() + Duration::from_secs(8);
        let layer = wait(until, || {
            windows()
                .iter()
                .find(|window| window.pid == cover.pid)
                .map(|window| window.layer)
        })
        .ok_or("the cover did not open")?;
        std::thread::sleep(Duration::from_millis(500));
        look(&format!("{what} on layer {layer}"), Some(&cover));
    }
    Ok(())
}
