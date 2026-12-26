//! Clipboard text with process-lifetime ownership for Wayland selections.
use std::sync::{LazyLock, Mutex};

pub(crate) trait Clipboard: Send + Sync {
    fn read(&self) -> Result<String, String>;
    fn write(&self, text: &str) -> Result<(), String>;
}
pub(crate) struct ArboardClipboard;
// Wayland owns the selection while the clipboard object lives. Do not drop it
// at the end of an agent run or a confirmed write will disappear.
static CLIPBOARD: LazyLock<Mutex<Option<arboard::Clipboard>>> = LazyLock::new(|| Mutex::new(None));

fn access<T>(
    operation: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Result<T, String> {
    let mut state = CLIPBOARD.lock().map_err(|_| "clipboard lock failed")?;
    if state.is_none() {
        *state = Some(arboard::Clipboard::new().map_err(|_| "clipboard is unavailable")?);
    }
    let clipboard = state.as_mut().ok_or("clipboard is unavailable")?;
    let result = operation(clipboard);
    drop(state);
    result.map_err(|error| match error {
        arboard::Error::ContentNotAvailable => "the clipboard has no text".into(),
        _ => "clipboard access failed".into(),
    })
}
impl Clipboard for ArboardClipboard {
    fn read(&self) -> Result<String, String> {
        access(arboard::Clipboard::get_text)
    }
    fn write(&self, text: &str) -> Result<(), String> {
        if text.chars().count() > 5000 {
            return Err("clipboard text exceeds 5000 characters".into());
        }
        access(|clipboard| clipboard.set_text(text))
    }
}
