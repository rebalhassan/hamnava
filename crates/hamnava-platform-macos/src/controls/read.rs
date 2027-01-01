//! Reads the controls of a window, and wakes apps that show them only when
//! asked. Runs on the controls thread, which owns every live element.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXMenuBarAttribute, kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute,
    kAXWindowsAttribute,
};
use hamnava_platform::{ControlKey, PlatformError, WindowControls};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;

use super::registry::{exited, Registry};
use super::roles::{is_chromium, is_system_prompt, Field, WakeWatch};
use super::walk::{Entry, Facts, Found, Look, Place, Reading, Source, Value};
use super::worker::Caller;
use crate::ax::{frame, is_own, require_permission, within, Attribute, Element, MESSAGING_TIMEOUT};
use crate::geometry::displays;
use crate::input_safety::secure_input_on;
use crate::windows_list::{ax_window, on_screen, parse_id, Window};

/// The longest one read of a window may take, the menu bar not included.
const READ_TIME: Duration = Duration::from_millis(1500);
/// The longest the menu bar may take. Later, only its titles are kept.
const MENU_TIME: Duration = Duration::from_millis(150);

/// How often a waking app is read, and for how long.
///
/// ASSUMPTION, question 3 of `docs/notes/mac-live-checks.md`: reading roles wakes
/// Chromium within this time.
const WAKE_TICK: Duration = Duration::from_millis(250);
const WAKE_TIME: Duration = Duration::from_secs(2);
/// When a browser still shows no page after this long, it gets the switch below.
/// Same question.
const SWITCH_AFTER: Duration = Duration::from_millis(500);
/// Electron's own switch for apps like this one. Never `AXEnhancedUserInterface`:
/// that one makes window managers misplace windows.
const SWITCH: &str = "AXManualAccessibility";

pub(super) fn unavailable(reason: impl Into<String>) -> PlatformError {
    PlatformError::Unavailable(reason.into())
}

/// All but the value, which could be a password: that is asked for on its own
/// once the rest says what the control is.
const FACTS: [&str; 18] = [
    kAXRoleAttribute,
    kAXSubroleAttribute,
    kAXTitleAttribute,
    "AXDescription",
    "AXPlaceholderValue",
    "AXHelp",
    "AXIdentifier",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXFocused",
    "AXSelected",
    "AXExpanded",
    "AXDisclosing",
    "AXTitleUIElement",
    "AXHeader",
    "AXVisibleRows",
    "AXChildren",
];

const ENTRY: [&str; 8] = [
    kAXTitleAttribute,
    "AXEnabled",
    "AXSelected",
    "AXPosition",
    "AXSize",
    "AXMenuItemCmdChar",
    "AXMenuItemCmdModifiers",
    "AXChildren",
];

fn field(attribute: &Attribute) -> Field {
    match attribute {
        Attribute::Absent => Field::Absent,
        Attribute::Failed => Field::Failed,
        Attribute::Present(_) => attribute.text().map_or(Field::Failed, Field::Text),
    }
}

impl Source for Element {
    fn facts(&self) -> Option<Facts<Self>> {
        let values = self.many(&FACTS).ok()?;
        let [role, subrole, title, description, placeholder, help, identifier, position, size, enabled, focused, selected, expanded, disclosing, title_element, header, visible_rows, children] =
            values.as_slice()
        else {
            return None;
        };
        Some(Facts {
            role: role.text().unwrap_or_default(),
            subrole: field(subrole),
            title: title.text(),
            description: description.text(),
            placeholder: placeholder.text(),
            help: help.text(),
            identifier: identifier.text(),
            frame: frame(position.value(), size.value()),
            // Only controls say so; a group or a text is never disabled.
            enabled: enabled.flag().unwrap_or(true),
            focused: focused.flag().unwrap_or(false),
            selected: selected.flag(),
            expanded: expanded.flag().or_else(|| disclosing.flag()),
            title_element: self.named_in(title_element),
            header: self.named_in(header),
            visible_rows: self.listed_in(visible_rows),
            children: self.listed_in(children),
        })
    }

    fn entry(&self) -> Option<Entry<Self>> {
        let values = self.many(&ENTRY).ok()?;
        let [title, enabled, selected, position, size, key, modifiers, children] =
            values.as_slice()
        else {
            return None;
        };
        Some(Entry {
            title: title.text().unwrap_or_default(),
            enabled: enabled.flag().unwrap_or(true),
            selected: selected.flag().unwrap_or(false),
            frame: frame(position.value(), size.value()),
            key: key.text(),
            #[allow(clippy::cast_possible_truncation)] // four bits
            modifiers: modifiers.number().map(|bits| bits as i32),
            children: self.listed_in(children),
        })
    }

    fn value(&self) -> Option<Value> {
        let values = self.many(&["AXValue"]).ok()?;
        let value = values.first()?;
        value
            .text()
            .map(Value::Text)
            .or_else(|| value.number().map(Value::Number))
    }

    fn label(&self) -> Option<String> {
        let values = self.many(&[kAXRoleAttribute, kAXSubroleAttribute]).ok()?;
        // Any other kind could be a field with something private in it.
        if values.first()?.text()? != "AXStaticText" {
            return None;
        }
        match self.value()? {
            Value::Text(text) => Some(text),
            Value::Number(_) => None,
        }
    }

    fn identity(&self) -> Option<(i32, u64)> {
        Some((self.pid().ok()?, self.hash() as u64))
    }

    fn expired(&self) -> bool {
        self.expired()
    }
}

/// What macOS knows about a running app. Empty for a program that is no app.
#[derive(Default)]
struct App {
    chromium: bool,
    /// The file name of its program.
    program: String,
}

impl App {
    fn of(pid: i32) -> Self {
        // The controls thread has no pool of its own to empty.
        autoreleasepool(|_| Self::look_up(pid))
    }

    fn look_up(pid: i32) -> Self {
        let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
            return Self::default();
        };
        let bundle = app.bundleURL().and_then(|url| url.path());
        let electron = bundle.is_some_and(|bundle| {
            Path::new(&bundle.to_string())
                .join("Contents/Frameworks/Electron Framework.framework")
                .exists()
        });
        let id = app.bundleIdentifier().map(|id| id.to_string());
        Self {
            chromium: electron || is_chromium(id.as_deref().unwrap_or_default()),
            program: app
                .executableURL()
                .and_then(|url| url.lastPathComponent())
                .map(|name| name.to_string())
                .unwrap_or_default(),
        }
    }
}

/// When an app started, because process ids are used again. `None` for a program
/// that is no app.
fn started(pid: i32) -> Option<u64> {
    autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        Some(app.launchDate()?.timeIntervalSince1970().to_bits())
    })
}

/// Whether the process is one of a browser or of an app built on one.
pub(super) fn runs_chromium(pid: i32) -> bool {
    App::of(pid).chromium
}

/// Refuses Hamnava itself and the programs that show system prompts.
pub fn check_process(pid: i32) -> Result<(), PlatformError> {
    if is_own(pid) {
        return Err(unavailable("Hamnava does not use its own controls"));
    }
    refuse_prompt(&App::of(pid).program)
}

fn refuse_prompt(program: &str) -> Result<(), PlatformError> {
    if is_system_prompt(program) {
        return Err(unavailable("Hamnava does not use system prompts"));
    }
    Ok(())
}

/// A window another app shows.
struct Target {
    window: Window,
    app: App,
}

impl Target {
    fn open(id: &str) -> Result<Self, PlatformError> {
        let (pid, number) = parse_id(id).ok_or_else(|| unavailable("invalid window identifier"))?;
        check_process(pid)?;
        let window = on_screen()?
            .into_iter()
            .find(|window| window.pid == pid && window.number == number)
            .ok_or_else(|| unavailable("the window is gone"))?;
        refuse_prompt(&window.app)?;
        Ok(Self {
            window,
            app: App::of(pid),
        })
    }
}

/// The app's menus that are open now and not part of its menu bar.
///
/// In native windows an open menu is inside the control that opened it, where the
/// walk finds it by itself (question 6 of `docs/notes/mac-live-checks.md`).
///
/// ASSUMPTION, the part of question 6 about Chrome: its menu is a child of the app
/// or also inside the window.
fn open_menus(app: &Element) -> Vec<Element> {
    app.elements("AXChildren")
        .unwrap_or_default()
        .into_iter()
        .filter(|child| matches!(child.text(kAXRoleAttribute), Ok(Some(role)) if role == "AXMenu"))
        .collect()
}

/// The app's other windows that belong to what the user does now.
fn side_windows(app: &Element, main: &Element) -> Vec<Element> {
    app.elements(kAXWindowsAttribute)
        .unwrap_or_default()
        .into_iter()
        .filter(|window| {
            let side = matches!(
                window.text(kAXSubroleAttribute).ok().flatten().as_deref(),
                Some("AXDialog" | "AXSystemDialog" | "AXFloatingWindow" | "AXSystemFloatingWindow")
            );
            let minimized = || {
                let value = window.many(&["AXMinimized"]).unwrap_or_default();
                value.first().and_then(Attribute::flag).unwrap_or(false)
            };
            window != main && side && !minimized()
        })
        .collect()
}

/// The window read last. Its live elements are in the registry.
struct Known {
    window_id: String,
    places: HashMap<ControlKey, Place>,
}

/// What the controls thread keeps between jobs.
#[derive(Default)]
pub(super) struct Session {
    registry: Registry<Element>,
    known: Option<Known>,
    /// When each process with elements in the registry started.
    started: HashMap<i32, Option<u64>>,
    /// Apps already woken, with their start: a process id alone can be reused.
    woken: HashSet<(i32, Option<u64>)>,
}

const TREE: Place = Place::Tree {
    parent: None,
    web: false,
};

pub(super) fn look() -> Result<Look, PlatformError> {
    Ok(Look {
        displays: displays()?,
        secure_input: secure_input_on(),
    })
}

impl Session {
    /// A live control of the window read last, and where it was.
    pub(super) fn control(
        &self,
        window_id: &str,
        key: &ControlKey,
        deadline: Instant,
    ) -> Result<(Element, Place), PlatformError> {
        let known = self
            .known
            .as_ref()
            .filter(|known| known.window_id == window_id)
            .ok_or_else(|| unavailable("read the window again first"))?;
        let gone = || unavailable("that control is gone");
        let place = known.places.get(key).ok_or_else(gone)?;
        let element = self.registry.get(key).ok_or_else(gone)?;
        Ok((element.until(deadline, MESSAGING_TIMEOUT)?, place.clone()))
    }

    /// Lets go of everything that belongs to processes that have ended.
    fn forget_exited(&mut self) {
        for (pid, seen) in self.registry.processes() {
            let then = self.started.get(&pid).copied().flatten();
            if exited(then, started(pid), seen) {
                self.registry.forget_process(pid);
                self.started.remove(&pid);
            }
        }
    }

    /// Notes when the processes in the registry started.
    fn note_processes(&mut self) {
        let processes = self.registry.processes();
        self.started.retain(|pid, _| processes.contains_key(pid));
        for pid in processes.into_keys() {
            self.started.entry(pid).or_insert_with(|| started(pid));
        }
    }

    /// Reads the window, and wakes its app when this is the first time.
    pub(super) fn read(
        &mut self,
        window_id: &str,
        caller: &Caller,
    ) -> Result<WindowControls, PlatformError> {
        require_permission()?;
        let target = Target::open(window_id)?;
        self.forget_exited();
        let process = (target.window.pid, started(target.window.pid));
        let wakes = !self.woken.contains(&process);
        let begun = Instant::now();
        let (mut found, mut title) = self.snapshot(&target)?;
        if wakes {
            let mut watch = WakeWatch::new(target.app.chromium);
            let mut switched = false;
            let mut next = begun;
            while !watch.settled(found.nodes.len(), found.page) && begun.elapsed() < WAKE_TIME {
                if target.app.chromium
                    && !found.page
                    && !switched
                    && begun.elapsed() >= SWITCH_AFTER
                {
                    switched = true;
                    // Apps that do not know it say so, and nothing is lost.
                    let app = Element::application(target.window.pid, within(MESSAGING_TIMEOUT))?;
                    let _ = app.set_bool(SWITCH, true);
                }
                next = (next + WAKE_TICK).max(Instant::now());
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
                if caller.gone() {
                    return Err(unavailable("nobody waits for this read any more"));
                }
                // Keep what we have when the app is too busy waking up to answer.
                if let Ok(again) = self.snapshot(&target) {
                    (found, title) = again;
                }
            }
            if watch.awake() {
                self.woken.insert(process);
            }
        }
        self.registry
            .keep_only(&found.places.keys().cloned().collect());
        self.note_processes();
        let read_ms = millis(begun);
        tracing::info!(
            controls = found.nodes.len(),
            ms = read_ms,
            woke = wakes,
            truncated = found.truncated,
            "window controls read"
        );
        self.known = Some(Known {
            window_id: window_id.to_owned(),
            places: found.places,
        });
        Ok(WindowControls {
            window_id: window_id.to_owned(),
            title,
            app: target.window.app,
            nodes: found.nodes,
            read_ms,
            truncated: found.truncated,
        })
    }

    /// The controls on the screen now, and the window's title.
    fn snapshot(&mut self, target: &Target) -> Result<(Found, String), PlatformError> {
        let pid = target.window.pid;
        let deadline = within(READ_TIME);
        let app = Element::application(pid, deadline)?;
        // First of all: this is what makes a browser turn its controls on.
        let _ = app.text(kAXRoleAttribute);
        let window = ax_window(&on_screen()?, pid, target.window.number, deadline)?;
        let title = window.text(kAXTitleAttribute).ok().flatten();
        let look = look()?;
        let mut reading = Reading::new(&mut self.registry, &look);
        reading.tree(window.clone(), TREE, None);
        for menu in open_menus(&app) {
            reading.tree(menu, TREE, None);
        }
        for other in side_windows(&app, &window) {
            reading.tree(other, TREE, None);
        }
        // With time of its own, so that a slow window does not cost the menus.
        let bar = app
            .until(within(MENU_TIME), MESSAGING_TIMEOUT)?
            .element(kAXMenuBarAttribute);
        if let Ok(Some(bar)) = bar {
            reading.menus(&bar, Place::MenuBar);
        }
        let found = reading.finish();
        if found.nodes.is_empty() {
            return Err(unavailable("the window shows no controls"));
        }
        Ok((found, title.unwrap_or_else(|| target.window.title.clone())))
    }

    /// Reads one control and what is inside it.
    pub(super) fn read_part(
        &mut self,
        window_id: &str,
        key: &ControlKey,
    ) -> Result<WindowControls, PlatformError> {
        require_permission()?;
        let target = Target::open(window_id)?;
        let started = Instant::now();
        let (element, place) = self.control(window_id, key, within(READ_TIME))?;
        let look = look()?;
        let mut read = |clip| {
            let mut reading = Reading::new(&mut self.registry, &look);
            if matches!(place, Place::Tree { .. }) {
                reading.tree(element.clone(), place.clone(), clip);
            } else {
                reading.menus(&element, place.clone());
            }
            reading.finish()
        };
        let mut found = read(Some(target.window.frame));
        if found.nodes.is_empty() {
            // It may be in something that reaches outside the window.
            found = read(None);
        }
        if found.nodes.is_empty() {
            return Err(unavailable("that control is gone"));
        }
        let read_ms = millis(started);
        tracing::info!(
            controls = found.nodes.len(),
            ms = read_ms,
            woke = false,
            truncated = found.truncated,
            "part of a window read"
        );
        self.note_processes();
        if let Some(known) = self.known.as_mut() {
            known.places.extend(found.places);
        }
        Ok(WindowControls {
            window_id: window_id.to_owned(),
            title: target.window.title,
            app: target.window.app,
            nodes: found.nodes,
            read_ms,
            truncated: found.truncated,
        })
    }
}

fn millis(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}
