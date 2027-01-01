//! Finds, reads and waits for the controls of the window in front.
//!
//! Names, values and titles come from other programs. They reach the agent as
//! notes, which are marked as data and kept in memory only; errors and logs
//! never contain them.
// The state is one lock for a whole look at a window, waits included.
#![allow(clippy::significant_drop_tightening)]

mod act;
mod front;
mod names;
mod place;
mod system;
mod text;
mod wait;

use std::{
    collections::HashMap,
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
    text::{is_line, pick_line},
};
use crate::{
    agent_safety::{FrontWindow, LiveSafety},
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
}

impl State {
    fn new() -> Self {
        Self {
            map: ControlMap::new(),
            place: Place::Start,
            gone: HashMap::new(),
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

    fn note(&self, text: String) {
        self.notes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text);
    }

    /// The name and kind of a control number in the current window, such as
    /// `User name edit`, for the permission card.
    pub(super) fn name_of(&self, target: &str) -> Option<String> {
        if !is_number(target) {
            return None;
        }
        // Nothing else uses the map while a card is made.
        let state = self.state.try_lock().ok()?;
        let Pick::One(id) = pick(&state.map, target) else {
            return None;
        };
        let line = state.map.line(id);
        drop(state);
        let label = label(&line);
        (!label.name.is_empty()).then(|| format!("{} {}", label.name, label.kind))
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
                let diff = state.map.apply_part(part, read);
                state.remember_gone(&diff);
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
    pub(super) async fn screen_now(&self, request: &str) -> Option<String> {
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
        view(&mut state.map, request)
    }

    /// The same from what was just read.
    pub(super) async fn view(&self, request: &str) -> Option<String> {
        view(&mut self.state.lock().await.map, request)
    }

    /// Whether a target was not found since this was last asked.
    pub(super) fn take_missed(&self) -> bool {
        self.missed.swap(false, Ordering::Relaxed)
    }

    /// Answers `find_control`.
    pub(super) async fn find(&self, query: &str) -> Result<String, String> {
        let mut state = self.state.lock().await;
        let (window, read) = self.look_again(&mut state).await?;
        let mut found = read.as_ref().ok().map(|()| state.map.find(query));
        if needs_picture(&state.map, &read) && self.read_text(&mut state, &window).await.is_ok() {
            let lines = state.map.find(query);
            found = match found {
                Some(found) if found.starts_with('#') && lines.starts_with('#') => {
                    Some(format!("{found}\n{lines}"))
                }
                Some(found) if found.starts_with('#') => Some(found),
                _ => Some(lines),
            };
        }
        self.note(found.ok_or_else(|| read.err().unwrap_or_default())?);
        Ok("searched the window in front".into())
    }

    /// Answers `show_part`.
    pub(super) async fn part(&self, id: Option<&str>, request: &str) -> Result<String, String> {
        let number = id
            .map(str::parse::<ControlId>)
            .transpose()
            .map_err(|_| "show_part needs a number such as #51")?;
        let mut state = self.state.lock().await;
        let (window, read) = self.look_again(&mut state).await?;
        let wants_line = id.is_some_and(|id| is_line(&state.map, id));
        let mut part = match &read {
            Ok(()) if !wants_line => Some(state.map.part(number, request)?),
            _ => None,
        };
        if needs_picture(&state.map, &read)
            && (wants_line || number.is_none())
            && self.read_text(&mut state, &window).await.is_ok()
        {
            let lines = state.map.part(number, request)?;
            part = Some(part.map_or_else(
                || lines.clone(),
                |part| format!("{part}\nText in its picture:\n{lines}"),
            ));
        }
        let unread = || read.err().unwrap_or_else(|| "it could not be read".into());
        self.note(part.ok_or_else(unread)?);
        Ok("read the window in front".into())
    }

    /// Reads the window in front because the agent asked to see it, whichever
    /// it is now, and says whether its controls could be read.
    async fn look_again(
        &self,
        state: &mut State,
    ) -> Result<(FrontWindow, Result<(), String>), String> {
        let seen = self.look_at_front(&state.place, false).await?;
        let read = self.refresh(state, &seen.window.id, None).await;
        state.place.settle(&seen.window, seen.open);
        Ok((seen.window, read.map(|_| ())))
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
        let found = match found {
            Ok(Pick::One(id)) => aim(&state.map, id, &seen.window, frame).map_or_else(
                || Found::NotInMap(seen.window.clone(), frame),
                Found::Control,
            ),
            Ok(Pick::Equal | Pick::Several) => {
                self.miss();
                self.note(state.map.find(target));
                return Err("Several controls fit that name, so nothing was done. They are listed next: use the number of one.".into());
            }
            Ok(Pick::Close(id)) => {
                self.miss();
                self.note(format!("{} {}", state.map.line(id), state.map.place(id)));
                return Err("No control has exactly that name, so nothing was done. The closest one is listed next: use its number if it is the right one.".into());
            }
            Ok(Pick::None) if is_number(target) => {
                self.miss();
                return Err(self.gone(&state, target));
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
        match found {
            Pick::One(id) => Ok(aim(&state.map, id, &seen.window, frame)),
            Pick::Equal => {
                self.miss();
                self.note(state.map.find(target));
                Err("Several controls have that name, so nothing was clicked. They are listed next: use use_control with the number of one.".into())
            }
            Pick::None if is_number(target) => Err(self.gone(&state, target)),
            Pick::Close(_) | Pick::Several | Pick::None => Ok(None),
        }
    }

    /// Why a number means nothing in the current window, with the control
    /// that is most like the one it was.
    fn gone(&self, state: &State, target: &str) -> String {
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
            self.note(format!("Most like {target}: {closest}"));
        }
        format!("{target} is not there any more. Nothing was done.")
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
            PlatformError::Unavailable(reason) => {
                format!("{reason}. Nothing was done.")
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
        let mut todo: Vec<&Control> = map.get(aim.id).into_iter().collect();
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

fn view(map: &mut ControlMap, request: &str) -> Option<String> {
    let changes = map.take_changes();
    (!map.blind()).then(|| map.screen_now(&changes, request))
}

/// Takes in a full read of `window_id`. Returns whether nothing had changed.
fn apply(state: &mut State, window_id: &str, read: WindowControls) -> Result<bool, String> {
    if read.window_id != window_id {
        return Err("another window was read".into());
    }
    let (ms, count) = (read.read_ms, read.nodes.len());
    let diff = state.map.apply(read);
    state.remember_gone(&diff);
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
        | PlatformError::PermissionDenied(reason)
        | PlatformError::Portal(reason) => reason.clone(),
        PlatformError::Io(error) => error.to_string(),
    }
}
