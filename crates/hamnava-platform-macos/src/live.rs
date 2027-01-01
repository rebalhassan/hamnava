//! What the live tests share. They change only windows they opened themselves, and
//! print counts and times, never names or values.
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use accessibility_sys::{kAXPressAction, kAXTitleAttribute, kAXWindowsAttribute};

use crate::ax::{within, Element};
use crate::frame::Frame;
use crate::windows_list::{on_screen, Window};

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
