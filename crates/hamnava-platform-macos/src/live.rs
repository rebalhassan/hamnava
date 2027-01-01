//! What the live tests share. They use only windows they opened themselves, and
//! print counts and times, never names or values.
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use accessibility_sys::kAXPressAction;

use crate::ax::within;
use crate::windows_list::{ax_window, on_screen, Window};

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

/// A `TextEdit` window with an empty file of its own, closed again when dropped.
pub struct TextEdit {
    file: PathBuf,
    window: Window,
}

impl TextEdit {
    pub fn open() -> Self {
        let name = format!("hamnava-live-{}", std::process::id());
        let file = std::env::temp_dir().join(format!("{name}.txt"));
        std::fs::write(&file, "").unwrap();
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
            file,
            window: window.expect("the test's own TextEdit window did not open"),
        }
    }

    pub fn id(&self) -> String {
        format!("{}:{}", self.window.pid, self.window.number)
    }
}

impl Drop for TextEdit {
    fn drop(&mut self) {
        let deadline = within(Duration::from_secs(2));
        let window = on_screen()
            .and_then(|all| ax_window(&all, self.window.pid, self.window.number, deadline));
        if let Ok(window) = window {
            if let Ok(Some(close)) = window.element("AXCloseButton") {
                let _ = close.perform(kAXPressAction);
            }
        }
        let _ = std::fs::remove_file(&self.file);
    }
}
