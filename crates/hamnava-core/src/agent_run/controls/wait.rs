//! Waits until a control reaches a state, and says only what was read.
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use hamnava_agent::ControlState;

use super::{
    names::{is_text, label, pick, Pick},
    needs_picture,
    text::{is_picture, pick_line},
    Controls, Met, Seen, State, POLL,
};
use crate::control_map::{Control, ControlId};

/// How long `wait_for` waits when the agent does not say.
const DEFAULT_WAIT_MS: u32 = 3_000;
/// What is known about a control that is waited for.
enum Look {
    /// The result, and the line of the control, which results leave out.
    Met(String, Option<String>),
    NotYet(String),
}

impl Look {
    fn met(result: &str) -> Self {
        Self::Met(result.to_owned(), None)
    }

    fn not_yet(why: &str) -> Self {
        Self::NotYet(why.to_owned())
    }
}

impl Controls {
    /// Answers `wait_for`.
    pub(in crate::agent_run) async fn wait_for(
        &self,
        target: &str,
        wanted: ControlState,
        text: Option<&str>,
        timeout_ms: Option<u32>,
    ) -> Result<String, String> {
        let timeout_ms = timeout_ms.unwrap_or(DEFAULT_WAIT_MS);
        let limit = Duration::from_millis(u64::from(timeout_ms));
        let started = Instant::now();
        let mut state = self.state.lock().await;
        loop {
            let why = match self.look_for(&mut state, target, wanted, text).await {
                Look::Met(result, line) => {
                    if let Some(line) = line {
                        self.tell(&mut state, line);
                    }
                    return Ok(result);
                }
                Look::NotYet(why) => why,
            };
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                let fits = format!("What fits now:\n{}", state.map.find(target));
                self.tell(&mut state, fits);
                drop(state);
                return Err(format!("Waited {timeout_ms} ms: {why}."));
            }
            tokio::time::sleep(left.min(POLL)).await;
        }
    }

    async fn look_for(
        &self,
        state: &mut State,
        target: &str,
        wanted: ControlState,
        text: Option<&str>,
    ) -> Look {
        // A window the agent has not seen may be read, but waiting for
        // something in it does not make it the one that the plan means.
        let seen = match self.look_at_front(&state.place, false).await {
            Ok(seen) if state.place.needs_look(&seen.window) => Ok(seen),
            Ok(seen) => state.place.check(&seen.window).map(|()| seen),
            Err(reason) => Err(reason),
        };
        let seen = match seen {
            Ok(seen) => seen,
            Err(reason) => return Look::NotYet(reason.trim_end_matches('.').to_owned()),
        };
        let before = pick(&state.map, target);
        state.meet(target, &before);
        let read = self.refresh(state, &seen.window.id, None).await;
        let is_cut = read.is_ok() && is_incomplete(state, target);
        let mut found = read
            .as_ref()
            .map_or(Pick::None, |_| pick(&state.map, target));
        let by_sight = found == Pick::None && needs_picture(&state.map, &read);
        // Without a picture the controls decide, if only what a menu bar does not
        // say is missing and the target was not seen in a picture before.
        let can_decide = wanted == ControlState::Gone
            && state.map.has_only_menus()
            && !matches!(state.met.get(target), Some(Met::InPicture));
        let mut has_picture = false;
        if by_sight {
            has_picture = self.read_text(state, &seen.window).await.is_ok();
            if has_picture {
                found = pick_line(&state.map, target);
            } else if read.is_err() || !can_decide {
                self.miss();
                return Look::not_yet("the window could not be read");
            }
        }
        if read.is_err() && found == Pick::None && wanted == ControlState::Gone {
            return Look::not_yet("the window could not be read");
        }
        state.meet(target, &found);
        let hit = match found {
            Pick::One(id) => Some(id),
            Pick::None => None,
            Pick::Equal if wanted == ControlState::Appears => {
                let look = Look::met("confirmed: several controls with that name are there");
                return self.met(state, &seen, look);
            }
            _ if wanted == ControlState::Gone => {
                return Look::not_yet("something with that name is still there")
            }
            Pick::Equal => return Look::not_yet("several controls have that name; use a number"),
            Pick::Close(_) | Pick::Several => {
                return Look::not_yet("only names with more words in them are there")
            }
        };
        let was_there = state.met.contains_key(target);
        let look = match (hit, wanted) {
            (None, ControlState::Gone) if is_cut => not_sure(state),
            (None, ControlState::Gone) => match self.is_gone(state, target, &seen).await {
                // A picture can be read wrongly.
                Look::Met(..) if has_picture => Look::met("not seen in the window"),
                Look::Met(..) if by_sight && !was_there => Look::met(NO_CONTROL),
                look => look,
            },
            (None, _) => {
                self.miss();
                Look::not_yet("it is not there")
            }
            (Some(_), ControlState::Gone) => Look::not_yet("it is still there"),
            (Some(id), wanted) => {
                self.state_of(state, id, &seen.window.id, wanted, text)
                    .await
            }
        };
        if matches!(look, Look::Met(..)) {
            self.met(state, &seen, look)
        } else {
            look
        }
    }

    fn met(&self, state: &mut State, seen: &Seen, look: Look) -> Look {
        self.missed.store(false, Ordering::Relaxed);
        if !state.place.needs_look(&seen.window) {
            state.place.settle(&seen.window, seen.open.clone());
        }
        look
    }

    /// Whether a control that is not in the front window is gone. It can
    /// still be in the window it was used in, behind this one.
    async fn is_gone(&self, state: &mut State, target: &str, seen: &Seen) -> Look {
        let known = target.parse::<ControlId>().ok();
        let other = match known {
            Some(id) if state.map.get(id).is_some() => state.map.window_of(id).map(str::to_owned),
            Some(id) if !state.gone.contains_key(&id) => {
                return Look::not_yet("that number is not known")
            }
            Some(_) => None,
            None => state.place.window().map(str::to_owned),
        };
        if let Some(other) = other.filter(|other| *other != seen.window.id) {
            if is_picture(&other) {
                return Look::not_yet("it was seen in another window");
            }
            match self.refresh(state, &other, None).await {
                Ok(_) if pick(&state.map, target) != Pick::None => {
                    return Look::not_yet("it is still there, behind the window in front")
                }
                Ok(_) if is_incomplete(state, target) => return not_sure(state),
                Err(_) if seen.open.contains(&other) => {
                    return Look::not_yet("the window it was in could not be read")
                }
                Ok(_) | Err(_) => {}
            }
        }
        let current = state.map.current();
        if let Some(window) = current.filter(|window| window.menus_cut && known.is_none()) {
            if let Some(id) = state.met_in(target, &window.window_id) {
                // A menu entry with that name can still be there.
                return Look::Met(
                    format!("confirmed: {id}, which had that name, is not there any more"),
                    None,
                );
            }
        }
        Look::met(if known.is_some() || state.met.contains_key(target) {
            "confirmed: it is not there any more"
        } else {
            "confirmed: it is not there"
        })
    }

    /// Whether a control that is there has the wanted state.
    async fn state_of(
        &self,
        state: &mut State,
        id: ControlId,
        window_id: &str,
        wanted: ControlState,
        text: Option<&str>,
    ) -> Look {
        if wanted == ControlState::HasText
            && state
                .map
                .get(id)
                .is_some_and(|control| !value_is_known(control))
        {
            // Values are left out of a read that takes too long; ask for this one.
            let key = state.map.get(id).map(|control| control.node.key.clone());
            if let Some(key) = key {
                if let Ok(read) = self.source.read_part(window_id, &key).await {
                    let menus_cut = read.menus_cut;
                    let diff = state.map.apply_part(id, read);
                    if !menus_cut {
                        state.remember_gone(&diff);
                    }
                }
            }
        }
        let Some(control) = state.map.get(id) else {
            return Look::not_yet("it is not there");
        };
        let node = &control.node;
        let (met, not_yet) = match wanted {
            ControlState::Appears => (true, ""),
            ControlState::Gone => (false, "it is still there"),
            ControlState::Enabled => (node.enabled, "it cannot be used yet"),
            ControlState::Checked => (node.checked == Some(true), "it is not ticked or chosen"),
            ControlState::Unchecked => (node.checked == Some(false), "it is not cleared"),
            ControlState::HasText if node.password => (false, "a password field is never read"),
            ControlState::HasText => (
                has_text(control, text.unwrap_or_default()),
                if value_is_known(control) {
                    "it does not have that text"
                } else {
                    "what text it has is not known"
                },
            ),
        };
        if !met {
            return Look::not_yet(not_yet);
        }
        let state_now = match wanted {
            ControlState::Enabled => "can be used",
            ControlState::Checked => "is ticked or chosen",
            ControlState::Unchecked => "is not ticked or chosen",
            ControlState::HasText => "has that text",
            ControlState::Appears | ControlState::Gone => "is there",
        };
        let line = state.map.line(id);
        Look::Met(
            format!("confirmed: {id} {state_now}"),
            Some(label(&line).to_string()),
        )
    }
}

/// What a complete read says about a window that may show more than its controls.
const NO_CONTROL: &str =
    "no such control is there; whether the window shows that text in another way could not be seen";

const TOO_LARGE: &str = "the window has too many controls to read them all, so that is not sure";

const MENUS_CUT: &str = "the app's menus could not be read whole, so that is not sure; for a control of the window itself use its number, if you have it";

/// Why a control that was not found may still be there.
fn not_sure(state: &State) -> Look {
    let is_cut = state.map.current().is_some_and(|window| window.truncated);
    Look::not_yet(if is_cut { TOO_LARGE } else { MENUS_CUT })
}

/// Whether the last read may have left `target` out.
fn is_incomplete(state: &State, target: &str) -> bool {
    state.map.current().is_some_and(|window| {
        // A number that was seen to go, other than a menu entry that may only
        // have been left out, is gone whatever the menus have. So is the control
        // that had the name.
        let is_gone = || {
            let id = target.parse::<ControlId>().ok();
            let id = id.or_else(|| state.met_in(target, &window.window_id));
            id.is_some_and(|id| state.gone.contains_key(&id))
        };
        window.truncated || (window.menus_cut && !is_gone())
    })
}

/// Whether the last read says what text the control has.
pub(super) const fn value_is_known(control: &Control) -> bool {
    (control.node.value.is_some() && !control.value_is_earlier) || is_text(control)
}

fn has_text(control: &Control, text: &str) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    let shown = if is_text(control) {
        Some(&control.node.name)
    } else {
        control.node.value.as_ref()
    };
    value_is_known(control) && shown.is_some_and(|shown| plain(shown).contains(&plain(text)))
}
