//! What macOS calls a control, and what Hamnava makes of it. Pure.
use hamnava_platform::{ControlRole, ControlVerb, MonitorBounds};

use crate::frame::Frame;
use crate::geometry::{rect_to_bounds, to_points, Display};

const SECURE_FIELD: &str = "AXSecureTextField";

/// A text attribute that may be missing for two different reasons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Field {
    Text(String),
    /// The app says there is none.
    Absent,
    /// The app could not say.
    Failed,
}

impl Field {
    pub(super) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Absent | Self::Failed => None,
        }
    }
}

pub(super) fn role(role: &str, subrole: Option<&str>, parent: Option<ControlRole>) -> ControlRole {
    match role {
        "AXWindow" if matches!(subrole, Some("AXDialog" | "AXSystemDialog")) => ControlRole::Dialog,
        "AXWindow" => ControlRole::Window,
        "AXSheet" => ControlRole::Dialog,
        "AXMenu" => ControlRole::Menu,
        "AXMenuBar" => ControlRole::MenuBar,
        "AXMenuItem" | "AXMenuBarItem" => ControlRole::MenuItem,
        "AXToolbar" => ControlRole::Toolbar,
        "AXTabGroup" => ControlRole::TabList,
        "AXButton" | "AXMenuButton" | "AXDisclosureTriangle" => ControlRole::Button,
        "AXLink" => ControlRole::Link,
        "AXTextField" | "AXTextArea" | SECURE_FIELD => ControlRole::Edit,
        "AXPopUpButton" | "AXComboBox" => ControlRole::ComboBox,
        "AXCheckBox" => ControlRole::CheckBox,
        "AXRadioButton" if parent == Some(ControlRole::TabList) => ControlRole::Tab,
        "AXRadioButton" => ControlRole::Radio,
        "AXList" => ControlRole::List,
        "AXRow" if parent == Some(ControlRole::Tree) => ControlRole::TreeItem,
        "AXRow" => ControlRole::ListItem,
        "AXOutline" => ControlRole::Tree,
        "AXTable" => ControlRole::Table,
        "AXWebArea" => ControlRole::Document,
        "AXGroup" => ControlRole::Group,
        "AXSplitGroup" | "AXScrollArea" => ControlRole::Pane,
        "AXSlider" => ControlRole::Slider,
        "AXStaticText" => ControlRole::Text,
        "AXImage" => ControlRole::Image,
        _ => ControlRole::Other,
    }
}

pub(super) fn verbs(role: &str, subrole: Option<&str>) -> Vec<ControlVerb> {
    use ControlVerb::{Collapse, Expand, Fill, Focus, Press, Select, Toggle};
    match role {
        SECURE_FIELD => vec![Focus],
        "AXTextField" | "AXTextArea" if subrole == Some(SECURE_FIELD) => vec![Focus],
        "AXTextField" | "AXTextArea" => vec![Fill, Focus],
        "AXButton" | "AXLink" | "AXMenuItem" => vec![Press],
        "AXMenuButton" | "AXPopUpButton" => vec![Press, Expand],
        "AXComboBox" => vec![Press, Fill, Expand],
        "AXMenuBarItem" | "AXDisclosureTriangle" => vec![Press, Expand, Collapse],
        "AXCheckBox" => vec![Toggle],
        "AXRow" if subrole == Some("AXOutlineRow") => vec![Select, Expand, Collapse],
        "AXRadioButton" | "AXRow" => vec![Select],
        _ => Vec::new(),
    }
}

/// Roles that people type into.
fn takes_text(role: &str) -> bool {
    matches!(role, "AXTextField" | "AXTextArea" | "AXComboBox")
}

/// Whether the control is a password field, or a text field that does not say. A
/// plain field has no subrole, so an absent one is no reason for doubt. macOS
/// turns secure input on while a password is typed, in the field with the focus.
pub(super) fn is_password(role: &str, subrole: &Field, focused: bool, secure_input: bool) -> bool {
    role == SECURE_FIELD
        || subrole.text() == Some(SECURE_FIELD)
        || (takes_text(role) && (*subrole == Field::Failed || (focused && secure_input)))
}

/// Whether to ask for the control's value at all. A link's value is an address
/// that nobody sees on the screen.
pub(super) const fn wants_value(role: ControlRole, password: bool) -> bool {
    !password
        && matches!(
            role,
            ControlRole::Edit
                | ControlRole::ComboBox
                | ControlRole::CheckBox
                | ControlRole::Radio
                | ControlRole::Tab
                | ControlRole::Slider
                | ControlRole::Text
        )
}

/// Whether a menu entry has the shortcut Cmd+Q, alone or with other keys.
/// Hamnava does not press that, so it does not offer the entry either.
pub(super) fn quits(key: Option<&str>, modifiers: Option<i32>) -> bool {
    /// `kAXMenuItemModifierNoCommand`.
    const NO_COMMAND: i32 = 1 << 3;
    key.is_some_and(|key| key.eq_ignore_ascii_case("q"))
        && modifiers.unwrap_or_default() & NO_COMMAND == 0
}

/// Programs that show permission prompts, password prompts and the lock screen.
/// Hamnava neither reads nor uses them.
///
/// ASSUMPTION, question 8 of `docs/notes/mac-live-checks.md`: this list is from
/// documents, not from a Mac.
const SYSTEM_PROMPTS: [&str; 8] = [
    "SecurityAgent",
    "loginwindow",
    "coreauthd",
    "coreautha",
    "LocalAuthenticationRemoteService",
    "CoreServicesUIAgent",
    "UserNotificationCenter",
    "universalAccessAuthWarn",
];

pub(super) fn is_system_prompt(program: &str) -> bool {
    SYSTEM_PROMPTS.contains(&program)
}

/// Whether the app with this bundle id is a browser built on Chromium. Their
/// other channels and the apps they install have longer ids.
pub(super) fn is_chromium(bundle_id: &str) -> bool {
    [
        "com.google.Chrome",
        "org.chromium.Chromium",
        "com.microsoft.edgemac",
        "com.brave.Browser",
        "com.vivaldi.Vivaldi",
        "com.operasoftware.Opera",
        "company.thebrowser.Browser",
    ]
    .iter()
    .any(|known| {
        bundle_id
            .strip_prefix(known)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })
}

/// Where a control is, in pixels. Width and height are 0 when it has no place
/// that a click is sure to reach: none at all, or one whose pixel two displays of
/// different scale share.
pub(super) fn bounds(displays: &[Display], frame: Option<Frame>) -> MonitorBounds {
    let nowhere = MonitorBounds {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };
    let Some(place) =
        frame.and_then(|frame| rect_to_bounds(displays, frame.x, frame.y, frame.w, frame.h))
    else {
        return nowhere;
    };
    let middle = |start: i32, size: u32| start.saturating_add_unsigned(size / 2);
    let (x, y) = (middle(place.x, place.width), middle(place.y, place.height));
    if to_points(displays, x, y).is_some() {
        place
    } else {
        MonitorBounds {
            width: 0,
            height: 0,
            ..place
        }
    }
}

/// How often a waking app is read, the first read included.
pub(super) const WAKE_READS: u32 = 8;

/// Decides when a waking app has shown all its controls.
pub(super) struct WakeWatch {
    chromium: bool,
    last: Option<usize>,
    reads: u32,
    awake: bool,
}

impl WakeWatch {
    pub(super) const fn new(chromium: bool) -> Self {
        Self {
            chromium,
            last: None,
            reads: 0,
            awake: false,
        }
    }

    /// Takes one more read: true after two equal counts in a row, or when enough
    /// reads were made. A browser that still sleeps gives equal counts too, so it
    /// also has to show a page.
    pub(super) fn settled(&mut self, count: usize, page_ready: bool) -> bool {
        self.reads = self.reads.saturating_add(1);
        let same = self.last.replace(count) == Some(count);
        self.awake = same && (page_ready || !self.chromium);
        self.awake || self.reads >= WAKE_READS
    }

    /// Whether the last read showed everything, and not only ended the wait.
    pub(super) const fn awake(&self) -> bool {
        self.awake
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Display;

    #[test]
    fn mac_roles_map_to_control_roles() {
        for (name, subrole, expected) in [
            ("AXWindow", None, ControlRole::Window),
            ("AXWindow", Some("AXStandardWindow"), ControlRole::Window),
            ("AXWindow", Some("AXDialog"), ControlRole::Dialog),
            ("AXWindow", Some("AXSystemDialog"), ControlRole::Dialog),
            ("AXSheet", None, ControlRole::Dialog),
            ("AXButton", Some("AXCloseButton"), ControlRole::Button),
            ("AXMenuButton", None, ControlRole::Button),
            ("AXDisclosureTriangle", None, ControlRole::Button),
            ("AXPopUpButton", None, ControlRole::ComboBox),
            ("AXComboBox", None, ControlRole::ComboBox),
            ("AXTextField", Some("AXSearchField"), ControlRole::Edit),
            ("AXTextArea", None, ControlRole::Edit),
            ("AXCheckBox", Some("AXSwitch"), ControlRole::CheckBox),
            ("AXMenu", None, ControlRole::Menu),
            ("AXWebArea", None, ControlRole::Document),
            ("AXStaticText", None, ControlRole::Text),
            ("AXGroup", None, ControlRole::Group),
            ("AXScrollArea", None, ControlRole::Pane),
            ("AXSomethingNew", None, ControlRole::Other),
            ("", None, ControlRole::Other),
        ] {
            assert_eq!(role(name, subrole, None), expected, "{name} {subrole:?}");
        }
        let row = |parent| role("AXRow", Some("AXOutlineRow"), Some(parent));
        assert_eq!(row(ControlRole::Tree), ControlRole::TreeItem);
        assert_eq!(row(ControlRole::Table), ControlRole::ListItem);
    }

    #[test]
    fn a_radio_in_a_tab_group_is_a_tab() {
        let radio = |parent| role("AXRadioButton", None, parent);
        assert_eq!(radio(Some(ControlRole::TabList)), ControlRole::Tab);
        assert_eq!(radio(Some(ControlRole::Group)), ControlRole::Radio);
        assert_eq!(radio(None), ControlRole::Radio);
    }

    #[test]
    fn verbs_follow_the_table() {
        use ControlVerb::{Collapse, Expand, Fill, Focus, Press, Select, Toggle};
        for (name, subrole, expected) in [
            ("AXButton", None, vec![Press]),
            ("AXLink", None, vec![Press]),
            ("AXPopUpButton", None, vec![Press, Expand]),
            ("AXComboBox", None, vec![Press, Fill, Expand]),
            ("AXDisclosureTriangle", None, vec![Press, Expand, Collapse]),
            ("AXTextField", None, vec![Fill, Focus]),
            ("AXTextField", Some("AXSecureTextField"), vec![Focus]),
            ("AXCheckBox", None, vec![Toggle]),
            ("AXRadioButton", None, vec![Select]),
            ("AXRow", None, vec![Select]),
            (
                "AXRow",
                Some("AXOutlineRow"),
                vec![Select, Expand, Collapse],
            ),
            ("AXMenuItem", None, vec![Press]),
            ("AXStaticText", None, vec![]),
            ("AXSlider", None, vec![]),
        ] {
            assert_eq!(verbs(name, subrole), expected, "{name} {subrole:?}");
        }
    }

    fn says(text: &str) -> Field {
        Field::Text(text.into())
    }

    #[test]
    fn a_plain_field_without_a_subrole_is_not_a_password() {
        for name in ["AXTextField", "AXTextArea", "AXComboBox"] {
            assert!(!is_password(name, &Field::Absent, false, false), "{name}");
            assert!(!is_password(name, &Field::Absent, true, false), "{name}");
        }
        assert!(!is_password(
            "AXTextField",
            &says("AXSearchField"),
            true,
            false
        ));
    }

    #[test]
    fn a_secret_or_unsure_field_is_a_password() {
        assert!(is_password(
            "AXTextField",
            &says("AXSecureTextField"),
            false,
            false
        ));
        assert!(is_password(
            "AXSecureTextField",
            &Field::Absent,
            false,
            false
        ));
        // Whatever it says it is.
        assert!(is_password(
            "AXGroup",
            &says("AXSecureTextField"),
            false,
            false
        ));
        assert!(is_password("AXTextField", &Field::Failed, false, false));
        assert!(!is_password("AXButton", &Field::Failed, false, false));
    }

    #[test]
    fn a_focused_field_under_secure_input_is_a_password() {
        assert!(is_password("AXTextField", &Field::Absent, true, true));
        assert!(!is_password("AXTextField", &Field::Absent, false, true));
        assert!(!is_password("AXButton", &Field::Absent, true, true));
    }

    #[test]
    fn a_password_or_unsure_field_gets_no_value_request() {
        for role in [ControlRole::Edit, ControlRole::ComboBox, ControlRole::Text] {
            assert!(wants_value(role, false));
            assert!(!wants_value(role, true));
        }
        for role in [ControlRole::Link, ControlRole::Document, ControlRole::Other] {
            assert!(!wants_value(role, false), "{role:?}");
        }
    }

    #[test]
    fn a_sleeping_browser_does_not_settle_on_equal_counts() {
        let mut browser = WakeWatch::new(true);
        assert!(!browser.settled(12, false));
        assert!(!browser.settled(12, false));
        assert!(!browser.settled(300, true));
        assert!(browser.settled(300, true));
        assert!(browser.awake());
        let mut app = WakeWatch::new(false);
        assert!(!app.settled(12, false));
        assert!(app.settled(12, false));
        assert!(app.awake());
    }

    #[test]
    fn the_wake_gives_up_after_eight_reads() {
        let mut browser = WakeWatch::new(true);
        for read in 1..WAKE_READS {
            assert!(!browser.settled(12, false), "{read}");
        }
        assert!(browser.settled(12, false));
        assert!(!browser.awake(), "the next read has to try again");
    }

    #[test]
    fn quit_is_known_by_its_shortcut() {
        assert!(quits(Some("Q"), Some(0)));
        assert!(quits(Some("q"), None));
        assert!(quits(Some("Q"), Some(2)), "Quit and Keep Windows");
        // Bit 3: a shortcut without the Command key.
        assert!(!quits(Some("Q"), Some(8)));
        assert!(!quits(Some("W"), Some(0)));
        assert!(!quits(None, Some(0)));
    }

    #[test]
    fn a_pixel_two_displays_share_has_no_place_to_click() {
        let display = |id, x, width, scale| Display {
            id,
            origin: (x, 0.0),
            size: (width, 900.0),
            scale,
        };
        let displays = [
            display(1, 0.0, 1440.0, 2.0),
            display(2, 1440.0, 1920.0, 1.0),
        ];
        let at = |x| {
            let frame = Frame {
                x,
                y: 10.0,
                w: 20.0,
                h: 10.0,
            };
            bounds(&displays, Some(frame))
        };
        assert_eq!((at(100.0).width, at(100.0).x), (40, 200));
        assert_eq!((at(1000.0).width, at(1000.0).height), (0, 0));
        assert_eq!(at(9000.0).width, 0);
        assert_eq!(bounds(&displays, None).width, 0);
    }

    #[test]
    fn browsers_are_known_with_their_channels_and_apps() {
        for id in [
            "com.google.Chrome",
            "com.google.Chrome.canary",
            "com.google.Chrome.app.abc",
            "company.thebrowser.Browser",
        ] {
            assert!(is_chromium(id), "{id}");
        }
        for id in ["com.apple.Safari", "com.google.ChromeRemoteDesktop", ""] {
            assert!(!is_chromium(id), "{id}");
        }
    }

    #[test]
    fn system_prompts_are_known_by_name() {
        assert!(is_system_prompt("SecurityAgent"));
        assert!(is_system_prompt("loginwindow"));
        assert!(!is_system_prompt("TextEdit"));
        assert!(!is_system_prompt(""));
    }
}
