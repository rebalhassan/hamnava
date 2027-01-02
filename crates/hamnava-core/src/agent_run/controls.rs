//! Finds, reads and waits for the controls of the window in front.
//!
//! Names, values and titles come from other programs. They reach the agent as
//! notes, which are marked as data and kept in memory only; errors and logs
//! never contain them.
// The state is one lock for a whole look at a window, waits included.
#![allow(clippy::significant_drop_tightening)]

pub(super) mod act;
mod front;
mod names;
mod place;
mod read;
mod shown;
mod system;
mod text;
mod wait;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, PoisonError,
    },
    time::{Duration, Instant},
};

use hamnava_platform::{
    ActOutcome, ControlNode, ControlOrigin, ControlRole, ControlSource, ControlTarget, ControlVerb,
    MonitorBounds, PlatformBackend, PlatformError, WindowControls,
};
use tokio::sync::Mutex;

use self::{
    names::{is_number, label, pick, Pick},
    place::Place,
    shown::Shown,
    text::{is_line, is_picture, pick_line},
};
use crate::{
    agent_safety::{missing_permission, FrontWindow, LiveSafety},
    control_map::{Control, ControlId, ControlMap, Diff},
};

/// How long a planned name may take to appear.
const NAMED_WAIT: Duration = Duration::from_secs(2);
/// Pause between two looks at a window.
const POLL: Duration = Duration::from_millis(250);
/// How long an app gets to react before it is read again, and how long it may
/// take to come to rest.
const REACT: Duration = Duration::from_millis(120);
const SETTLED_BY: Duration = Duration::from_millis(600);
/// A full read slower than this is tried on the changed part first.
const SLOW_READ_MS: u32 = 300;
/// How many controls that are gone are remembered by name.
const MAX_GONE: usize = 5_000;

/// The controls of other programs' windows, for one run.
pub(super) struct Controls {
    /// The same one for the whole run: it holds the elements behind the keys.
    source: Box<dyn ControlSource>,
    platform: Arc<dyn PlatformBackend>,
    safety: Arc<LiveSafety>,
    state: Mutex<State>,
    /// Screen text for the agent, kept out of results, which are stored.
    notes: std::sync::Mutex<Vec<String>>,
    /// Whether a target was not found since this was last asked.
    missed: AtomicBool,
}

struct State {
    map: ControlMap,
    place: Place,
    /// Kind and name of the controls that are gone.
    gone: HashMap<ControlId, String>,
    shown: Shown,
    /// Targets that were found at some time.
    met: HashMap<String, Met>,
}

/// The window in front in words.
pub(super) struct View {
    pub text: String,
    /// Whether little more than the menu bar could be read.
    pub needs_picture: bool,
}

/// What a target was when it was last found.
enum Met {
    /// One control, not a menu entry, and the window it was in.
    Control(ControlId, String),
    /// Text that only the picture of a window shows.
    InPicture,
    /// A menu entry, or several controls.
    Other,
}

impl State {
    fn new() -> Self {
        Self {
            map: ControlMap::new(),
            place: Place::Start,
            gone: HashMap::new(),
            shown: Shown::default(),
            met: HashMap::new(),
        }
    }

    /// Remembers what was found for `target`, if anything was.
    fn meet(&mut self, target: &str, found: &Pick) {
        let id = match found {
            Pick::One(id) => Some(*id),
            Pick::Equal => None,
            Pick::Close(_) | Pick::Several | Pick::None => return,
        };
        let Some(window) = self.map.current().map(|window| &window.window_id) else {
            return;
        };
        let met = match id {
            _ if is_picture(window) => Met::InPicture,
            Some(id) if !self.map.menu_entries(window).contains(&id) => {
                Met::Control(id, window.clone())
            }
            _ => Met::Other,
        };
        self.met.insert(target.to_owned(), met);
    }

    /// The control of this window that was last found under that name.
    fn met_in(&self, target: &str, window_id: &str) -> Option<ControlId> {
        match self.met.get(target)? {
            Met::Control(id, window) if window == window_id => Some(*id),
            _ => None,
        }
    }

    fn remember_gone(&mut self, diff: &Diff) {
        if self.gone.len() > MAX_GONE {
            self.gone.clear();
        }
        let gone = diff.removed.iter().map(|gone| (gone.id, gone.what.clone()));
        self.gone.extend(gone);
    }
}

/// A control that was just read, and the window it is in.
#[derive(Clone)]
struct Aim {
    window: FrontWindow,
    id: ControlId,
    node: ControlNode,
    /// Its number, kind and name, such as `#63 button "Save"`.
    label: String,
    /// Where the window is, when its controls could be read.
    frame: Option<MonitorBounds>,
}

impl Aim {
    /// Whether it is a line in a picture, which can only be clicked.
    fn is_line(&self) -> bool {
        self.node.origin == ControlOrigin::RecognisedText
    }

    fn target(&self) -> ControlTarget {
        ControlTarget {
            window_id: self.window.id.clone(),
            key: self.node.key.clone(),
            role: self.node.role,
            name: self.node.name.clone(),
        }
    }
}

enum Found {
    Control(Box<Aim>),
    /// Nothing in this window is called that. Also where the window is, when
    /// its controls could be read.
    NotInMap(FrontWindow, Option<MonitorBounds>),
}

/// The window in front and the ids of all that are open.
struct Seen {
    window: FrontWindow,
    open: Vec<String>,
}

impl Controls {
    /// `None` where the platform cannot read controls.
    pub(super) fn new(platform: Arc<dyn PlatformBackend>, safety: Arc<LiveSafety>) -> Option<Self> {
        Some(Self {
            source: platform.controls()?,
            platform,
            safety,
            state: Mutex::new(State::new()),
            notes: std::sync::Mutex::default(),
            missed: AtomicBool::new(false),
        })
    }

    /// Screen text for the agent since this was last asked.
    pub(super) fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Tells the agent something about controls, and remembers which ones it
    /// then knows.
    fn tell(&self, state: &mut State, text: String) {
        state.shown.add(&state.map, &text);
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text);
    }

    /// Tells the agent which control a result means.
    async fn tell_label(&self, aim: &Aim) {
        let label = aim.label.clone();
        self.tell(&mut *self.state.lock().await, label);
    }

    /// The name and kind of a control number in the current window, such as
    /// `User name edit`, for the permission card.
    pub(super) fn name_of(&self, target: &str) -> Option<String> {
        if !is_number(target) {
            return None;
        }
        // Nothing else uses the map while a card is made.
        let mut state = self.state.try_lock().ok()?;
        let Pick::One(id) = pick(&state.map, target) else {
            return None;
        };
        // What the agent meant: if that changed since, the step is refused.
        let State { map, shown, .. } = &mut *state;
        let line = shown.on_card(map, id)?;
        drop(state);
        let label = label(&line);
        (!label.name.is_empty()).then(|| format!("{} {}", label.name, label.kind))
    }

    /// The agent makes its next plan now, so it knows all it was told.
    pub(super) async fn planning(&self) {
        self.state.lock().await.shown.seen();
    }

    /// Reads a window again, after a slow read first only the part around
    /// `near`. Returns whether nothing had changed.
    async fn refresh(
        &self,
        state: &mut State,
        window_id: &str,
        near: Option<ControlId>,
    ) -> Result<bool, String> {
        let part = near
            .and_then(|id| slow_part(&state.map, window_id, id))
            .map(|part| (part.id, part.node.key.clone()));
        if let Some((part, key)) = part {
            if let Ok(read) = self.source.read_part(window_id, &key).await {
                let menus_cut = read.menus_cut;
                let diff = state.map.apply_part(part, read);
                if !menus_cut {
                    state.remember_gone(&diff);
                }
                return Ok(is_quiet(&diff));
            }
        }
        let read = self.source.read(window_id).await.map_err(|error| {
            tracing::debug!(target: "hamnava_agent::controls", "a window could not be read");
            reason(&error)
        })?;
        apply(state, window_id, read)
    }

    /// Reads `window_id` until two reads in a row are equal, or for about
    /// 600 ms. `near` is the control that was used.
    async fn settle(
        &self,
        state: &mut State,
        window_id: &str,
        mut near: Option<ControlId>,
    ) -> Result<(), String> {
        tokio::time::sleep(REACT).await;
        let started = Instant::now();
        loop {
            let reading = Instant::now();
            let was_part = near
                .take()
                .filter(|id| slow_part(&state.map, window_id, *id).is_some());
            let quiet = self.refresh(state, window_id, was_part).await?;
            if was_part.is_some() {
                // Only a full read shows what is new elsewhere in the window.
                continue;
            }
            if quiet || started.elapsed() + reading.elapsed() > SETTLED_BY {
                return Ok(());
            }
        }
    }

    /// The window in front for the next plan, read until it is at rest.
    /// `None` when it cannot be read well, may not be read, or is Hamnava's
    /// to leave alone; a screenshot has to do then.
    pub(super) async fn screen_now(&self, request: &str) -> Option<View> {
        let mut state = self.state.lock().await;
        let seen = self.look_at_front(&state.place, false).await.ok()?;
        // The agent is about to see this window, so its next steps mean it.
        state.place.settle(&seen.window, seen.open);
        self.settle(&mut state, &seen.window.id, None).await.ok()?;
        tracing::debug!(
            target: "hamnava_agent::controls",
            blind = state.map.blind(),
            unreadable_area = state.map.unreadable_area().is_some(),
            "looked at the window in front"
        );
        view(&mut state, request)
    }

    /// The same from what was just read.
    pub(super) async fn view(&self, request: &str) -> Option<View> {
        view(&mut *self.state.lock().await, request)
    }

    /// Whether a target was not found since this was last asked.
    pub(super) fn take_missed(&self) -> bool {
        self.missed.swap(false, Ordering::Relaxed)
    }

    /// The control a planned step means, freshly read. A name may take up to
    /// two seconds to appear; until then only that exact name counts.
    async fn target(&self, target: &str) -> Result<Found, String> {
        let mut state = self.state.lock().await;
        let started = Instant::now();
        let (seen, found) = loop {
            let seen = self.planned_front(&state.place, true).await?;
            let read = self.refresh(&mut state, &seen.window.id, None).await;
            let found = read.map(|_| pick(&state.map, target));
            let last = is_number(target) || started.elapsed() >= NAMED_WAIT;
            if last || matches!(found, Ok(Pick::One(_) | Pick::Equal)) {
                break (seen, found);
            }
            tokio::time::sleep(POLL).await;
        };
        let mut found = found;
        let frame = found.as_ref().ok().and_then(|_| frame(&state.map));
        if matches!(found, Ok(Pick::None) | Err(_))
            && (!is_number(target) || is_line(&state.map, target))
            && needs_picture(&state.map, &found)
            && self.read_text(&mut state, &seen.window).await.is_ok()
        {
            found = Ok(pick_line(&state.map, target));
        }
        if let Ok(Pick::One(id)) = found {
            self.as_shown(&mut state, target, id)?;
        }
        if let Ok(found) = &found {
            state.meet(target, found);
        }
        let found = match found {
            Ok(Pick::One(id)) => aim(&state.map, id, &seen.window, frame).map_or_else(
                || Found::NotInMap(seen.window.clone(), frame),
                Found::Control,
            ),
            Ok(Pick::Equal | Pick::Several) => {
                self.miss();
                let all = state.map.find(target);
                self.tell(&mut state, all);
                return Err("Several controls fit that name, so nothing was done. They are listed next: use the number of one.".into());
            }
            Ok(Pick::Close(id)) => {
                self.miss();
                let closest = format!("{} {}", state.map.line(id), state.map.place(id));
                self.tell(&mut state, closest);
                return Err("No control has exactly that name, so nothing was done. The closest one is listed next: use its number if it is the right one.".into());
            }
            Ok(Pick::None) if is_number(target) => {
                self.miss();
                return Err(self.gone(&mut state, target));
            }
            Err(reason) if is_number(target) => {
                self.miss();
                return Err(format!(
                    "The window could not be read ({reason}). Nothing was done."
                ));
            }
            Ok(Pick::None) | Err(_) => {
                self.miss();
                Found::NotInMap(seen.window.clone(), frame)
            }
        };
        state.place.settle(&seen.window, seen.open);
        drop(state);
        Ok(found)
    }

    /// The control `click_on` means in `window_id`, without waiting for it.
    /// `None` when the map has no control of exactly that name.
    async fn glance(
        &self,
        target: &str,
        window_id: Option<&str>,
    ) -> Result<Option<Box<Aim>>, String> {
        let mut state = self.state.lock().await;
        let Ok(seen) = self.look_at_front(&Place::Any, false).await else {
            return Ok(None);
        };
        if window_id.is_some_and(|id| id != seen.window.id)
            || self
                .refresh(&mut state, &seen.window.id, None)
                .await
                .is_err()
        {
            return Ok(None);
        }
        let frame = frame(&state.map);
        let mut found = pick(&state.map, target);
        if found == Pick::None
            && state.map.blind()
            && self.read_text(&mut state, &seen.window).await.is_ok()
        {
            found = pick_line(&state.map, target);
        }
        if let Pick::One(id) = found {
            self.as_shown(&mut state, target, id)?;
        }
        match found {
            Pick::One(id) => Ok(aim(&state.map, id, &seen.window, frame)),
            Pick::Equal => {
                self.miss();
                let all = state.map.find(target);
                self.tell(&mut state, all);
                Err("Several controls have that name, so nothing was clicked. They are listed next: use use_control with the number of one.".into())
            }
            Pick::None if is_number(target) => Err(self.gone(&mut state, target)),
            Pick::Close(_) | Pick::Several | Pick::None => Ok(None),
        }
    }

    /// Why a number means nothing in the current window, with the control
    /// that is most like the one it was.
    fn gone(&self, state: &mut State, target: &str) -> String {
        let id = target.parse::<ControlId>().ok();
        if id.is_some_and(|id| state.map.get(id).is_some()) {
            return format!("{target} is in another window. Nothing was done.");
        }
        let Some(what) = id.and_then(|id| state.gone.get(&id)) else {
            return format!("There is no control {target} here. Nothing was done.");
        };
        let like = state.map.find(what);
        let closest = like.lines().next().unwrap_or_default();
        if closest.starts_with('#') {
            let closest = format!("Most like {target}: {closest}");
            self.tell(state, closest);
        }
        format!("{target} is not there any more. Nothing was done.")
    }

    /// Refuses a number that now means something else than what the agent, or
    /// the user on the card, was shown.
    fn as_shown(&self, state: &mut State, target: &str, id: ControlId) -> Result<(), String> {
        if !is_number(target) || state.shown.is_same(&state.map, id) {
            return Ok(());
        }
        self.miss();
        let line = state.map.line(id);
        self.tell(state, line);
        Err(format!(
            "{target} is not the control it was when it was last shown. Nothing was done. It is listed next as it is now."
        ))
    }

    /// Whether a click here would go to the program of this window.
    async fn takes_click(&self, window_id: &str, (x, y): (i64, i64)) -> bool {
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return false;
        };
        matches!(self.source.takes_click(window_id, x, y).await, Ok(true))
    }

    /// Whether a click here would surely not go to Hamnava itself.
    async fn misses_hamnava(&self, (x, y): (i64, i64)) -> bool {
        let (Ok(x), Ok(y)) = (i32::try_from(x), i32::try_from(y)) else {
            return false;
        };
        matches!(self.source.hamnava_takes_click(x, y).await, Ok(false))
    }

    fn miss(&self) {
        self.missed.store(true, Ordering::Relaxed);
    }

    /// Uses a control once. An error says whether it can have had an effect.
    async fn act(
        &self,
        aim: &Aim,
        verb: ControlVerb,
        text: Option<&str>,
    ) -> Result<ActOutcome, String> {
        let result = self.source.act(&aim.target(), verb, text).await;
        result.map_err(|error| match &error {
            PlatformError::Unavailable(_) | PlatformError::PermissionDenied(_) => {
                format!("{}. Nothing was done.", reason(&error))
            }
            error => format!(
                "{}. It may have worked: look at the window before you do it again.",
                reason(error)
            ),
        })
    }

    /// Reads what an action changed. The window in front can be a new dialog;
    /// another program's window is left alone. That a window cannot be read
    /// now says nothing about the action.
    async fn after_act(&self, aim: &Aim) {
        let mut state = self.state.lock().await;
        tokio::time::sleep(REACT).await;
        let Ok(seen) = self.planned_front(&state.place, false).await else {
            return;
        };
        let near = (seen.window.id == aim.window.id).then_some(aim.id);
        let _ = self.settle(&mut state, &seen.window.id, near).await;
    }

    /// The control again after a new read of its window.
    async fn read_back(&self, aim: &Aim) -> Option<Control> {
        let mut state = self.state.lock().await;
        self.refresh(&mut state, &aim.window.id, None).await.ok()?;
        state.map.get(aim.id).cloned()
    }

    /// The same control after a new read, as it is now. An error when another
    /// one took its place, such as in a list that uses its rows again.
    async fn same_again(&self, aim: &Aim) -> Result<Aim, String> {
        const CHANGED: &str = "That control changed meanwhile. Nothing was clicked.";
        let mut state = self.state.lock().await;
        self.refresh(&mut state, &aim.window.id, None).await?;
        let now = state
            .map
            .get(aim.id)
            .filter(|now| is_same(now, aim) && now.node.enabled)
            .ok_or(CHANGED)?;
        Ok(Aim {
            node: now.node.clone(),
            ..aim.clone()
        })
    }

    /// Whether the keyboard is surely in this control or in something inside
    /// it. `focus_id` is the system's identity of the focused element.
    async fn has_keyboard(&self, aim: &Aim, focus_id: &[i32]) -> bool {
        let mut state = self.state.lock().await;
        if self
            .refresh(&mut state, &aim.window.id, None)
            .await
            .is_err()
        {
            return false;
        }
        let map = &state.map;
        let field = map.get(aim.id).filter(|now| is_same(now, aim));
        let mut todo: Vec<&Control> = field.into_iter().collect();
        while let Some(control) = todo.pop() {
            if control.node.password {
                return false;
            }
            let same = !focus_id.is_empty() && control.node.key.0 == focus_id;
            if same || (focus_id.is_empty() && control.node.focused) {
                return true;
            }
            todo.extend(map.children(Some(control.id)));
        }
        false
    }
}

fn is_same(now: &Control, aim: &Aim) -> bool {
    now.node.role == aim.node.role && now.node.name == aim.node.name
}

fn view(state: &mut State, request: &str) -> Option<View> {
    let changes = state.map.take_changes();
    let needs_picture = state.map.blind();
    if needs_picture && !state.map.has_only_menus() {
        return None;
    }
    let text = state.map.screen_now(&changes, request);
    state.shown.add(&state.map, &text);
    Some(View {
        text,
        needs_picture,
    })
}

/// Takes in a full read of `window_id`. Returns whether nothing had changed.
fn apply(state: &mut State, window_id: &str, read: WindowControls) -> Result<bool, String> {
    if read.window_id != window_id {
        return Err("another window was read".into());
    }
    let (ms, count, is_cut) = (read.read_ms, read.nodes.len(), read.truncated);
    let menus = if read.menus_cut {
        state.map.menu_entries(window_id)
    } else {
        HashSet::new()
    };
    let diff = state.map.apply(read);
    // What an incomplete read leaves out may still be there.
    if !is_cut {
        let mut sure = diff.clone();
        sure.removed.retain(|gone| !menus.contains(&gone.id));
        state.remember_gone(&sure);
    }
    tracing::debug!(
        target: "hamnava_agent::controls",
        ms,
        count,
        added = diff.added.len(),
        changed = diff.changed.len(),
        removed = diff.removed.len(),
        "window read"
    );
    Ok(is_quiet(&diff))
}

fn is_quiet(diff: &Diff) -> bool {
    diff.added.is_empty() && diff.changed.is_empty() && diff.removed.is_empty()
}

/// The part that holds `id`, when reading the whole window takes long.
fn slow_part<'map>(map: &'map ControlMap, window_id: &str, id: ControlId) -> Option<&'map Control> {
    let window = map.current()?;
    if window.window_id != window_id
        || window.read_ms <= SLOW_READ_MS
        || map.window_of(id) != Some(window_id)
    {
        return None;
    }
    let control = map.get(id)?;
    // The outermost control is the window, and reading that is a full read.
    control
        .parent
        .and_then(|outer| map.get(outer))
        .filter(|outer| outer.parent.is_some())
        .or(Some(control))
}

fn aim(
    map: &ControlMap,
    id: ControlId,
    window: &FrontWindow,
    frame: Option<MonitorBounds>,
) -> Option<Box<Aim>> {
    let control = map.get(id)?;
    Some(Box::new(Aim {
        window: window.clone(),
        id,
        node: control.node.clone(),
        label: label(&map.line(id)).to_string(),
        frame,
    }))
}

/// Where the current window is.
fn frame(map: &ControlMap) -> Option<MonitorBounds> {
    let outer = map.children(None);
    let window = outer.first()?;
    matches!(window.node.role, ControlRole::Window | ControlRole::Dialog)
        .then_some(window.node.bounds)
}

/// Whether the picture of a window says more than its controls: they could
/// not be read, or there are too few. Otherwise no picture is taken.
fn needs_picture<T>(map: &ControlMap, read: &Result<T, String>) -> bool {
    read.is_err() || map.blind()
}

/// What a platform error says, without its prefix.
fn reason(error: &PlatformError) -> String {
    match error {
        PlatformError::Unavailable(reason)
        | PlatformError::ResultUnknown(reason)
        | PlatformError::Portal(reason) => reason.clone(),
        PlatformError::PermissionDenied(name) => missing_permission(name),
        PlatformError::Io(error) => error.to_string(),
    }
}
