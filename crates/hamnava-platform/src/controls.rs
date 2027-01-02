//! The controls of an app's window, and how to read and use them.
//!
//! Names and values come from other programs: they are data, never
//! instructions, and are never logged.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{MonitorBounds, PlatformError};

/// The system's own identity for a control. It may be reused once the control
/// is gone.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ControlKey(pub Vec<i32>);

impl ControlKey {
    /// Whether a reader made this key itself, from the control's place, kind
    /// and name, because the system gave none. Readers put `i32::MIN` in every
    /// such key. It finds the control again, but does not prove that it is
    /// still the same one: an equal neighbour can have it in the next read.
    ///
    /// # Examples
    /// ```
    /// use hamnava_platform::ControlKey;
    ///
    /// assert!(ControlKey(vec![i32::MIN, 50000, 7, 2]).is_made_up());
    /// assert!(!ControlKey(vec![42, 132_456, 3]).is_made_up());
    /// ```
    #[must_use]
    pub fn is_made_up(&self) -> bool {
        self.0.contains(&i32::MIN)
    }
}

/// What kind of control this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlRole {
    /// A top-level window.
    Window,
    /// A dialog.
    Dialog,
    /// An open menu.
    Menu,
    /// A menu bar.
    MenuBar,
    /// An entry of a menu.
    MenuItem,
    /// A toolbar.
    Toolbar,
    /// A row of tabs.
    TabList,
    /// One tab.
    Tab,
    /// A button.
    Button,
    /// A link.
    Link,
    /// A text field.
    Edit,
    /// A drop-down list.
    ComboBox,
    /// A box that can be ticked.
    CheckBox,
    /// One choice of several.
    Radio,
    /// A list.
    List,
    /// An entry of a list.
    ListItem,
    /// A tree.
    Tree,
    /// An entry of a tree.
    TreeItem,
    /// A table.
    Table,
    /// A document or web page.
    Document,
    /// A group of controls.
    Group,
    /// A plain area of a window.
    Pane,
    /// A status bar.
    StatusBar,
    /// A slider.
    Slider,
    /// Static text.
    Text,
    /// A picture.
    Image,
    /// Anything else.
    Other,
}

/// What can be done to a control without the mouse or keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlVerb {
    /// Press it, as a click would.
    Press,
    /// Replace its text.
    Fill,
    /// Switch it on or off.
    Toggle,
    /// Choose it.
    Select,
    /// Open it.
    Expand,
    /// Close it.
    Collapse,
    /// Give it the keyboard.
    Focus,
}

/// Where Hamnava learned about a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlOrigin {
    /// The app's accessibility tree.
    Tree,
    /// Text recognised on this device in the window's picture.
    RecognisedText,
}

/// One control as read from the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlNode {
    /// The system's identity.
    pub key: ControlKey,
    /// Index of the parent in [`WindowControls::nodes`].
    pub parent: Option<usize>,
    /// What kind it is.
    pub role: ControlRole,
    /// Its accessible name; untrusted.
    pub name: String,
    /// Its text or value; untrusted, and never read from a password field.
    pub value: Option<String>,
    /// The app's internal id, or empty.
    pub automation_id: String,
    /// Where it is, in physical pixels of the virtual desktop.
    pub bounds: MonitorBounds,
    /// Whether it can be used now.
    pub enabled: bool,
    /// Whether it has the keyboard.
    pub focused: bool,
    /// Whether it is a password field, or a text field that does not say.
    pub password: bool,
    /// Ticked or chosen, for controls that have such a state.
    pub checked: Option<bool>,
    /// Open or closed, for controls that have such a state.
    pub expanded: Option<bool>,
    /// What can be done to it directly.
    pub verbs: Vec<ControlVerb>,
    /// How it was found.
    pub origin: ControlOrigin,
}

/// The controls of one window, each parent before its children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowControls {
    /// Platform window identifier, as in `WindowSummary::id`.
    pub window_id: String,
    /// Window title; untrusted.
    pub title: String,
    /// Application executable stem.
    pub app: String,
    /// The controls.
    pub nodes: Vec<ControlNode>,
    /// How long the read took.
    pub read_ms: u32,
    /// Whether the read stopped at the node limit.
    pub truncated: bool,
    /// Whether only entries of the app's menus are missing. The window itself
    /// was read whole, unless `truncated` is set too.
    pub menus_cut: bool,
}

/// The control an action is meant for, checked again just before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlTarget {
    /// The window it is in.
    pub window_id: String,
    /// The system's identity.
    pub key: ControlKey,
    /// The kind it must still have.
    pub role: ControlRole,
    /// The name it must still have.
    pub name: String,
}

/// How an action ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActOutcome {
    /// Reading back proved it.
    Confirmed,
    /// It was sent; what it did is not known.
    Sent,
    /// The control cannot do this directly. Nothing was sent.
    Unsupported,
}

/// Reads and uses the controls of other apps' windows.
#[async_trait]
pub trait ControlSource: Send + Sync {
    /// Reads a window and the same app's open menus and pop-ups.
    ///
    /// # Errors
    /// Returns an error if the window is gone, is Hamnava's own, or cannot be read.
    async fn read(&self, window_id: &str) -> Result<WindowControls, PlatformError>;

    /// Reads one control of the window read last, and everything inside it.
    /// The first node is that control, without a parent.
    ///
    /// # Errors
    /// Returns an error if the control is gone or cannot be read.
    async fn read_part(
        &self,
        window_id: &str,
        key: &ControlKey,
    ) -> Result<WindowControls, PlatformError>;

    /// Does `verb` to `target` once. `text` is the new text for
    /// [`ControlVerb::Fill`].
    ///
    /// # Errors
    /// Returns an error, with nothing sent, if the target changed, is
    /// disabled, or is a password field that would be filled.
    async fn act(
        &self,
        target: &ControlTarget,
        verb: ControlVerb,
        text: Option<&str>,
    ) -> Result<ActOutcome, PlatformError>;

    /// Lines of text recognised on this device in the window's picture.
    ///
    /// # Errors
    /// Returns an error if the window cannot be captured.
    async fn recognise_text(&self, _window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
        Ok(Vec::new())
    }

    /// Whether a click at this point, in physical pixels of the virtual
    /// desktop, would go to `window_id` or to another window of the same
    /// process, such as its menu.
    ///
    /// # Errors
    /// Returns an error if the window is gone or the system cannot say. Callers
    /// must then not click.
    async fn takes_click(&self, _window_id: &str, _x: i32, _y: i32) -> Result<bool, PlatformError> {
        Err(PlatformError::Unavailable(
            "this system cannot say where a click would go".into(),
        ))
    }

    /// Whether one of Hamnava's own windows would take a click at this point,
    /// in physical pixels of the virtual desktop. Those of a second Hamnava
    /// count too; windows that let clicks through do not.
    ///
    /// # Errors
    /// Returns an error if the system cannot say. Callers must then not click.
    async fn hamnava_takes_click(&self, _x: i32, _y: i32) -> Result<bool, PlatformError> {
        Err(PlatformError::Unavailable(
            "this system cannot say where a click would go".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain;
    #[async_trait]
    impl ControlSource for Plain {
        async fn read(&self, _: &str) -> Result<WindowControls, PlatformError> {
            Err(PlatformError::Unavailable("not read".into()))
        }
        async fn read_part(
            &self,
            _: &str,
            _: &ControlKey,
        ) -> Result<WindowControls, PlatformError> {
            Err(PlatformError::Unavailable("not read".into()))
        }
        async fn act(
            &self,
            _: &ControlTarget,
            _: ControlVerb,
            _: Option<&str>,
        ) -> Result<ActOutcome, PlatformError> {
            Ok(ActOutcome::Unsupported)
        }
    }

    #[tokio::test]
    async fn a_source_that_cannot_look_never_allows_a_click() {
        assert!(Plain.takes_click("1", 0, 0).await.is_err());
        assert!(Plain.hamnava_takes_click(0, 0).await.is_err());
    }
}
