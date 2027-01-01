//! What the live tests share. They change only windows they opened themselves, and
//! print counts and times, never names or values.
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use accessibility_sys::{kAXPressAction, kAXTitleAttribute, kAXWindowsAttribute};

use crate::ax::{within, Element};
use crate::frame::Frame;
use crate::windows_list::{all_on_screen, on_screen, Window};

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

/// A `TextEdit` window with a file of its own, closed again when dropped.
pub struct TextEdit {
    name: String,
    file: PathBuf,
    window: Window,
}

impl TextEdit {
    pub fn open() -> Self {
        Self::open_with("")
    }

    pub fn open_with(text: &str) -> Self {
        let name = format!("hamnava-live-{}", std::process::id());
        let file = std::env::temp_dir().join(format!("{name}.txt"));
        std::fs::write(&file, text).unwrap();
        let opened = Command::new("/usr/bin/open")
            .args(["-a", "TextEdit"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(opened.success());
        let window = wait(|| {
            let windows = on_screen().ok()?;
            windows
                .into_iter()
                .find(|window| window.app == "TextEdit" && window.title.contains(&name))
        });
        // Its first layout.
        std::thread::sleep(Duration::from_secs(1));
        Self {
            name,
            file,
            window: window.expect("the test's own TextEdit window did not open"),
        }
    }

    pub fn id(&self) -> String {
        format!("{}:{}", self.window.pid, self.window.number)
    }

    /// Where it is now, while it is on the screen.
    pub fn frame(&self) -> Option<Frame> {
        let windows = on_screen().ok()?;
        let mut same = windows
            .into_iter()
            .filter(|window| (window.pid, window.number) == (self.window.pid, self.window.number));
        same.next().map(|window| window.frame)
    }
}

impl Drop for TextEdit {
    fn drop(&mut self) {
        let deadline = within(Duration::from_secs(2));
        let windows = Element::application(self.window.pid, deadline)
            .and_then(|app| app.elements(kAXWindowsAttribute))
            .unwrap_or_default();
        // By the name of the test's own file, which also finds it minimized.
        for window in windows {
            let title = window.text(kAXTitleAttribute).ok().flatten();
            if title.is_some_and(|title| title.contains(&self.name)) {
                if let Ok(Some(close)) = window.element("AXCloseButton") {
                    let _ = close.perform(kAXPressAction);
                }
            }
        }
        let _ = std::fs::remove_file(&self.file);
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
        $.NSMakeRect(0, 0, 320, 200), 3, $.NSBackingStoreBuffered, false);
    const add = (view, x, y, w, h) => {
        view.frame = $.NSMakeRect(x, y, w, h);
        window.contentView.addSubview(view);
        return view;
    };
    let asked = 0;
    ObjC.registerSubclass({
        name: 'HamnavaAsker',
        methods: {
            'ask:': { types: ['void', ['id']], implementation: () => {
                asked += 1;
                window.title = title + ' asked ' + asked;
                const alert = $.NSAlert.alloc.init;
                alert.messageText = $('Test');
                alert.runModal;
            } },
            'pick:': { types: ['void', ['id']], implementation: () => {} },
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
    add($.NSTextField.textFieldWithString($('old')), 20, 20, 200, 24);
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
