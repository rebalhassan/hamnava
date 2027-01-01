//! What the live tests share. They change only windows they opened themselves, and
//! print counts and times, never names or values.
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use accessibility_sys::{kAXPressAction, kAXRoleAttribute, kAXTitleAttribute, kAXWindowsAttribute};
use objc2::rc::Retained;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;

use crate::ax::{within, Element};
use crate::frame::Frame;
use crate::windows_list::{all_anywhere, all_on_screen, ax_window, on_screen, Window};

/// Waits up to ten seconds for `look` to find something.
pub fn wait<T>(mut look: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let found = look();
        if found.is_some() || Instant::now() >= end {
            return found;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

const TEXT_EDIT: &str = "com.apple.TextEdit";
const SETTINGS: &str = "com.apple.systempreferences";
const FINDER: &str = "com.apple.finder";

fn running(app: &str) -> Vec<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(app)).to_vec()
}

/// Whether the window holds others as tabs, which a test must not touch. When
/// that cannot be read, it counts as yes.
fn has_tabs(window: &Element) -> bool {
    window.elements("AXChildren").map_or(true, |children| {
        children.iter().any(|child| {
            !matches!(child.text(kAXRoleAttribute), Ok(role) if role.as_deref() != Some("AXTabGroup"))
        })
    })
}

fn close(window: &Element) {
    if has_tabs(window) {
        println!("a window of this test may hold other tabs and was left open");
    } else if let Ok(Some(close)) = window.element("AXCloseButton") {
        if close.perform(kAXPressAction).is_err() {
            println!("the press on the close button had no clear result");
        }
    }
}

/// A `TextEdit` window with a file of its own. Dropping it closes the window, and
/// quits `TextEdit` if the test started it.
pub struct TextEdit {
    name: String,
    file: PathBuf,
    was_running: bool,
    window: Option<Window>,
}

impl TextEdit {
    pub fn open() -> Self {
        Self::open_with("")
    }

    pub fn open_with(text: &str) -> Self {
        // Each one its own, so that a window that stays open is not taken for it.
        static OPENED: AtomicU32 = AtomicU32::new(0);
        let number = OPENED.fetch_add(1, Ordering::Relaxed);
        let name = format!("hamnava-live-{}-{number:03}", std::process::id());
        // Made first, so that a test that fails from here on still cleans up.
        let mut this = Self {
            file: std::env::temp_dir().join(format!("{name}.txt")),
            name,
            was_running: !running(TEXT_EDIT).is_empty(),
            window: None,
        };
        std::fs::write(&this.file, text).unwrap();
        let opened = Command::new("/usr/bin/open")
            .args(["-b", TEXT_EDIT])
            .arg(&this.file)
            .status()
            .unwrap();
        assert!(opened.success());
        this.window = wait(|| {
            let windows = on_screen().ok()?;
            windows
                .into_iter()
                .find(|window| window.app == "TextEdit" && window.title.contains(&this.name))
        });
        assert!(
            this.window.is_some(),
            "the test's own TextEdit window did not open"
        );
        // Its first layout.
        std::thread::sleep(Duration::from_secs(1));
        let own = this.elements();
        assert!(
            !own.is_empty() && !own.iter().any(has_tabs),
            "the test's file opened as a tab beside others: close the TextEdit windows first"
        );
        this
    }

    fn window(&self) -> &Window {
        self.window.as_ref().unwrap()
    }

    /// By the name of the test's own file, which also finds it minimized.
    fn elements(&self) -> Vec<Element> {
        let deadline = within(Duration::from_secs(2));
        let mut own = Vec::new();
        for app in running(TEXT_EDIT) {
            let windows = Element::application(app.processIdentifier(), deadline)
                .and_then(|app| app.elements(kAXWindowsAttribute))
                .unwrap_or_default();
            own.extend(windows.into_iter().filter(|window| {
                let title = window.text(kAXTitleAttribute).ok().flatten();
                title.is_some_and(|title| title.contains(&self.name))
            }));
        }
        own
    }

    pub fn id(&self) -> String {
        self.window().id()
    }

    /// Where its app says it is.
    pub fn frame_in_app(&self) -> Option<Frame> {
        self.elements().first()?.frame().ok().flatten()
    }

    /// Where the list of windows has it, while it is on the screen.
    pub fn frame(&self) -> Option<Frame> {
        let own = self.window();
        let windows = on_screen().ok()?;
        let mut same = windows
            .into_iter()
            .filter(|window| (window.pid, window.number) == (own.pid, own.number));
        same.next().map(|window| window.frame)
    }
}

impl Drop for TextEdit {
    fn drop(&mut self) {
        let started = Instant::now();
        let own = self.elements();
        own.iter().for_each(close);
        let closed = wait(|| self.elements().is_empty().then_some(())).is_some();
        println!(
            "TextEdit windows to close: {}, closed: {closed}, after {} ms",
            own.len(),
            started.elapsed().as_millis()
        );
        if !self.was_running {
            quit(TEXT_EDIT);
        }
        let _ = std::fs::remove_file(&self.file);
    }
}

/// Asks an app that a test started to quit, and waits until it has.
fn quit(app: &str) {
    for app in running(app) {
        app.terminate();
    }
    if wait(|| running(app).is_empty().then_some(())).is_none() {
        println!("an app that this test opened is still open");
    }
}

/// Lets a test open System Settings, and quits it when dropped.
pub struct Settings;

impl Settings {
    /// Fails when it is open already: the person may be in the middle of something.
    pub fn allow() -> Self {
        assert!(
            running(SETTINGS).is_empty(),
            "System Settings is open already: quit it first"
        );
        Self
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        quit(SETTINGS);
    }
}

/// Lets a test open a Finder window, and closes it when dropped.
pub struct Finder {
    before: HashSet<u32>,
}

impl Finder {
    pub fn allow() -> Self {
        let windows = all_anywhere().unwrap();
        Self {
            before: windows.into_iter().map(|window| window.number).collect(),
        }
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        let deadline = within(Duration::from_secs(2));
        let windows = on_screen().unwrap_or_default();
        for app in running(FINDER) {
            let pid = app.processIdentifier();
            let new = windows
                .iter()
                .filter(|window| window.pid == pid && !self.before.contains(&window.number));
            for window in new {
                match ax_window(&windows, pid, window.number, deadline) {
                    Ok(window) => close(&window),
                    Err(_) => println!("a Finder window of this test was left open"),
                }
            }
        }
    }
}

/// A window with one control of each kind, in a program of its own. Its button
/// counts itself in the window's title and then opens an alert, which keeps it
/// busy until somebody answers.
const FORM: &str = r"
ObjC.import('Cocoa');
function run(args) {
    const [title, x, y, through, level] = args;
    const app = $.NSApplication.sharedApplication;
    app.setActivationPolicy($.NSApplicationActivationPolicyRegular);
    const window = $.NSWindow.alloc.initWithContentRectStyleMaskBackingDefer(
        $.NSMakeRect(0, 0, 320, 300), 3, $.NSBackingStoreBuffered, false);
    const add = (view, x, y, w, h) => {
        view.frame = $.NSMakeRect(x, y, w, h);
        window.contentView.addSubview(view);
        return view;
    };
    let [asked, changed] = [0, 0];
    const count = () => {
        window.title = title + ' changed ' + changed + ' asked ' + asked;
    };
    const rows = ['Alpha', 'Beta'];
    ObjC.registerSubclass({
        name: 'HamnavaAsker',
        methods: {
            'ask:': { types: ['void', ['id']], implementation: () => {
                asked += 1;
                count();
                const alert = $.NSAlert.alloc.init;
                alert.messageText = $('Test');
                alert.runModal;
            } },
            'pick:': { types: ['void', ['id']], implementation: () => {} },
            'controlTextDidChange:': { types: ['void', ['id']], implementation: () => {
                changed += 1;
                count();
            } },
            'numberOfRowsInTableView:': { types: ['long', ['id']], implementation: () => rows.length },
            'tableView:objectValueForTableColumn:row:': {
                types: ['id', ['id', 'id', 'long']],
                implementation: (table, column, row) => $(rows[row]),
            },
        },
    });
    const asker = $.HamnavaAsker.alloc.init;
    add($.NSButton.checkboxWithTitleTargetAction($('Box'), asker, 'pick:'), 20, 150, 120, 20);
    add($.NSButton.radioButtonWithTitleTargetAction($('One'), asker, 'pick:'), 20, 120, 120, 20)
        .state = 1;
    add($.NSButton.radioButtonWithTitleTargetAction($('Two'), asker, 'pick:'), 20, 95, 120, 20);
    add($.NSButton.buttonWithTitleTargetAction($('Ask'), asker, 'ask:'), 160, 95, 120, 30);
    const list = add($.NSPopUpButton.alloc.init, 20, 55, 120, 26);
    list.addItemWithTitle($('First'));
    list.addItemWithTitle($('Second'));
    add($.NSTextField.textFieldWithString($('old')), 20, 20, 200, 24).delegate = asker;
    const table = $.NSTableView.alloc.initWithFrame($.NSMakeRect(0, 0, 200, 80));
    const column = $.NSTableColumn.alloc.initWithIdentifier($('item'));
    column.width = 180;
    column.editable = false;
    table.addTableColumn(column);
    table.dataSource = asker;
    const scroll = add($.NSScrollView.alloc.init, 20, 190, 220, 100);
    scroll.documentView = table;
    table.reloadData;
    window.title = title;
    window.level = Number(level);
    window.ignoresMouseEvents = through === 'yes';
    const height = $.NSScreen.screens.objectAtIndex(0).frame.size.height;
    window.setFrameTopLeftPoint($.NSMakePoint(Number(x), height - Number(y)));
    window.makeKeyAndOrderFront(null);
    app.activateIgnoringOtherApps(true);
    app.run;
}
";

/// A [`FORM`] on the screen. Dropping it ends its program.
pub struct Form {
    child: Child,
    pub window: Window,
}

impl Form {
    pub fn open() -> Self {
        Self::open_at(200, 200, false, 0)
    }

    /// Opens it with its top left corner at a point, in points.
    pub fn open_at(x: i32, y: i32, click_through: bool, level: i32) -> Self {
        let through = if click_through { "yes" } else { "no" };
        let mut child = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", FORM, "Hamnava live test"])
            .args([&x.to_string(), &y.to_string(), through, &level.to_string()])
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        let window = wait(|| Self::windows_of(pid).into_iter().next());
        if window.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Its first layout.
        std::thread::sleep(Duration::from_millis(500));
        Self {
            child,
            window: window.expect("the test's own window did not open"),
        }
    }

    pub fn id(&self) -> String {
        format!("{}:{}", self.window.pid, self.window.number)
    }

    /// Its windows now, alerts included, on any layer.
    pub fn windows(&self) -> Vec<Window> {
        Self::windows_of(self.window.pid)
    }

    fn windows_of(pid: i32) -> Vec<Window> {
        let mut windows = all_on_screen().unwrap_or_default();
        windows.retain(|window| window.pid == pid);
        windows
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
