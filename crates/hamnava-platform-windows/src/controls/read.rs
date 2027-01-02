//! Reads a window's controls, and wakes apps that show them only when asked.
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    time::{Duration, Instant},
};

use hamnava_platform::worker::Caller;
use hamnava_platform::{
    ControlKey, ControlNode, ControlOrigin, ControlRole, ControlVerb, MonitorBounds, PlatformError,
    WindowControls,
};
#[allow(clippy::wildcard_imports)] // Mostly constants named UIA_*.
use windows::Win32::UI::Accessibility::*;
use windows::{
    core::{BSTR, VARIANT},
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        },
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, BOOL, FILETIME, HWND as RawWindow, LPARAM, RECT as RawRect},
    System::Threading::{
        GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    },
    UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetWindow, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
    },
};

use super::row::{rows, Print, Row, Value};
use crate::input_safety::{password_flag, runtime_id, Apartment};

/// The most controls one read visits.
const MAX_NODES: usize = 5_000;
/// Reads of a waking window, one per [`WAKE_TICK`].
const WAKE_READS: u32 = 8;
const WAKE_TICK: Duration = Duration::from_millis(250);
/// Fewer usable controls than this may mean the app has not shown them yet.
const SPARSE: usize = 5;
/// Values are fetched one by one, in about 1.5 ms each, so both their number
/// and time are bounded. One search for all of them took just as long.
const MAX_VALUES: usize = 200;
const VALUE_TIME: Duration = Duration::from_millis(500);
/// Characters kept of one name or value: as much as one fill may write.
const MAX_TEXT: usize = 5_000;

pub(super) fn unavailable(reason: impl Into<String>) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

/// The step and code only: an app may put its own text in an error message.
pub(super) fn failed(step: &str, error: &windows::core::Error) -> PlatformError {
    unavailable(format!("{step} ({:#010x})", error.code().0))
}

/// Whether a window may be holding its controls back.
pub(super) fn needs_wake(class: &str, usable: usize) -> bool {
    chromium(class) || usable < SPARSE
}

fn chromium(class: &str) -> bool {
    class.starts_with("Chrome_WidgetWin")
}

/// Whether these verbs make a control one the agent can use.
fn usable(verbs: &[ControlVerb]) -> bool {
    verbs.iter().any(|verb| *verb != ControlVerb::Focus)
}

fn count_usable(nodes: &[ControlNode]) -> usize {
    nodes.iter().filter(|node| usable(&node.verbs)).count()
}

/// Whether a web page has shown more than its empty frame.
fn shows_page(nodes: &[ControlNode]) -> bool {
    nodes
        .iter()
        .filter_map(|node| nodes.get(node.parent?))
        .any(|parent| parent.role == ControlRole::Document)
}

/// Decides when a waking window has shown all its controls.
pub(super) struct WakeWatch {
    last: usize,
    /// The count of a page that still sleeps. Chromium takes a second or
    /// more to build its controls, so seeing this again does not mean it is done.
    asleep: Option<usize>,
    reads: u32,
}

impl WakeWatch {
    /// `first` is the count before the wake.
    const fn new(first: usize, asleep: bool) -> Self {
        Self {
            last: first,
            asleep: if asleep { Some(first) } else { None },
            reads: 0,
        }
    }

    /// Takes the count of one more read: true after two equal counts in a row,
    /// or when enough reads were made.
    pub(super) fn settled(&mut self, count: usize) -> bool {
        self.reads = self.reads.saturating_add(1);
        let same = std::mem::replace(&mut self.last, count) == count;
        (same && self.asleep != Some(count)) || self.reads >= WAKE_READS
    }
}

/// What one element says about itself, without its texts.
#[allow(clippy::struct_excessive_bools)] // One per pattern the system reports.
#[derive(Default)]
struct Facts {
    kind: UIA_CONTROLTYPE_ID,
    dialog: bool,
    /// It is shown by a browser, also by one that is a part of another app.
    browser: bool,
    /// None when the app does not report it.
    password: Option<bool>,
    invoke: bool,
    value: bool,
    read_only: bool,
    toggle: Option<ToggleState>,
    selected: Option<bool>,
    expand: Option<ExpandCollapseState>,
    focusable: bool,
}

impl Facts {
    #[allow(non_upper_case_globals)] // The system's own constant names.
    const fn role(&self) -> ControlRole {
        match self.kind {
            UIA_WindowControlTypeId
            | UIA_PaneControlTypeId
            | UIA_GroupControlTypeId
            | UIA_CustomControlTypeId
                if self.dialog =>
            {
                ControlRole::Dialog
            }
            UIA_WindowControlTypeId => ControlRole::Window,
            UIA_PaneControlTypeId => ControlRole::Pane,
            UIA_GroupControlTypeId | UIA_HeaderControlTypeId => ControlRole::Group,
            UIA_MenuControlTypeId => ControlRole::Menu,
            UIA_MenuBarControlTypeId => ControlRole::MenuBar,
            UIA_MenuItemControlTypeId => ControlRole::MenuItem,
            UIA_ToolBarControlTypeId | UIA_AppBarControlTypeId => ControlRole::Toolbar,
            UIA_TabControlTypeId => ControlRole::TabList,
            UIA_TabItemControlTypeId => ControlRole::Tab,
            UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => ControlRole::Button,
            UIA_HyperlinkControlTypeId => ControlRole::Link,
            UIA_EditControlTypeId => ControlRole::Edit,
            UIA_ComboBoxControlTypeId => ControlRole::ComboBox,
            UIA_CheckBoxControlTypeId => ControlRole::CheckBox,
            UIA_RadioButtonControlTypeId => ControlRole::Radio,
            UIA_ListControlTypeId => ControlRole::List,
            UIA_ListItemControlTypeId | UIA_DataItemControlTypeId => ControlRole::ListItem,
            UIA_TreeControlTypeId => ControlRole::Tree,
            UIA_TreeItemControlTypeId => ControlRole::TreeItem,
            UIA_TableControlTypeId | UIA_DataGridControlTypeId => ControlRole::Table,
            UIA_DocumentControlTypeId => ControlRole::Document,
            UIA_StatusBarControlTypeId => ControlRole::StatusBar,
            UIA_SliderControlTypeId => ControlRole::Slider,
            UIA_TextControlTypeId => ControlRole::Text,
            UIA_ImageControlTypeId => ControlRole::Image,
            _ => ControlRole::Other,
        }
    }

    /// A text field that does not say counts as one.
    fn is_password(&self) -> bool {
        self.password
            .unwrap_or_else(|| self.kind == UIA_EditControlTypeId)
    }

    /// In a web page the name of a link is its text, and its value is only the
    /// address. A page can have hundreds of them, and each value is a request.
    fn is_web_link(&self) -> bool {
        self.browser && self.kind == UIA_HyperlinkControlTypeId
    }

    /// Only when the app said it is no password.
    fn may_read_value(&self) -> bool {
        self.value && self.password == Some(false) && !self.is_web_link()
    }

    /// What a row knows of the value before it is read. The value of a tick box
    /// only says whether it is ticked, and ticking it makes no other row. Two rows
    /// of a web page that differ only in the address of a link are not told
    /// apart.
    fn row_value(&self) -> Value {
        if !self.value || self.is_web_link() {
            Value::Without
        } else if !self.may_read_value() {
            Value::Closed
        } else if self.kind == UIA_CheckBoxControlTypeId {
            Value::Without
        } else {
            Value::Unread
        }
    }

    fn verbs(&self) -> Vec<ControlVerb> {
        let opens = self
            .expand
            .is_some_and(|state| state != ExpandCollapseState_LeafNode);
        [
            (self.invoke, ControlVerb::Press),
            (
                self.value && !self.read_only && self.password == Some(false),
                ControlVerb::Fill,
            ),
            (self.toggle.is_some(), ControlVerb::Toggle),
            (self.selected.is_some(), ControlVerb::Select),
            (opens, ControlVerb::Expand),
            (opens, ControlVerb::Collapse),
            (self.focusable, ControlVerb::Focus),
        ]
        .into_iter()
        .filter_map(|(offered, verb)| offered.then_some(verb))
        .collect()
    }

    fn checked(&self) -> Option<bool> {
        if let Some(state) = self.toggle {
            return (state != ToggleState_Indeterminate).then_some(state == ToggleState_On);
        }
        self.selected.filter(|_| {
            matches!(
                self.role(),
                ControlRole::Radio
                    | ControlRole::Tab
                    | ControlRole::ListItem
                    | ControlRole::TreeItem
            )
        })
    }

    fn expanded(&self) -> Option<bool> {
        self.expand
            .filter(|state| *state != ExpandCollapseState_LeafNode)
            .map(|state| state != ExpandCollapseState_Collapsed)
    }
}

/// One element, read from what one request cached.
pub(super) struct Seen {
    pub(super) node: ControlNode,
    /// The app says that this is no password field.
    pub(super) no_password: bool,
    pub(super) may_read_value: bool,
    pub(super) row_value: Value,
}

/// The value as the map may have it. Nobody sees the address of a link on the
/// screen, but some tables keep the text of a link here.
fn shown(role: ControlRole, text: String) -> Option<String> {
    (role != ControlRole::Link || !is_address(&text)).then(|| capped(text))
}

/// Whether the text is an address. Only these beginnings count without a `//`,
/// as a person's text can look like one too: "INV:1001".
fn is_address(text: &str) -> bool {
    const BEGINNINGS: [&str; 7] = [
        "www.",
        "mailto:",
        "tel:",
        "javascript:",
        "file:",
        "data:",
        "about:",
    ];
    let begins = |with: &str| {
        let start = text.trim_start().get(..with.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(with))
    };
    text.contains("://") || BEGINNINGS.into_iter().any(begins)
}

fn capped(text: String) -> String {
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => text.get(..end).unwrap_or_default().to_owned(),
        None => text,
    }
}

fn bounds(rect: RECT) -> MonitorBounds {
    MonitorBounds {
        x: rect.left,
        y: rect.top,
        width: u32::try_from(rect.right.saturating_sub(rect.left)).unwrap_or(0),
        height: u32::try_from(rect.bottom.saturating_sub(rect.top)).unwrap_or(0),
    }
}

fn cached(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> Option<VARIANT> {
    // SAFETY: live element; the value is an owned VARIANT. `true` keeps "not
    // reported" apart from a default the system would make up.
    unsafe { element.GetCachedPropertyValueEx(property, true) }.ok()
}

fn flag(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> Option<bool> {
    cached(element, property).and_then(|value| password_flag(&value).ok())
}

fn number(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> Option<i32> {
    cached(element, property).and_then(|value| i32::try_from(&value).ok())
}

/// Everything a request caches. The value is missing on purpose: asking for it
/// here would bring passwords into this process before we know what they are.
const CACHED: [UIA_PROPERTY_ID; 20] = [
    UIA_NamePropertyId,
    UIA_ControlTypePropertyId,
    UIA_ClassNamePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_ProcessIdPropertyId,
    UIA_IsEnabledPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsKeyboardFocusablePropertyId,
    UIA_IsPasswordPropertyId,
    UIA_IsDialogPropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
];

/// Makes identities for what the system gives none, such as the rows of an old
/// Win32 list, in one read. A plain position would hand the identity of a row to
/// its neighbour when the list scrolls.
#[derive(Default)]
pub(super) struct Places(HashMap<Vec<i32>, i32>);

impl Places {
    /// The parent's key, what the control is, and its number among the equal
    /// ones below the same parent.
    pub(super) fn key(&mut self, parent: Option<&ControlKey>, node: &ControlNode) -> ControlKey {
        let mut key = parent.map_or_else(Vec::new, |parent| parent.0.clone());
        key.extend(mark(node));
        let equal = self.0.entry(key.clone()).or_default();
        key.push(*equal);
        *equal = equal.saturating_add(1);
        ControlKey(key)
    }
}

/// Kind, internal id and name as numbers, after one that no system identity
/// holds. Equal in every read of this process.
fn mark(node: &ControlNode) -> [i32; 4] {
    let mut hasher = DefaultHasher::new();
    (&node.automation_id, &node.name).hash(&mut hasher);
    let hash = hasher.finish();
    let half = |bits: u64| {
        let bits = u32::try_from(bits & u64::from(u32::MAX)).unwrap_or(0);
        i32::from_ne_bytes(bits.to_ne_bytes())
    };
    [i32::MIN, node.role as i32, half(hash >> 32), half(hash)]
}

/// The key of a window without a system identity: its handle.
fn window_key(window: RawWindow) -> ControlKey {
    let handle = i32::try_from(window as usize).unwrap_or(i32::MAX);
    ControlKey(vec![i32::MIN, handle])
}

/// Whether `node`, which the system gives no identity, is still what `key` was
/// made for. The live element of a row is only its position in the list.
pub(super) fn fits(key: &ControlKey, node: &ControlNode) -> bool {
    match key.0.as_slice() {
        [i32::MIN, _handle] => true,
        [made_for @ .., _number] => made_for.ends_with(&mark(node)),
        [] => false,
    }
}

/// Reads an element that was fetched with one of the client's requests. Its key
/// is empty when the system gives it none.
pub(super) fn describe(element: &IUIAutomationElement) -> windows::core::Result<Seen> {
    let key = ControlKey(runtime_id(element).unwrap_or_default());
    let has = |property| flag(element, property).unwrap_or(false);
    // SAFETY: live element; every property below was cached with it.
    let (kind, class, name, automation_id, rect, enabled, focused) = unsafe {
        (
            element.CachedControlType()?,
            element.CachedClassName().unwrap_or_default(),
            element.CachedName().unwrap_or_default(),
            element.CachedAutomationId().unwrap_or_default(),
            element.CachedBoundingRectangle().unwrap_or_default(),
            element.CachedIsEnabled()?.as_bool(),
            // A row of a `WinForms` grid answers this with a text.
            element
                .CachedHasKeyboardFocus()
                .is_ok_and(windows::Win32::Foundation::BOOL::as_bool),
        )
    };
    // SAFETY: as above. Chromium says "Chrome" in every app that it is a part of.
    let browser = unsafe { element.CachedFrameworkId() }
        .is_ok_and(|name| name == "Chrome" || name == "Gecko");
    let facts = Facts {
        kind,
        dialog: has(UIA_IsDialogPropertyId) || class == "#32770",
        browser,
        password: flag(element, UIA_IsPasswordPropertyId),
        invoke: has(UIA_IsInvokePatternAvailablePropertyId),
        // A title bar offers its title as text to change, which does nothing.
        value: has(UIA_IsValuePatternAvailablePropertyId) && kind != UIA_TitleBarControlTypeId,
        // Not reported means we cannot promise that a fill works.
        read_only: flag(element, UIA_ValueIsReadOnlyPropertyId).unwrap_or(true),
        toggle: has(UIA_IsTogglePatternAvailablePropertyId).then(|| {
            number(element, UIA_ToggleToggleStatePropertyId)
                .map_or(ToggleState_Indeterminate, ToggleState)
        }),
        selected: has(UIA_IsSelectionItemPatternAvailablePropertyId)
            .then(|| has(UIA_SelectionItemIsSelectedPropertyId)),
        expand: has(UIA_IsExpandCollapsePatternAvailablePropertyId)
            .then(|| number(element, UIA_ExpandCollapseExpandCollapseStatePropertyId))
            .flatten()
            .map(ExpandCollapseState),
        focusable: has(UIA_IsKeyboardFocusablePropertyId),
    };
    Ok(Seen {
        no_password: facts.password == Some(false),
        may_read_value: facts.may_read_value(),
        row_value: facts.row_value(),
        node: ControlNode {
            key,
            parent: None,
            role: facts.role(),
            name: capped(name.to_string()),
            value: None,
            automation_id: capped(automation_id.to_string()),
            bounds: bounds(rect),
            enabled,
            focused,
            password: facts.is_password(),
            checked: facts.checked(),
            expanded: facts.expanded(),
            verbs: facts.verbs(),
            origin: ControlOrigin::Tree,
        },
    })
}

/// A window another app shows.
struct Target {
    id: String,
    window: RawWindow,
    pid: u32,
    /// When the process started, because process ids are used again.
    started: u64,
    class: String,
    title: String,
    app: String,
}

impl Target {
    fn open(id: &str) -> Result<Self, PlatformError> {
        let window =
            id.parse::<usize>()
                .map_err(|_| unavailable("invalid window identifier"))? as RawWindow;
        let pid = process_of(window);
        if pid == 0 {
            return Err(unavailable("the window is gone"));
        }
        if pid == std::process::id() {
            return Err(unavailable("Hamnava does not read its own windows"));
        }
        let mut title = vec![0_u16; 4096];
        // SAFETY: the API validates the handle; title holds 4096 writable units.
        let length = unsafe { GetWindowTextW(window, title.as_mut_ptr(), 4096) };
        let (app, started) = process(pid);
        Ok(Self {
            id: id.to_owned(),
            window,
            pid,
            started,
            class: class_of(window),
            title: text(&title, length),
            app,
        })
    }
}

fn text(units: &[u16], length: i32) -> String {
    String::from_utf16_lossy(
        units
            .get(..usize::try_from(length).unwrap_or(0))
            .unwrap_or_default(),
    )
}

pub(super) fn process_of(window: RawWindow) -> u32 {
    let mut pid = 0;
    // SAFETY: the API validates the handle; pid is writable.
    unsafe { GetWindowThreadProcessId(window, &raw mut pid) };
    pid
}

/// The top left corner of a window.
pub(super) fn corner_of(window: RawWindow) -> Result<(i32, i32), PlatformError> {
    let mut rect = RawRect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the API validates the handle; rect is writable.
    if unsafe { GetWindowRect(window, &raw mut rect) } == 0 {
        return Err(unavailable("the window is gone"));
    }
    Ok((rect.left, rect.top))
}

fn class_of(window: RawWindow) -> String {
    let mut class = [0_u16; 256];
    // SAFETY: the API validates the handle; class holds 256 writable units.
    let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), 256) };
    text(&class, length)
}

/// Executable stem and start time; empty and 0 when Windows does not tell.
fn process(pid: u32) -> (String, u64) {
    // SAFETY: OpenProcess validates pid and asks for read-only query rights.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return (String::new(), 0);
    }
    let mut path = vec![0_u16; 32768];
    let mut length = 32768;
    let empty = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let [mut created, mut exited, mut kernel, mut user] = [empty; 4];
    // SAFETY: process is live and owned, closed exactly once; path is length
    // writable units, and every other pointer is to live writable storage.
    let (named, timed) = unsafe {
        let named = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &raw mut length) != 0;
        let timed = GetProcessTimes(
            process,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        ) != 0;
        CloseHandle(process);
        (named, timed)
    };
    let app = if named {
        std::path::Path::new(&text(&path, i32::try_from(length).unwrap_or(0)))
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned())
    } else {
        String::new()
    };
    let started = if timed {
        u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime)
    } else {
        0
    };
    (app, started)
}

unsafe extern "system" fn collect(window: RawWindow, data: LPARAM) -> BOOL {
    // SAFETY: data points to the Vec exclusively borrowed for this synchronous
    // enumeration; the handle is only stored.
    unsafe { (*(data as *mut Vec<RawWindow>)).push(window) };
    1
}

/// Visible menus of the same app, and its windows opened by this one.
fn popups(target: &Target) -> Vec<RawWindow> {
    let mut windows: Vec<RawWindow> = Vec::new();
    // SAFETY: the Vec is exclusively borrowed and outlives the synchronous call.
    unsafe { EnumWindows(Some(collect), (&raw mut windows) as LPARAM) };
    windows.retain(|&window| {
        // SAFETY: no pointers; both APIs validate the handle.
        let (visible, owner) =
            unsafe { (IsWindowVisible(window) != 0, GetWindow(window, GW_OWNER)) };
        window != target.window
            && visible
            && process_of(window) == target.pid
            && (owner == target.window || class_of(window) == "#32768")
    });
    windows
}

/// Parts of a window drawn by Chromium, in a browser, Electron app or web view.
fn chromium_parts(window: RawWindow) -> Vec<RawWindow> {
    let mut windows: Vec<RawWindow> = Vec::new();
    // SAFETY: the API validates the handle; the Vec is exclusively borrowed and
    // outlives the synchronous call.
    unsafe { EnumChildWindows(window, Some(collect), (&raw mut windows) as LPARAM) };
    windows.retain(|&window| class_of(window).starts_with("Chrome_"));
    windows
}

/// UI Automation on the worker's thread.
pub(super) struct Client {
    automation: IUIAutomation2,
    /// A control and everything inside it.
    subtree: IUIAutomationCacheRequest,
    /// One control, on or off the screen.
    pub(super) single: IUIAutomationCacheRequest,
    /// One control's value.
    value: IUIAutomationCacheRequest,
    /// Leads from a control to the ones it is in.
    walker: IUIAutomationTreeWalker,
    /// The same, with what apps hide as unimportant.
    pub(super) raw: IUIAutomationTreeWalker,
    /// Matches only what is no password field.
    no_password: IUIAutomationCondition,
    /// Last, so that COM is left after every interface is gone.
    _apartment: Apartment,
}

impl Client {
    fn open() -> windows::core::Result<Self> {
        // SAFETY: first COM use of the worker's thread; failure makes no guard.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let apartment = Apartment;
        // SAFETY: in-process UI Automation class in the initialized MTA. All
        // interfaces are owned, and the deadlines bound every cross-process call.
        unsafe {
            let automation: IUIAutomation2 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(500)?;
            automation.SetTransactionTimeout(1500)?;
            // Otherwise every action first moves the keyboard to its control, and
            // waits two seconds when Windows does not allow that.
            automation.SetAutoSetFocus(false)?;
            // A new request covers one element.
            let single = automation.CreateCacheRequest()?;
            for property in CACHED {
                single.AddProperty(property)?;
            }
            single.AddProperty(UIA_FrameworkIdPropertyId)?;
            let subtree = single.Clone()?;
            // What is off the screen stays in the app: on a long page that is
            // nearly everything, and sending it is what takes the time.
            let shown = automation.CreateAndCondition(
                &automation.ControlViewCondition()?,
                &automation
                    .CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?,
            )?;
            subtree.SetTreeFilter(&shown)?;
            subtree.SetTreeScope(TreeScope_Subtree)?;
            single.AddProperty(UIA_NativeWindowHandlePropertyId)?;
            let value = automation.CreateCacheRequest()?;
            value.AddProperty(UIA_ValueValuePropertyId)?;
            let walker = automation.ControlViewWalker()?;
            let raw = automation.RawViewWalker()?;
            let no_password = automation
                .CreatePropertyCondition(UIA_IsPasswordPropertyId, &VARIANT::from(false))?;
            Ok(Self {
                automation,
                subtree,
                single,
                value,
                walker,
                raw,
                no_password,
                _apartment: apartment,
            })
        }
    }

    fn window(&self, window: RawWindow) -> windows::core::Result<IUIAutomationElement> {
        // SAFETY: live interfaces; UI Automation validates the window handle.
        unsafe {
            self.automation
                .ElementFromHandleBuildCache(HWND(window as isize), &self.subtree)
        }
    }

    /// The controls on the screen in a window and its pop-ups.
    fn snapshot(&self, target: &Target) -> Result<Snapshot, PlatformError> {
        let mut snapshot = Snapshot::default();
        let root = self
            .window(target.window)
            .map_err(|error| failed("the window could not be read", &error))?;
        snapshot.add(root, window_key(target.window));
        for popup in popups(target) {
            // One that closed meanwhile is no reason to lose the window.
            if let Ok(root) = self.window(popup) {
                snapshot.add(root, window_key(popup));
            }
        }
        if snapshot.nodes.is_empty() {
            return Err(unavailable("the window shows no controls"));
        }
        Ok(snapshot)
    }

    /// The controls around this one, nearest first, each with its properties. An
    /// app that does not answer ends it with an error.
    pub(super) fn above(
        &self,
        element: &IUIAutomationElement,
    ) -> impl Iterator<Item = windows::core::Result<IUIAutomationElement>> + '_ {
        let up = |element: &IUIAutomationElement| {
            // SAFETY: live interfaces; the result is a new element with its cache.
            let parent = unsafe {
                self.walker
                    .GetParentElementBuildCache(element, &self.single)
            };
            match parent {
                // Nothing above comes back as an error with a success code.
                Err(error) if error.code().is_ok() => None,
                parent => Some(parent),
            }
        };
        std::iter::successors(up(element), move |last| up(last.as_ref().ok()?))
    }

    /// A control and what is in it now, on the screen, without values.
    pub(super) fn inside(
        &self,
        element: &IUIAutomationElement,
        key: &ControlKey,
    ) -> windows::core::Result<Snapshot> {
        // SAFETY: live interfaces; the result is a new element with its cache.
        let root = unsafe { element.BuildUpdatedCache(&self.subtree)? };
        let mut part = Snapshot::default();
        part.add(root, key.clone());
        Ok(part)
    }

    /// The whole text of a control already known to be no password field, if it
    /// has one. The system checks that again in the same request that fetches it.
    pub(super) fn value(
        &self,
        element: &IUIAutomationElement,
    ) -> windows::core::Result<Option<String>> {
        // SAFETY: live interfaces; no match is an error and ends here.
        let found = unsafe {
            element.FindFirstBuildCache(TreeScope_Element, &self.no_password, &self.value)?
        };
        let value = cached(&found, UIA_ValueValuePropertyId);
        Ok(value.and_then(|value| Some(BSTR::try_from(&value).ok()?.to_string())))
    }
}

/// The controls of one read, with their live elements.
#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) nodes: Vec<ControlNode>,
    /// What the rows need to know of the value of each node.
    pub(super) values: Vec<Value>,
    elements: HashMap<ControlKey, IUIAutomationElement>,
    /// Nodes whose value may be read.
    valued: Vec<usize>,
    places: Places,
    visited: usize,
    truncated: bool,
}

impl Snapshot {
    /// Adds a cached subtree, parent before children and in the app's order. The
    /// request left out what is off the screen. `place` names the root when the
    /// system does not.
    fn add(&mut self, root: IUIAutomationElement, place: ControlKey) {
        let mut waiting = vec![(root, None)];
        let mut root_key = Some(place);
        while let Some((element, mut parent)) = waiting.pop() {
            if self.visited >= MAX_NODES {
                self.truncated = true;
                return;
            }
            self.visited += 1;
            // An element that cannot be read is left out; its children stay.
            let mut hidden = false;
            let root_key = root_key.take();
            if let Ok(mut seen) = describe(&element) {
                if seen.node.key.0.is_empty() {
                    let above = parent.and_then(|index: usize| self.nodes.get(index));
                    seen.node.key = root_key.unwrap_or_else(|| {
                        self.places.key(above.map(|node| &node.key), &seen.node)
                    });
                }
                // Seen before: a pop-up the app also lists inside its window.
                if self.elements.contains_key(&seen.node.key) {
                    continue;
                }
                hidden = seen.node.password;
                let index = self.nodes.len();
                if seen.may_read_value {
                    self.valued.push(index);
                }
                self.values.push(seen.row_value);
                self.elements.insert(seen.node.key.clone(), element.clone());
                self.nodes.push(ControlNode {
                    parent,
                    ..seen.node
                });
                parent = Some(index);
            }
            // What is inside a password field could spell it out.
            if !hidden {
                waiting.extend(
                    children(&element)
                        .into_iter()
                        .rev()
                        .map(|child| (child, parent)),
                );
            }
        }
    }

    /// Reads the value of one node, which may be no password field.
    pub(super) fn read_value(&mut self, client: &Client, at: usize) {
        let Some(node) = self.nodes.get_mut(at) else {
            return;
        };
        let element = self.elements.get(&node.key);
        if let Some(Ok(text)) = element.map(|element| client.value(element)) {
            let print = Print::of(text.as_deref().unwrap_or_default());
            node.value = text.and_then(|text| shown(node.role, text));
            if self.values.get(at) == Some(&Value::Unread) {
                self.set_value(at, Value::Read(print));
            }
        }
    }

    pub(super) fn set_value(&mut self, at: usize, value: Value) {
        if let Some(known) = self.values.get_mut(at) {
            *known = value;
        }
    }

    /// Second step of a read: the texts of what the first step showed to be no
    /// password field. Text fields come first, and then the first cell of every
    /// row before the second of any.
    fn read_values(&mut self, client: &Client) {
        let started = Instant::now();
        let mut valued = std::mem::take(&mut self.valued);
        sort_valued(&self.nodes, &mut valued);
        let mut read = 0_usize;
        for &index in valued.iter().take(MAX_VALUES) {
            if started.elapsed() > VALUE_TIME {
                break;
            }
            self.read_value(client, index);
            read += 1;
        }
        tracing::debug!(
            values = read,
            left_out = valued.len().saturating_sub(read),
            ms = started.elapsed().as_millis(),
            "control values read"
        );
    }
}

/// Puts the nodes whose value matters most to the front. Links come last, as
/// most of their values are addresses.
fn sort_valued(nodes: &[ControlNode], valued: &mut [usize]) {
    let mut in_parent: HashMap<Option<usize>, usize> = HashMap::new();
    let order: HashMap<usize, (u8, usize)> = valued
        .iter()
        .filter_map(|at| {
            let node = nodes.get(*at)?;
            let rank = match node.role {
                ControlRole::Edit | ControlRole::ComboBox => 0,
                ControlRole::Link => 2,
                _ => 1,
            };
            let count = in_parent.entry(node.parent).or_default();
            *count += 1;
            Some((*at, (rank, *count)))
        })
        .collect();
    valued.sort_by_key(|at| order.get(at).copied());
}

fn children(element: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
    // SAFETY: live element cached with its subtree; no children is an error here.
    // Every index is below the reported length, and the count is bounded.
    unsafe {
        let Ok(children) = element.GetCachedChildren() else {
            return Vec::new();
        };
        let most = i32::try_from(MAX_NODES)
            .unwrap_or(i32::MAX)
            .saturating_add(1);
        (0..children.Length().unwrap_or(0).min(most))
            .filter_map(|index| children.GetElement(index).ok())
            .collect()
    }
}

/// A live control and the row it was read in.
pub(super) struct Held {
    pub(super) element: IUIAutomationElement,
    pub(super) row: Option<Row>,
}

/// The window read last and its live controls.
struct Known {
    window_id: String,
    controls: HashMap<ControlKey, Held>,
}

/// Puts each live control together with its row.
fn held(
    nodes: &[ControlNode],
    values: &[Value],
    mut elements: HashMap<ControlKey, IUIAutomationElement>,
    window: (i32, i32),
    around: Option<&Row>,
    others: &HashSet<Print>,
    cut_off: bool,
) -> HashMap<ControlKey, Held> {
    nodes
        .iter()
        .zip(rows(nodes, values, window, around, others, cut_off))
        .filter_map(|(node, row)| {
            let element = elements.remove(&node.key)?;
            Some((node.key.clone(), Held { element, row }))
        })
        .collect()
}

/// What the worker's thread keeps between jobs. The order matters: elements
/// are dropped before the client leaves COM.
#[derive(Default)]
pub(super) struct Session {
    known: Option<Known>,
    /// Process id and start time of apps already woken.
    woken: HashSet<(u32, u64)>,
    client: Option<Client>,
}

impl Session {
    fn client(&mut self) -> Result<&Client, PlatformError> {
        if self.client.is_none() {
            let client =
                Client::open().map_err(|error| failed("UI Automation is not available", &error))?;
            self.client = Some(client);
        }
        self.client
            .as_ref()
            .ok_or_else(|| unavailable("UI Automation is not available"))
    }

    /// The client, and a live control of the window read last.
    pub(super) fn control(
        &self,
        window_id: &str,
        key: &ControlKey,
    ) -> Result<(&Client, &Held), PlatformError> {
        let known = self
            .known
            .as_ref()
            .filter(|known| known.window_id == window_id)
            .ok_or_else(|| unavailable("read the window again first"))?;
        known
            .controls
            .get(key)
            .and_then(|held| Some((self.client.as_ref()?, held)))
            .ok_or_else(|| unavailable("that control is gone"))
    }

    /// Reads the window, and wakes it when needed. At most [`MAX_VALUES`] values
    /// are read, for at most [`VALUE_TIME`]: a control beyond that has no value
    /// although it may show one. The log counts them.
    pub(super) fn read(
        &mut self,
        window_id: &str,
        caller: &Caller,
    ) -> Result<WindowControls, PlatformError> {
        let read = self.read_all(window_id, caller);
        if read.is_err() && !caller.gone() {
            self.forget(window_id);
        }
        read
    }

    /// Drops what is known of a window that is gone or cannot be read.
    fn forget(&mut self, window_id: &str) {
        self.known = self
            .known
            .take()
            .filter(|known| known.window_id != window_id);
    }

    fn read_all(
        &mut self,
        window_id: &str,
        caller: &Caller,
    ) -> Result<WindowControls, PlatformError> {
        let target = Target::open(window_id)?;
        let process = (target.pid, target.started);
        let woken = self.woken.contains(&process);
        let client = self.client()?;
        let started = Instant::now();
        let mut snapshot = client.snapshot(&target)?;
        let woke = !woken && needs_wake(&target.class, count_usable(&snapshot.nodes));
        if woke {
            snapshot = wake(client, &target, snapshot, caller)?;
        }
        snapshot.read_values(client);
        if woke {
            self.woken.insert(process);
        }
        let Snapshot {
            nodes,
            values,
            elements,
            truncated,
            ..
        } = snapshot;
        let corner = corner_of(target.window)?;
        let controls_read = held(
            &nodes,
            &values,
            elements,
            corner,
            None,
            &HashSet::new(),
            truncated,
        );
        self.known = Some(Known {
            window_id: target.id.clone(),
            controls: controls_read,
        });
        let read_ms = millis(started);
        tracing::info!(
            controls = nodes.len(),
            ms = read_ms,
            woke,
            truncated,
            "window controls read"
        );
        Ok(controls(target, nodes, read_ms, truncated))
    }

    /// What the rows of the known window are called that `part` does not show.
    fn labels_besides(&self, part: &[ControlNode]) -> HashSet<Print> {
        let part: HashSet<&ControlKey> = part.iter().map(|node| &node.key).collect();
        let known = self.known.iter().flat_map(|known| known.controls.values());
        known
            .filter_map(|held| held.row.as_ref())
            .flat_map(Row::labels)
            .filter(|(key, _)| !part.contains(key))
            .map(|(_, label)| label)
            .collect()
    }

    /// Reads one control and what is inside it, with the same limits on values.
    pub(super) fn read_part(
        &mut self,
        window_id: &str,
        key: &ControlKey,
    ) -> Result<WindowControls, PlatformError> {
        let target = Target::open(window_id).inspect_err(|_| self.forget(window_id))?;
        let started = Instant::now();
        let (client, control) = self.control(window_id, key)?;
        // SAFETY: live interfaces; the result is a new element with its cache.
        let root = unsafe { control.element.BuildUpdatedCache(&client.subtree) }
            .map_err(|error| failed("that control is gone", &error))?;
        let now = describe(&root).map_err(|error| failed("that control is gone", &error))?;
        if now.node.key.0.is_empty() && !fits(key, &now.node) {
            return Err(unavailable("that control is gone"));
        }
        let mut part = Snapshot::default();
        part.add(root, key.clone());
        if part.nodes.is_empty() {
            return Err(unavailable("that control is gone"));
        }
        part.read_values(client);
        let corner = corner_of(target.window)?;
        // What was read may belong to another item by now.
        if let Some(around) = control.row.as_ref().and_then(|row| row.around(key)) {
            client.same_row(&control.element, key, &around, corner)?;
        }
        let others = self.labels_besides(&part.nodes);
        let controls_read = held(
            &part.nodes,
            &part.values,
            part.elements,
            corner,
            control.row.as_ref(),
            &others,
            part.truncated,
        );
        if let Some(known) = self.known.as_mut() {
            known.controls.extend(controls_read);
        }
        let read_ms = millis(started);
        tracing::info!(
            controls = part.nodes.len(),
            ms = read_ms,
            woke = false,
            truncated = part.truncated,
            "part of a window read"
        );
        Ok(controls(target, part.nodes, read_ms, part.truncated))
    }
}

fn millis(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

fn controls(
    target: Target,
    nodes: Vec<ControlNode>,
    read_ms: u32,
    truncated: bool,
) -> WindowControls {
    WindowControls {
        window_id: target.id,
        title: target.title,
        app: target.app,
        nodes,
        read_ms,
        truncated,
        // Menus are read as any other control here.
        menus_cut: false,
    }
}

/// Asks the app for its controls, and reads until they stop coming.
fn wake(
    client: &Client,
    target: &Target,
    first: Snapshot,
    caller: &Caller,
) -> Result<Snapshot, PlatformError> {
    let started = Instant::now();
    let parts = chromium_parts(target.window);
    for &part in &parts {
        // SAFETY: live interface; UI Automation validates the handle. Asking is
        // what wakes the page, so the answer does not matter.
        let _ = unsafe { client.automation.ElementFromHandle(HWND(part as isize)) };
    }
    let mut watch = WakeWatch::new(
        count_usable(&first.nodes),
        (chromium(&target.class) || !parts.is_empty()) && !shows_page(&first.nodes),
    );
    let mut snapshot = first;
    for tick in 1..=WAKE_READS {
        let next = WAKE_TICK * tick;
        // A slow read uses up later ticks: reading never starts after the limit.
        if started.elapsed() >= WAKE_TICK * WAKE_READS {
            break;
        }
        std::thread::sleep(next.saturating_sub(started.elapsed()));
        if caller.gone() {
            return Err(unavailable("nobody waits for this read any more"));
        }
        // Keep what we have when the app is too busy waking up to answer.
        if let Ok(next) = client.snapshot(target) {
            snapshot = next;
        }
        if watch.settled(count_usable(&snapshot.nodes)) {
            break;
        }
    }
    Ok(snapshot)
}

/// What the control with this name says it is shown by, for a live test.
#[cfg(test)]
pub(super) fn framework_of(window_id: &str, name: &str, role: ControlRole) -> String {
    let mut session = Session::default();
    let read = session.read(window_id, &Caller::default()).unwrap();
    let node = read
        .nodes
        .iter()
        .find(|node| node.name == name && node.role == role);
    let (_, held) = session.control(window_id, &node.unwrap().key).unwrap();
    // SAFETY: live element; the session's request cached this with it.
    unsafe { held.element.CachedFrameworkId() }
        .unwrap()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(kind: UIA_CONTROLTYPE_ID) -> Facts {
        Facts {
            kind,
            password: Some(false),
            ..Facts::default()
        }
    }

    #[test]
    fn chromium_and_sparse_windows_need_a_wake() {
        assert!(needs_wake("Chrome_WidgetWin_1", 400));
        assert!(needs_wake("Chrome_WidgetWin_0", 0));
        assert!(needs_wake("Notepad", 4));
        assert!(!needs_wake("Notepad", 5));
    }

    #[test]
    fn the_wake_settles_on_two_equal_counts() {
        let mut watch = WakeWatch::new(36, false);
        assert!(!watch.settled(120));
        assert!(!watch.settled(236));
        assert!(watch.settled(236));
        // A window that shows everything at once costs one more read.
        assert!(WakeWatch::new(3, false).settled(3));
    }

    #[test]
    fn a_sleeping_page_does_not_settle_on_its_empty_frame() {
        let mut watch = WakeWatch::new(36, true);
        for count in [36, 36, 36, 236] {
            assert!(!watch.settled(count));
        }
        assert!(watch.settled(236));
    }

    #[test]
    fn the_wake_gives_up_after_eight_reads() {
        for asleep in [false, true] {
            let mut watch = WakeWatch::new(0, asleep);
            for count in 1..8 {
                assert!(!watch.settled(count));
            }
            assert!(watch.settled(8));
        }
        let mut never = WakeWatch::new(36, true);
        assert_eq!((1..=8).filter(|_| never.settled(36)).count(), 1);
    }

    #[test]
    fn a_text_field_that_hides_whether_it_is_a_password_counts_as_one() {
        let edit = |password| Facts {
            password,
            value: true,
            ..facts(UIA_EditControlTypeId)
        };
        assert!(edit(None).is_password());
        assert!(edit(Some(true)).is_password());
        assert!(!edit(Some(false)).is_password());
        assert!(!Facts {
            password: None,
            ..facts(UIA_ButtonControlTypeId)
        }
        .is_password());
        for password in [None, Some(true)] {
            assert!(!edit(password).may_read_value());
            assert!(!edit(password).verbs().contains(&ControlVerb::Fill));
        }
        assert!(edit(Some(false)).may_read_value());
        assert!(edit(Some(false)).verbs().contains(&ControlVerb::Fill));
        // Not reported on another kind: no password, but still not read or filled.
        let custom = Facts {
            password: None,
            value: true,
            ..facts(UIA_CustomControlTypeId)
        };
        assert!(!custom.may_read_value());
        assert!(!custom.verbs().contains(&ControlVerb::Fill));
    }

    #[test]
    fn a_row_knows_which_values_it_misses() {
        let cell = |kind, password| Facts {
            password,
            value: true,
            ..facts(kind)
        };
        let item = UIA_DataItemControlTypeId;
        assert!(facts(item).row_value() == Value::Without);
        assert!(cell(item, Some(false)).row_value() == Value::Unread);
        // What a link shows can be in its value alone.
        let link = cell(UIA_HyperlinkControlTypeId, Some(false));
        assert!(link.may_read_value());
        assert!(link.row_value() == Value::Unread);
        for kind in [item, UIA_EditControlTypeId, UIA_HyperlinkControlTypeId] {
            for password in [None, Some(true)] {
                assert!(!cell(kind, password).may_read_value());
                assert!(cell(kind, password).row_value() == Value::Closed);
            }
        }
    }

    #[test]
    fn the_value_of_a_link_in_a_web_page_is_not_even_requested() {
        let link = |browser, password| Facts {
            browser,
            password,
            value: true,
            ..facts(UIA_HyperlinkControlTypeId)
        };
        for password in [Some(false), Some(true), None] {
            assert!(!link(true, password).may_read_value());
            assert!(link(true, password).row_value() == Value::Without);
        }
        assert!(link(false, Some(false)).may_read_value());
        assert!(link(false, Some(false)).row_value() == Value::Unread);
        let field = Facts {
            browser: true,
            value: true,
            ..facts(UIA_EditControlTypeId)
        };
        assert!(field.row_value() == Value::Unread, "only links");
    }

    #[test]
    fn a_tick_does_not_make_a_row_another_one() {
        let tick = Facts {
            value: true,
            toggle: Some(ToggleState_Off),
            ..facts(UIA_CheckBoxControlTypeId)
        };
        assert!(tick.may_read_value(), "the map has it");
        assert!(tick.row_value() == Value::Without);
        // What else can be switched may show something of the row.
        for kind in [UIA_ButtonControlTypeId, UIA_DataItemControlTypeId] {
            let other = Facts {
                value: true,
                toggle: Some(ToggleState_Off),
                ..facts(kind)
            };
            assert!(other.row_value() == Value::Unread);
        }
    }

    #[test]
    fn the_address_of_a_link_stays_out_of_the_map() {
        let link = |text: &str| shown(ControlRole::Link, text.into());
        for address in [
            "https://example.com/a?b=c",
            "HTTP://example.com",
            " https://example.com",
            "mailto:a@example.com",
            "file:///c:/a.txt",
            "JavaScript: open()",
            "tel:123",
            "data:text/plain,a",
            "about:blank",
            "FILE:a.txt",
            "my-app://open/1",
            "www.example.com/a",
            " WWW.example.com",
        ] {
            assert_eq!(link(address), None, "{address}");
            let text = shown(ControlRole::Edit, address.into());
            assert_eq!(text.as_deref(), Some(address));
        }
        for text in [
            "Anna",
            "Order: Anna",
            "12:30",
            "Anna & Ben: 2",
            "INV:1001",
            "Order:Anna",
            "telephone: 1",
            "ä:b",
            "www",
            ":",
            "",
        ] {
            assert_eq!(link(text).as_deref(), Some(text));
        }
    }

    #[test]
    fn verbs_follow_what_the_control_offers() {
        let read_only = Facts {
            value: true,
            read_only: true,
            focusable: true,
            ..facts(UIA_EditControlTypeId)
        };
        assert_eq!(read_only.verbs(), [ControlVerb::Focus]);
        let all = Facts {
            invoke: true,
            value: true,
            toggle: Some(ToggleState_Off),
            selected: Some(false),
            expand: Some(ExpandCollapseState_Collapsed),
            focusable: true,
            ..facts(UIA_ListItemControlTypeId)
        };
        assert_eq!(
            all.verbs(),
            [
                ControlVerb::Press,
                ControlVerb::Fill,
                ControlVerb::Toggle,
                ControlVerb::Select,
                ControlVerb::Expand,
                ControlVerb::Collapse,
                ControlVerb::Focus
            ]
        );
        let leaf = Facts {
            expand: Some(ExpandCollapseState_LeafNode),
            ..facts(UIA_TreeItemControlTypeId)
        };
        assert_eq!(leaf.verbs(), [] as [ControlVerb; 0]);
        assert_eq!(leaf.expanded(), None);
    }

    #[test]
    fn a_control_that_only_takes_the_focus_is_not_usable() {
        assert!(!usable(&[ControlVerb::Focus]));
        assert!(!usable(&[]));
        assert!(usable(&[ControlVerb::Press, ControlVerb::Focus]));
    }

    #[test]
    fn ticked_and_chosen_states_are_reported() {
        let toggle = |state| Facts {
            toggle: Some(state),
            ..facts(UIA_CheckBoxControlTypeId)
        };
        assert_eq!(toggle(ToggleState_On).checked(), Some(true));
        assert_eq!(toggle(ToggleState_Off).checked(), Some(false));
        assert_eq!(toggle(ToggleState_Indeterminate).checked(), None);
        for kind in [
            UIA_RadioButtonControlTypeId,
            UIA_TabItemControlTypeId,
            UIA_ListItemControlTypeId,
            UIA_TreeItemControlTypeId,
        ] {
            assert_eq!(
                Facts {
                    selected: Some(true),
                    ..facts(kind)
                }
                .checked(),
                Some(true)
            );
        }
        assert_eq!(
            Facts {
                selected: Some(true),
                ..facts(UIA_ButtonControlTypeId)
            }
            .checked(),
            None
        );
    }

    #[test]
    fn dialogs_are_told_from_windows() {
        assert_eq!(facts(UIA_WindowControlTypeId).role(), ControlRole::Window);
        let dialog = Facts {
            dialog: true,
            ..facts(UIA_WindowControlTypeId)
        };
        assert_eq!(dialog.role(), ControlRole::Dialog);
        let button = Facts {
            dialog: true,
            ..facts(UIA_ButtonControlTypeId)
        };
        assert_eq!(button.role(), ControlRole::Button);
        assert_eq!(facts(UIA_CONTROLTYPE_ID(1)).role(), ControlRole::Other);
    }

    fn row(name: &str) -> ControlNode {
        ControlNode {
            key: ControlKey(Vec::new()),
            parent: None,
            role: ControlRole::ListItem,
            name: name.into(),
            value: None,
            automation_id: String::new(),
            bounds: MonitorBounds {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            enabled: true,
            focused: false,
            password: false,
            checked: None,
            expanded: None,
            verbs: Vec::new(),
            origin: ControlOrigin::Tree,
        }
    }

    /// The keys one read gives the rows of a list.
    fn row_keys(names: &[&str]) -> Vec<ControlKey> {
        let list = ControlKey(vec![42, 7]);
        let mut places = Places::default();
        names
            .iter()
            .map(|name| places.key(Some(&list), &row(name)))
            .collect()
    }

    #[test]
    fn reading_twice_gives_the_same_keys() {
        assert_eq!(row_keys(&["A", "B", "B"]), row_keys(&["A", "B", "B"]));
    }

    #[test]
    fn an_inserted_row_and_scrolling_hand_no_key_over() {
        let before = row_keys(&["A", "B", "C"]);
        assert_eq!(row_keys(&["New", "A", "B", "C"])[1..], before[..]);
        // Scrolled by one: A left the screen, D came in.
        let after = row_keys(&["B", "C", "D"]);
        assert_eq!(after[..2], before[1..]);
        assert!(!before.contains(&after[2]));
    }

    #[test]
    fn equal_siblings_get_different_keys() {
        let keys = row_keys(&["Delete", "Delete", "Delete"]);
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
    }

    #[test]
    fn kind_id_name_and_parent_all_tell_keys_apart() {
        let key = |parent: Option<&ControlKey>, change: fn(&mut ControlNode)| {
            let mut node = row("A");
            change(&mut node);
            Places::default().key(parent, &node)
        };
        let list = ControlKey(vec![42, 7]);
        let first = key(Some(&list), |_| {});
        for other in [
            key(Some(&list), |node| node.role = ControlRole::Button),
            key(Some(&list), |node| node.automation_id = "a".into()),
            key(Some(&list), |node| node.name = "B".into()),
            key(Some(&ControlKey(vec![42, 8])), |_| {}),
            key(Some(&first), |_| {}),
            key(None, |_| {}),
            window_key(std::ptr::null_mut()),
        ] {
            assert_ne!(other, first);
        }
        // No system identity holds this marker.
        assert!(first.0.contains(&i32::MIN));
    }

    #[test]
    fn children_of_an_unreadable_control_do_not_clash_with_its_siblings() {
        // Both groups end up below the same list, one of them through a control
        // that could not be read.
        let list = ControlKey(vec![42, 7]);
        let mut places = Places::default();
        let mut keys = HashSet::new();
        for name in ["A", "B", "A", "B"] {
            assert!(keys.insert(places.key(Some(&list), &row(name))));
        }
    }

    #[test]
    fn a_placed_key_fits_only_the_control_it_was_made_for() {
        let list = ControlKey(vec![42, 7]);
        let key = Places::default().key(Some(&list), &row("A"));
        assert!(fits(&key, &row("A")));
        assert!(!fits(&key, &row("C")));
        assert!(!fits(&list, &row("A")));
        assert!(fits(&window_key(std::ptr::null_mut()), &row("A")));
    }

    #[test]
    fn long_texts_are_cut_on_a_character() {
        assert_eq!(capped("short".into()), "short");
        let long = capped("é".repeat(MAX_TEXT + 10));
        assert_eq!(long.chars().count(), MAX_TEXT);
    }

    #[test]
    fn a_gone_or_odd_window_is_refused() {
        for id in ["", "abc", "0", "-1", "4294967294"] {
            assert!(Target::open(id).is_err(), "{id}");
        }
    }

    #[test]
    fn a_window_that_is_gone_is_forgotten() {
        let session = || Session {
            known: Some(Known {
                window_id: "0".into(),
                controls: HashMap::new(),
            }),
            ..Session::default()
        };
        let key = ControlKey(vec![1]);
        let mut read = session();
        assert!(read.read("0", &Caller::default()).is_err());
        assert!(read.known.is_none());
        let mut part = session();
        assert!(part.read_part("0", &key).is_err());
        assert!(part.known.is_none());
        // Another window that is gone says nothing about this one.
        let mut other = session();
        assert!(other.read("1", &Caller::default()).is_err());
        assert!(other.known.is_some());
    }

    #[test]
    fn every_row_gets_a_value_before_any_gets_its_second() {
        let mut nodes = vec![row("Grid"), row("One"), row("Two")];
        for parent in [1, 1, 1, 2, 2, 2] {
            nodes.push(ControlNode {
                parent: Some(parent),
                role: ControlRole::ListItem,
                ..row("Cell")
            });
        }
        nodes.push(ControlNode {
            parent: Some(0),
            role: ControlRole::Edit,
            ..row("Search")
        });
        let mut valued = vec![3, 4, 5, 6, 7, 8, 9];
        sort_valued(&nodes, &mut valued);
        assert_eq!(valued, [9, 3, 6, 4, 7, 5, 8]);
        // Most links only have an address.
        nodes[3].role = ControlRole::Link;
        sort_valued(&nodes, &mut valued);
        assert_eq!(valued, [9, 6, 4, 7, 5, 8, 3]);
    }
}
