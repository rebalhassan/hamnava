//! Reads the controls of a window, and wakes apps that show them only when
//! asked. Runs on the controls thread, which owns every live element.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXMenuBarAttribute, kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute,
    kAXWindowsAttribute,
};
use hamnava_platform::worker::Caller;
use hamnava_platform::{ControlKey, PlatformError, WindowControls};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;

use super::act::refusal;
use super::registry::{exited, Registry};
use super::roles::{is_chromium, is_password, Field, WakeWatch};
use super::walk::{
    clip_from, in_window, mark_equal_rows, says_now, Again, Entry, Facts, Found, Look, Place,
    Reading, Says, Source, Value,
};
use crate::ax::{frame, is_own, require_permission, within, Attribute, Element, MESSAGING_TIMEOUT};
use crate::frame::Frame;
use crate::geometry::displays;
use crate::input_safety::secure_input_on;
use crate::process::{self, started};
use crate::session::require_session;
use crate::windows_list::{all_anywhere, all_on_screen, ax_window, on_screen, parse_id, Window};

/// The longest one read of a window may take, the menu bar not included.
const READ_TIME: Duration = Duration::from_millis(1500);
/// The longest the menu bar may take. Later, only its titles are kept.
const MENU_TIME: Duration = Duration::from_millis(150);
/// The same while an app is read for the first time. `TextEdit`, just started on
/// GitHub's Mac, had not listed its entries after 150 ms, twice in a row; a moment
/// later the window and all menus together took 152 ms.
const FIRST_MENU_TIME: Duration = Duration::from_millis(600);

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

/// Only controls say so; a group or a text has no such attribute and is never
/// disabled. One that could not say may be.
fn is_enabled(attribute: &Attribute) -> bool {
    !matches!(attribute, Attribute::Failed) && attribute.flag().unwrap_or(true)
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
            enabled: is_enabled(enabled),
            focused: match focused {
                Attribute::Failed => None,
                _ => Some(focused.flag().unwrap_or(false)),
            },
            selected: selected.flag(),
            expanded: expanded.flag().or_else(|| disclosing.flag()),
            title_element: self.named_in(title_element),
            header: self.named_in(header),
            visible_rows: self.listed_in(visible_rows),
            children: self.listed_in(children),
            lost: matches!(children, Attribute::Failed),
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
            enabled: is_enabled(enabled),
            selected: selected.flag().unwrap_or(false),
            frame: frame(position.value(), size.value()),
            key: key.text(),
            #[allow(clippy::cast_possible_truncation)] // four bits
            modifiers: modifiers.number().map(|bits| bits as i32),
            children: self.listed_in(children),
            lost: matches!(children, Attribute::Failed),
        })
    }

    fn children(&self) -> Option<Vec<Self>> {
        let names = [kAXRoleAttribute, kAXSubroleAttribute, "AXChildren"];
        let values = self.many(&names).ok()?;
        let [role, subrole, children] = values.as_slice() else {
            return None;
        };
        // What is inside a password field could spell it out.
        if is_password(&role.text()?, &field(subrole), true, secure_input_on()) {
            return None;
        }
        Some(self.listed_in(children))
    }

    fn value(&self) -> Value {
        let values = self.many(&["AXValue"]).unwrap_or_default();
        match values.first() {
            Some(Attribute::Absent) => Value::Absent,
            Some(Attribute::Failed) | None => Value::Failed,
            Some(value) => value
                .text()
                .map(Value::Text)
                .or_else(|| value.number().map(Value::Number))
                .unwrap_or(Value::Failed),
        }
    }

    fn label(&self) -> Option<String> {
        let values = self.many(&[kAXRoleAttribute, kAXSubroleAttribute]).ok()?;
        // Any other kind could be a field with something private in it.
        if values.first()?.text()? != "AXStaticText" {
            return None;
        }
        match self.value() {
            Value::Text(text) => Some(text),
            _ => None,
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
        }
    }
}

/// Refuses Hamnava itself, the programs that show system prompts, and a process
/// that nobody can name. Windows off the screen count too: they say whose the
/// process is.
pub(super) fn check_process(pid: i32) -> Result<(), PlatformError> {
    let program = process::program(pid).unwrap_or_default();
    let windows = all_anywhere()?;
    let listed = windows.iter().filter(|window| window.pid == pid);
    let names = listed.map(|window| window.app.as_str());
    refusal(is_own(pid), names.chain([program.as_str()]))
        .map_or(Ok(()), |why| Err(unavailable(why)))
}

/// The window with this id, if the user can see it and Hamnava may use it. Every
/// way to a window goes through here.
pub fn open_window(id: &str) -> Result<Window, PlatformError> {
    require_session()?;
    let (pid, number) = parse_id(id).ok_or_else(|| unavailable("invalid window identifier"))?;
    check_process(pid)?;
    all_on_screen()?
        .into_iter()
        .find(|window| window.layer == 0 && window.pid == pid && window.number == number)
        .ok_or_else(|| unavailable("the window is gone or minimized"))
}

/// A window another app shows.
struct Target {
    window: Window,
    app: App,
}

impl Target {
    fn open(id: &str) -> Result<Self, PlatformError> {
        let window = open_window(id)?;
        let app = App::of(window.pid);
        Ok(Self { window, app })
    }
}

const OUT_OF_VIEW: &str = "that control is gone or out of view";
const LIST_CHANGED: &str = "the list has changed there; read the window again";

/// How far up the controls around a part are looked at.
const MAX_ABOVE: usize = 200;

/// Where a whole read would show this control: in the scroll areas and the window
/// that it is in. Just the window when the app does not say.
fn clip_around(element: &Element, window: Frame) -> Result<Option<Frame>, PlatformError> {
    let mut above = Vec::new();
    let mut next = element.element("AXParent").ok().flatten();
    while let Some(parent) = next {
        let values = parent.many(&[kAXRoleAttribute, "AXPosition", "AXSize", "AXParent"]);
        let Ok([role, position, size, parent]) = values.as_deref() else {
            return Ok(Some(window));
        };
        let Some(role) = role.text().filter(|_| above.len() < MAX_ABOVE) else {
            return Ok(Some(window));
        };
        let done = role == "AXWindow";
        above.push((role, frame(position.value(), size.value())));
        if done {
            return clip_from(above.into_iter()).map_err(|_| unavailable(OUT_OF_VIEW));
        }
        next = element.named_in(parent);
    }
    Ok(Some(window))
}

/// Whether an element is the other one or somewhere in it.
fn is_in(element: &Element, outer: &Element) -> Result<bool, PlatformError> {
    let mut next = Some(element.clone());
    for _ in 0..MAX_ABOVE {
        match next {
            Some(element) if element == *outer => return Ok(true),
            Some(element) => next = element.element("AXParent")?,
            None => break,
        }
    }
    Ok(false)
}

/// The app's menus that are open now and not part of its menu bar.
///
/// In native windows an open menu is inside the control that opened it, where the
/// walk finds it by itself (question 6 of `docs/notes/mac-live-checks.md`).
///
/// ASSUMPTION, the part of question 6 about Chrome: its menu is a child of the app
/// or also inside the window.
///
/// With them comes whether all could be had.
fn open_menus(app: &Element) -> (Vec<Element>, bool) {
    let Ok(mut children) = app.elements("AXChildren") else {
        return (Vec::new(), false);
    };
    let mut all = true;
    children.retain(|child| {
        let role = child.text(kAXRoleAttribute);
        all &= role.is_ok();
        matches!(role, Ok(Some(role)) if role == "AXMenu")
    });
    (children, all)
}

/// The app's other windows that belong to what the user does now, and whether all
/// could be had.
fn side_windows(app: &Element, main: &Element) -> (Vec<Element>, bool) {
    let Ok(mut windows) = app.elements(kAXWindowsAttribute) else {
        return (Vec::new(), false);
    };
    let mut all = true;
    windows.retain(|window| {
        if window == main {
            return false;
        }
        let Ok(values) = window.many(&[kAXSubroleAttribute, "AXMinimized"]) else {
            all = false;
            return false;
        };
        let side = matches!(
            values.first().and_then(Attribute::text).as_deref(),
            Some("AXDialog" | "AXSystemDialog" | "AXFloatingWindow" | "AXSystemFloatingWindow")
        );
        side && values.get(1).and_then(Attribute::flag) != Some(true)
    });
    (windows, all)
}

/// The window read last. Its live elements are in the registry.
struct Known {
    window_id: String,
    places: HashMap<ControlKey, Place>,
}

/// One pass over a window.
struct Pass {
    found: Found,
    title: String,
    window_ms: u32,
    menu_ms: u32,
}

/// Says what of a pass cost the time.
fn note_time(pass: &Result<Pass, PlatformError>) {
    if let Ok(Pass {
        found,
        window_ms,
        menu_ms,
        ..
    }) = pass
    {
        let controls = found.nodes.len();
        tracing::debug!(window_ms, menu_ms, controls, "one pass over a window");
        // The live tests have nobody who listens to the log.
        #[cfg(test)]
        println!("one pass: window {window_ms} ms, menus {menu_ms} ms, {controls} controls");
    }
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
    rows: Vec::new(),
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

    /// Refuses a control in a list whose entry now shows another item than when it
    /// was read. `frame` is where the control is now.
    pub(super) fn check_row(
        &mut self,
        window: &Window,
        element: &Element,
        place: &Place,
        frame: Option<Frame>,
        look: &Look,
    ) -> Result<(), PlatformError> {
        let Place::Tree { rows, .. } = place else {
            return Ok(());
        };
        let frame = frame.map(|frame| in_window(frame, window.frame));
        for row in rows {
            let now = self.row_now(window, element, &row.key, look)?;
            if !row.is_still(now.as_ref(), frame) {
                return Err(unavailable(LIST_CHANGED));
            }
        }
        Ok(())
    }

    /// What the entry with this key says now. `None` when `element` is no longer in
    /// it; an entry that does not answer whole and in time is an error.
    fn row_now(
        &mut self,
        window: &Window,
        element: &Element,
        key: &ControlKey,
        look: &Look,
    ) -> Result<Option<Says>, PlatformError> {
        let again = self.look_again(window, element, key, look);
        Again::says(again, element.expired())
    }

    fn look_again(
        &mut self,
        window: &Window,
        element: &Element,
        key: &ControlKey,
        look: &Look,
    ) -> Result<Again, PlatformError> {
        let (entry, place) = self.control(&window.id(), key, element.deadline())?;
        let clip = clip_around(&entry, window.frame)?;
        if !is_in(element, &entry)? {
            return Ok(Again::Left);
        }
        let says = says_now(&mut self.registry, look, entry, place, clip);
        Ok(says.map_or(Again::Silent, Again::Says))
    }

    /// Lets go of everything that belongs to processes that have ended.
    fn forget_exited(&mut self) {
        for pid in self.registry.processes() {
            let then = self.started.get(&pid).copied().flatten();
            if exited(then, started(pid)) {
                self.registry.forget_process(pid);
                self.started.remove(&pid);
            }
        }
        self.woken.retain(|(pid, then)| started(*pid) == *then);
    }

    /// Notes when the processes in the registry started.
    fn note_processes(&mut self) {
        let processes = self.registry.processes();
        self.started.retain(|pid, _| processes.contains(pid));
        for pid in processes {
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
        self.registry.make_room();
        let process = (target.window.pid, started(target.window.pid));
        let wakes = !self.woken.contains(&process);
        let begun = Instant::now();
        let menu_time = if wakes { FIRST_MENU_TIME } else { MENU_TIME };
        let mut last = self.snapshot(&target, menu_time);
        note_time(&last);
        if wakes {
            let mut watch = WakeWatch::new(target.app.chromium);
            let mut switched = false;
            let mut next = begun;
            // An app that is just starting may not answer at first. Only a new answer
            // counts, not an old one that was kept.
            let mut answered = last.is_ok();
            loop {
                if let (true, Ok(Pass { found, .. })) = (answered, &last) {
                    if watch.settled(found.nodes.len(), found.page) {
                        break;
                    }
                }
                if begun.elapsed() >= WAKE_TIME {
                    break;
                }
                let page = last.as_ref().is_ok_and(|pass| pass.found.page);
                if target.app.chromium && !page && !switched && begun.elapsed() >= SWITCH_AFTER {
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
                let again = self.snapshot(&target, menu_time);
                note_time(&again);
                answered = again.is_ok();
                if answered || last.is_err() {
                    last = again;
                }
            }
            if watch.awake() {
                self.woken.insert(process);
            }
        }
        let Pass { found, title, .. } = last?;
        self.registry
            .keep_only(&found.places.keys().cloned().collect());
        self.note_processes();
        let read_ms = millis(begun);
        let (truncated, menus_cut) = (found.truncated, found.menus_cut);
        tracing::info!(
            controls = found.nodes.len(),
            ms = read_ms,
            woke = wakes,
            truncated,
            menus_cut,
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
            truncated,
            menus_cut,
        })
    }

    /// The controls on the screen now, and the window's title.
    fn snapshot(&mut self, target: &Target, menu_time: Duration) -> Result<Pass, PlatformError> {
        let begun = Instant::now();
        let pid = target.window.pid;
        let deadline = within(READ_TIME);
        let app = Element::application(pid, deadline)?;
        // First of all: this is what makes a browser turn its controls on.
        let _ = app.text(kAXRoleAttribute);
        let window = ax_window(&on_screen()?, pid, target.window.number, deadline)?;
        let title = window.text(kAXTitleAttribute).ok().flatten();
        let look = look()?;
        let mut reading = Reading::new(&mut self.registry, &look).in_window(target.window.frame);
        if !reading.tree(window.clone(), TREE, None) {
            return Err(unavailable("the window did not answer"));
        }
        let (menus, all_menus) = open_menus(&app);
        let (others, all_others) = side_windows(&app, &window);
        if !(all_menus && all_others) {
            reading.missed();
        }
        for root in menus.into_iter().chain(others) {
            reading.tree(root, TREE, None);
        }
        // With time of its own, so that a slow window does not cost the menus.
        let window_ms = millis(begun);
        let bar = app
            .until(within(menu_time), MESSAGING_TIMEOUT)?
            .element(kAXMenuBarAttribute);
        match bar {
            Ok(Some(bar)) => reading.menus(&bar, Place::MenuBar),
            Ok(None) => {}
            Err(_) => reading.missed_menus(),
        }
        let found = reading.finish();
        if found.nodes.is_empty() {
            return Err(unavailable("the window shows no controls"));
        }
        Ok(Pass {
            found,
            title: title.unwrap_or_else(|| target.window.title.clone()),
            window_ms,
            menu_ms: millis(begun).saturating_sub(window_ms),
        })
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
        let (element, mut place) = self.control(window_id, key, within(READ_TIME))?;
        if self.registry.full() {
            return Err(unavailable("read the window again first"));
        }
        let look = look()?;
        // Otherwise a button would count as part of an item that the caller never saw.
        if let Place::Tree { rows, .. } = &mut place {
            let frame = element.frame()?;
            let frame = frame.map(|frame| in_window(frame, target.window.frame));
            for row in rows {
                let now = self.row_now(&target.window, &element, &row.key, &look)?;
                if !row.keeps(key, now, frame) {
                    return Err(unavailable(LIST_CHANGED));
                }
            }
        }
        let mut reading = Reading::new(&mut self.registry, &look).in_window(target.window.frame);
        if matches!(place, Place::Tree { .. }) {
            let clip = clip_around(&element, target.window.frame)?;
            if !reading.tree(element, place, clip) {
                return Err(unavailable("that control did not answer"));
            }
        } else {
            reading.menus(&element, place);
        }
        let found = reading.finish();
        if found.nodes.is_empty() {
            return Err(unavailable(OUT_OF_VIEW));
        }
        let read_ms = millis(started);
        let (truncated, menus_cut) = (found.truncated, found.menus_cut);
        tracing::info!(
            controls = found.nodes.len(),
            ms = read_ms,
            woke = false,
            truncated,
            menus_cut,
            "part of a window read"
        );
        self.note_processes();
        if let Some(known) = self.known.as_mut() {
            known.places.extend(found.places);
            mark_equal_rows(&mut known.places);
        }
        Ok(WindowControls {
            window_id: window_id.to_owned(),
            title: target.window.title,
            app: target.window.app,
            nodes: found.nodes,
            read_ms,
            truncated,
            menus_cut,
        })
    }
}

fn millis(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}
