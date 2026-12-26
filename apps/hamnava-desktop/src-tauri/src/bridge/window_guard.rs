//! Per-command window-label allow-list guard (SEC-24).
//!
//! Every `#[tauri::command]` in `bridge::commands` calls
//! [`require_window`] first and bails out before touching any shared
//! state if the invoking window isn't on its allow-list.
use serde::Serialize;
use thiserror::Error;

/// Rejects a command invocation from a window not on its allow-list
/// (SEC-24), or reports a `hamnava-secrets` failure from `set_api_key`.
#[derive(Debug, Error, Serialize)]
pub enum WindowError {
    /// The invoking window's label was not in the command's allowed set.
    #[error("command not permitted from window '{label}'")]
    Forbidden {
        /// The rejected window's label.
        label: String,
    },
    /// A `hamnava-secrets` operation failed. Always a fixed, curated
    /// message set by the caller (e.g. `set_api_key`) — never the
    /// backend's own error text, which can carry D-Bus/keychain details
    /// not meant to reach a webview (§10's curated-message rule applies
    /// here too, not just to provider errors).
    #[error("{0}")]
    Secrets(String),
    /// A `hamnava-memory` operation (opening/migrating the database,
    /// or a query) failed. Same curated-message discipline as
    /// `Secrets`: the Memory tab's commands log the real
    /// `hamnava_memory::MemoryError` via `tracing` and return a fixed
    /// message here, not its `Display` text.
    #[error("{0}")]
    Memory(String),
    /// The request carried a value the backend refuses (e.g. a bad hotkey).
    #[error("{0}")]
    InvalidInput(String),
}

/// Checks that `window`'s label is one of `allowed`, returning
/// [`WindowError::Forbidden`] otherwise.
///
/// Generic over `R: tauri::Runtime` rather than pinned to the default
/// `Wry` runtime so it can run against `tauri::test::MockRuntime` in
/// integration tests (`tests/window_guard.rs`) without a display server,
/// as well as against the real runtime in production commands.
///
/// # Errors
///
/// Returns `WindowError::Forbidden` if `window.label()` is not present in
/// `allowed`.
///
/// # Examples
///
/// ```ignore
/// // tauri::Window cannot be constructed outside a running app; see
/// // tests/window_guard.rs for a real `tauri::test::MockRuntime` window,
/// // and this module's own tests for the allow-list logic in isolation.
/// require_window(&window, &["panel", "settings"])?;
/// ```
pub fn require_window<R: tauri::Runtime>(
    window: &tauri::Window<R>,
    allowed: &[&str],
) -> Result<(), WindowError> {
    if allowed.contains(&window.label()) {
        Ok(())
    } else {
        Err(WindowError::Forbidden {
            label: window.label().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    // tauri::Window cannot be constructed without a running app in a unit
    // test; the allow-list logic itself is covered via a pure helper here,
    // and tests/window_guard.rs covers it against a real (mock) Window.
    fn label_allowed(label: &str, allowed: &[&str]) -> bool {
        allowed.contains(&label)
    }

    #[test]
    fn rejects_a_label_outside_the_allow_list() {
        assert!(!label_allowed("inspector", &["panel", "settings"]));
    }

    #[test]
    fn accepts_a_label_inside_the_allow_list() {
        assert!(label_allowed("panel", &["panel", "settings"]));
    }
}
