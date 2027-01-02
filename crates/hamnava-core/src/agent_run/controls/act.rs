//! Uses one control for the agent: by its own action, or else by a guarded
//! click or typing on it.
use std::time::Duration;

use hamnava_agent::{ClickButton, ClickCount, ControlAction, ToolCall};
use hamnava_platform::{ActOutcome, ControlVerb, MonitorBounds};

use super::{
    super::{act, monitor_index, press, Actuator},
    front::FRONT_PAUSE,
    wait::value_is_known,
    Aim, Found,
};
use crate::agent_safety::KeyboardTarget;

/// The most that is typed when a field cannot be filled directly; the typing
/// limit for one second.
const MAX_TYPED: usize = 200;
/// How far a control may stick out of its own bounds, in pixels.
const EDGE: i64 = 2;

/// Hamnava's pet and agent tabs let clicks through until they notice the
/// pointer over them. They look every 50 ms, plus the time to change; see
/// `usePetClickThrough.ts` and `useTabsClickThrough.ts`.
const NOTICED: Duration = Duration::from_millis(150);

/// How often the mouse is looked at during a wait.
const MOUSE_LOOK: Duration = Duration::from_millis(50);

/// Selects all text in a field. On macOS, Ctrl+A only goes to its start.
pub(in crate::agent_run) const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "Super+A"
} else {
    "Ctrl+A"
};

/// The keys go to where the cursor is, and a press can put it anywhere.
const TYPE_IT_YOURSELF: &str = if cfg!(target_os = "macos") {
    "This field only takes typing, and that goes for one line of 200 characters at most. Nothing was done. For more, press the field, then press_keys Cmd+Down to add at the end or Cmd+A to replace all, then type_text for each part of a line. For a new line, use press_keys with Shift+Enter or Enter; Enter may send a form."
} else {
    "This field only takes typing, and that goes for one line of 200 characters at most. Nothing was done. For more, press the field, then press_keys Ctrl+End to add at the end or Ctrl+A to replace all, then type_text for each part of a line. For a new line, use press_keys with Shift+Enter or Enter; Enter may send a form."
};

const NO_INPUT: &str = "this platform cannot inject input";
const NO_CONTROLS: &str = "app controls are not available on this system";

/// What is at the point a click would land on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Target,
    Elsewhere,
    Unknown,
}

/// Who may get a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::agent_run) enum Receiver {
    /// Only the program of the window, for a control in it.
    Window,
    /// Any but Hamnava, for what was seen on the screen: it can be on the
    /// taskbar, the desktop or in another program's window.
    NotHamnava,
}

/// How a use ended, and what was done to the control.
struct Done {
    outcome: ActOutcome,
    what: &'static str,
}

impl Actuator {
    /// Answers the tools for controls and system commands. `None` for any
    /// other tool.
    pub(in crate::agent_run) async fn perform_control(
        &self,
        call: &ToolCall,
    ) -> Option<Result<String, String>> {
        let controls = self.controls.as_ref().ok_or(NO_CONTROLS);
        Some(match call {
            ToolCall::FindControl { query } => match controls {
                Ok(controls) => controls.find(query).await,
                Err(reason) => Err(reason.into()),
            },
            ToolCall::ShowPart { id } => match controls {
                Ok(controls) => {
                    let request = crate::prompt::current_request(&self.request);
                    controls.part(id.as_deref(), request).await
                }
                Err(reason) => Err(reason.into()),
            },
            ToolCall::WaitFor {
                target,
                state,
                text,
                timeout_ms,
            } => match controls {
                Ok(controls) => {
                    controls
                        .wait_for(target, *state, text.as_deref(), *timeout_ms)
                        .await
                }
                Err(reason) => Err(reason.into()),
            },
            ToolCall::UseControl {
                target,
                action,
                text,
            } => {
                self.use_control(call, target, *action, text.as_deref())
                    .await
            }
            ToolCall::SystemCommand { command, value } => {
                self.run_system_command(call, command, value.as_deref())
                    .await
            }
            _ => return None,
        })
    }

    async fn use_control(
        &self,
        call: &ToolCall,
        target: &str,
        action: ControlAction,
        text: Option<&str>,
    ) -> Result<String, String> {
        let controls = self.controls.as_ref().ok_or(NO_CONTROLS)?;
        let aim = match self.unless_taken(controls.target(target)).await? {
            Found::Control(aim) => aim,
            Found::NotInMap(window, frame) if action == ControlAction::Press => {
                return self.press_by_sight(call, target, &window.id, frame).await;
            }
            Found::NotInMap(..) => {
                return Err("No control has that name here. Nothing was done.".into())
            }
        };
        if !aim.node.enabled {
            return Err("That control is disabled. Nothing was done; wait_for it with the state enabled, or look what it needs.".into());
        }
        if action == ControlAction::Fill && aim.node.password {
            return Err("That may be a password field. Hamnava never fills those.".into());
        }
        // The window can have changed while the control was looked for.
        self.safety
            .guard_control(call, Some(&aim.window.id))
            .await?;
        if aim.is_line() && !matches!(action, ControlAction::Press | ControlAction::Select) {
            return Err(
                "That is text in the window's picture; it can only be pressed. Nothing was done."
                    .into(),
            );
        }
        let used = if aim.is_line() {
            ActOutcome::Unsupported
        } else {
            self.watched(controls.act(&aim, verb(action), text)).await?
        };
        let done = match used {
            ActOutcome::Unsupported => {
                let done = self.use_by_input(&aim, action, text).await?;
                controls.after_act(&aim).await;
                done
            }
            outcome => {
                controls.after_act(&aim).await;
                Done {
                    outcome,
                    what: past(action),
                }
            }
        };
        let outcome = match done.outcome {
            ActOutcome::Confirmed => "confirmed",
            ActOutcome::Sent | ActOutcome::Unsupported => "sent",
        };
        // The name goes to the agent only: results are stored.
        controls.tell_label(&aim).await;
        Ok(format!("{outcome}: {} {}", done.what, aim.id))
    }

    /// For a control without an action of its own. Nothing was done to it yet.
    async fn use_by_input(
        &self,
        aim: &Aim,
        action: ControlAction,
        text: Option<&str>,
    ) -> Result<Done, String> {
        match action {
            ControlAction::Press | ControlAction::Toggle | ControlAction::Select => {
                self.click_control(aim).await?;
                Ok(Done {
                    outcome: ActOutcome::Sent,
                    what: "clicked",
                })
            }
            ControlAction::Fill => self.fill_by_typing(aim, text.unwrap_or_default()).await,
            ControlAction::Expand | ControlAction::Collapse | ControlAction::Focus => Err(
                "That control does not offer this action. Nothing was done; press it instead."
                    .into(),
            ),
        }
    }

    /// Gives a field the keyboard, checks that, and types over what is in it.
    async fn fill_by_typing(&self, aim: &Aim, text: &str) -> Result<Done, String> {
        let controls = self.controls.as_ref().ok_or(NO_CONTROLS)?;
        // Enter or Tab would leave the field, or send what is in it.
        if text.chars().count() > MAX_TYPED || text.chars().any(char::is_control) {
            return Err(TYPE_IT_YOURSELF.into());
        }
        let not_typed = |reason: String| format!("Nothing was typed into the field: {reason}");
        // The platform checks that the field and its row are still the same.
        let focus = ToolCall::UseControl {
            target: aim.id.to_string(),
            action: ControlAction::Focus,
            text: None,
        };
        self.check_mouse().await.map_err(not_typed)?;
        self.safety
            .guard_control(&focus, Some(&aim.window.id))
            .await
            .map_err(not_typed)?;
        let focused = self
            .watched(controls.act(aim, ControlVerb::Focus, None))
            .await;
        if focused.map_err(not_typed)? != ActOutcome::Confirmed {
            return Err(not_typed("it may not have the keyboard.".into()));
        }
        self.unless_taken(async {
            tokio::time::sleep(super::REACT).await;
            Ok(())
        })
        .await
        .map_err(not_typed)?;
        // Samples of the mouse are lost when nobody looks at them for long. The
        // check right before the keys finds what was noticed here.
        let look = async {
            let keyboard = self
                .safety
                .capture_keyboard_target(aim.window.id.clone())
                .await?;
            let has_it = controls.has_keyboard(aim, &keyboard.focus_id).await;
            Ok::<_, String>((keyboard, has_it))
        };
        let (keyboard, has_it) = self.watched(look).await.map_err(not_typed)?;
        if !has_it {
            return Err(not_typed(
                "it is not certain that it has the keyboard.".into(),
            ));
        }
        let select = ToolCall::PressKeys {
            chord: SELECT_ALL.into(),
        };
        self.input(&select, &keyboard).await.map_err(not_typed)?;
        let replace = if text.is_empty() {
            ToolCall::PressKeys {
                chord: "Delete".into(),
            }
        } else {
            ToolCall::TypeText { text: text.into() }
        };
        self.input(&replace, &keyboard).await.map_err(|reason| {
            format!("The field may hold only a part of the text: {reason} Look at it first.")
        })?;
        tokio::time::sleep(super::REACT).await;
        let filled = controls.read_back(aim).await.is_some_and(|control| {
            value_is_known(&control) && control.node.value.as_deref() == Some(text)
        });
        Ok(if filled {
            Done {
                outcome: ActOutcome::Confirmed,
                what: "filled",
            }
        } else {
            Done {
                outcome: ActOutcome::Sent,
                what: "typed, not confirmed:",
            }
        })
    }

    /// Clicks the middle of a control that was just read.
    async fn click_control(&self, aim: &Aim) -> Result<(), String> {
        // The app was asked in between, and a list may have moved on. Lines of
        // a picture are not in a read.
        let now = if aim.is_line() {
            aim.clone()
        } else {
            let controls = self.controls.as_ref().ok_or(NO_CONTROLS)?;
            self.unless_taken(controls.same_again(aim)).await?
        };
        let click = self.click_at(now.node.bounds).await?;
        if !self.may_click(self.watched(self.hit(&now)).await) {
            return Err("Something else may be in front of that control. Nothing was done.".into());
        }
        self.click_in(&click, &aim.window.id, Receiver::Window)
            .await
    }

    /// Moves the pointer to where `click` goes, and clicks once it is certain
    /// that `receiver` gets it. `window_id` must still be in front. The pointer
    /// animation is left out: the control could move meanwhile.
    pub(in crate::agent_run) async fn click_in(
        &self,
        click: &ToolCall,
        window_id: &str,
        receiver: Receiver,
    ) -> Result<(), String> {
        let controls = self.controls.as_ref().ok_or(NO_CONTROLS)?;
        let injector = self.injector.as_ref().ok_or(NO_INPUT)?;
        let ToolCall::Click {
            u,
            v,
            monitor,
            button,
            count,
        } = click
        else {
            return Err("only a click can be made here".into());
        };
        let point = self.point_of(click).await?;
        let window = KeyboardTarget {
            window_id: window_id.to_owned(),
            focus_id: Vec::new(),
        };
        let there = ToolCall::MovePointer {
            u: *u,
            v: *v,
            monitor: monitor.clone(),
        };
        self.check_mouse().await?;
        self.safety.guard(&there, None).await?;
        act(injector, &there).await?;
        // That was Hamnava and not the user.
        super::super::rebaseline(self.pointer.as_deref());
        self.unless_taken(async {
            tokio::time::sleep(NOTICED).await;
            Ok(())
        })
        .await?;
        self.safety.guard(click, Some(&window)).await?;
        match receiver {
            Receiver::Window if !controls.takes_click(window_id, point).await => {
                return Err("Something else would get that click. Nothing was clicked.".into());
            }
            Receiver::NotHamnava if !controls.misses_hamnava(point).await => {
                return Err("Hamnava itself may be in front of that. Nothing was clicked. Look again, and use click with u, v if it is free.".into());
            }
            Receiver::Window | Receiver::NotHamnava => {}
        }
        press(injector, *button, *count).await
    }

    /// Typing through the guard, with nothing in between.
    async fn input(&self, call: &ToolCall, target: &KeyboardTarget) -> Result<(), String> {
        let injector = self.injector.as_ref().ok_or(NO_INPUT)?;
        self.check_mouse().await?;
        self.safety.guard(call, Some(target)).await?;
        act(injector, call).await
    }

    /// Refuses to go on once the user took the mouse, and stops the run.
    pub(super) async fn check_mouse(&self) -> Result<(), String> {
        let now = super::super::interference(self.pointer.as_deref()).await;
        let mut taken = self.taken.lock().map_err(|_| "mouse state unavailable")?;
        if taken.is_none() {
            *taken = now;
        }
        taken
            .as_ref()
            .map_or(Ok(()), |reason| Err(format!("not run: {reason}")))
    }

    /// Does `work`, which can change something and so is never broken off.
    /// When the user takes the mouse meanwhile, whatever comes next is stopped.
    pub(in crate::agent_run) async fn watched<T>(
        &self,
        work: impl std::future::Future<Output = T>,
    ) -> T {
        tokio::pin!(work);
        loop {
            tokio::select! {
                done = &mut work => {
                    drop(self.check_mouse().await);
                    return done;
                }
                // It is kept in `taken`, and the next check finds it there.
                () = tokio::time::sleep(MOUSE_LOOK) => drop(self.check_mouse().await),
            }
        }
    }

    /// Does `work`, which changes nothing, until the user takes the mouse.
    /// Looking all the time also keeps the samples from piling up.
    pub(in crate::agent_run) async fn unless_taken<T>(
        &self,
        work: impl std::future::Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        tokio::pin!(work);
        loop {
            tokio::select! {
                done = &mut work => {
                    self.check_mouse().await?;
                    return done;
                }
                () = tokio::time::sleep(MOUSE_LOOK) => self.check_mouse().await?,
            }
        }
    }

    /// A left click on the middle of `bounds`, which must be on a screen.
    async fn click_at(&self, bounds: MonitorBounds) -> Result<ToolCall, String> {
        if bounds.width == 0 || bounds.height == 0 {
            return Err("That control has no size on the screen. Nothing was done.".into());
        }
        let (x, y) = middle(bounds);
        for looked in [false, true] {
            if looked {
                // Only a capture tells which screen is in use.
                let _ = self.observe().await;
            }
            let monitor = *self
                .monitor
                .lock()
                .map_err(|_| "capture monitor unavailable")?;
            let screen = self.screen(monitor).await;
            if let Some((u, v)) = screen.and_then(|screen| part_of(screen, (x, y))) {
                return Ok(ToolCall::Click {
                    u,
                    v,
                    monitor: monitor.to_string(),
                    button: ClickButton::Left,
                    count: ClickCount::One,
                });
            }
        }
        Err("That control is not on the screen Hamnava sees. Nothing was done.".into())
    }

    /// Where a screen is.
    async fn screen(&self, monitor: u32) -> Option<MonitorBounds> {
        let platform = std::sync::Arc::clone(&self.platform);
        // xcap enumeration blocks; keep it off the runtime workers.
        tokio::task::spawn_blocking(move || platform.monitor_bounds(monitor))
            .await
            .ok()
            .flatten()
    }

    /// Where a click lands.
    async fn point_of(&self, click: &ToolCall) -> Result<(i64, i64), String> {
        const NO_SCREEN: &str = "The screen is not known. Nothing was done.";
        let ToolCall::Click { u, v, monitor, .. } = click else {
            return Err(NO_SCREEN.into());
        };
        let screen = self
            .screen(monitor_index(monitor)?)
            .await
            .ok_or(NO_SCREEN)?;
        // In range: the fractions are between 0 and 1.
        #[allow(clippy::cast_possible_truncation)]
        let along = |start: i32, size: u32, part: f64| {
            i64::from(start) + (f64::from(size) * part.clamp(0.0, 1.0)) as i64
        };
        Ok((
            along(screen.x, screen.width, *u),
            along(screen.y, screen.height, *v),
        ))
    }

    /// Windows answers nothing where Hamnava itself is on top, so there only
    /// a certain answer will do.
    fn may_click(&self, hit: Hit) -> bool {
        match hit {
            Hit::Target => true,
            Hit::Elsewhere => false,
            Hit::Unknown => !self.platform.requires_input_safety(),
        }
    }

    /// Asks the system what is at the middle of a control.
    async fn hit(&self, aim: &Aim) -> Hit {
        // A line is drawn on some larger control of the same window.
        let around = if aim.is_line() {
            aim.frame
        } else {
            Some(aim.node.bounds)
        };
        self.hit_at(middle(aim.node.bounds), around).await
    }

    /// Whether what is at a point lies inside `around`. Where that is not
    /// known, any other program's element counts.
    async fn hit_at(&self, (x, y): (i64, i64), around: Option<MonitorBounds>) -> Hit {
        let (Some(windows), Ok(x), Ok(y)) =
            (self.platform.windows(), i32::try_from(x), i32::try_from(y))
        else {
            return Hit::Unknown;
        };
        let mut found = windows.element_at(x, y).await;
        if !matches!(found, Ok(Some(_))) {
            // It also answers nothing while it is busy.
            tokio::time::sleep(FRONT_PAUSE).await;
            found = windows.element_at(x, y).await;
        }
        match found {
            Ok(Some(there)) if is_inside(there, around.unwrap_or(there), EDGE) => Hit::Target,
            Ok(Some(_)) => Hit::Elsewhere,
            Ok(None) | Err(_) => Hit::Unknown,
        }
    }

    /// The vision model's answer for a name that no control has.
    async fn press_by_sight(
        &self,
        call: &ToolCall,
        target: &str,
        window_id: &str,
        frame: Option<MonitorBounds>,
    ) -> Result<String, String> {
        let click = self
            .unless_taken(self.locate_by_sight(target, ClickButton::Left, ClickCount::One))
            .await
            .map_err(|_| "No control has that name here, and it was not seen on the screen either. Nothing was done.")?;
        let point = self.point_of(&click).await?;
        let is_outside = frame.is_some_and(|frame| part_of(frame, point).is_none());
        if is_outside || !self.may_click(self.hit_at(point, frame).await) {
            return Err("No control has that name here, and what was seen may be outside the window. Nothing was done.".into());
        }
        self.check_mouse().await?;
        self.safety.guard_control(call, Some(window_id)).await?;
        self.click_in(&click, window_id, Receiver::Window).await?;
        Ok("sent: clicked where it was seen on the screen".into())
    }

    /// The control that `click_on` means, as a click. `None` leaves it to the
    /// other ways of finding it.
    pub(in crate::agent_run) async fn locate_control(
        &self,
        description: &str,
        button: ClickButton,
        count: ClickCount,
        window: Option<&KeyboardTarget>,
    ) -> Result<Option<ToolCall>, String> {
        let Some(controls) = &self.controls else {
            return Ok(None);
        };
        let window = window.map(|window| window.window_id.as_str());
        let Some(aim) = controls.glance(description, window).await? else {
            return Ok(None);
        };
        let Ok(mut click) = self.click_at(aim.node.bounds).await else {
            return Ok(None);
        };
        if !self.may_click(self.hit(&aim).await) {
            return Ok(None);
        }
        if let ToolCall::Click {
            button: with,
            count: times,
            ..
        } = &mut click
        {
            (*with, *times) = (button, count);
        }
        Ok(Some(click))
    }
}

const fn verb(action: ControlAction) -> ControlVerb {
    match action {
        ControlAction::Press => ControlVerb::Press,
        ControlAction::Fill => ControlVerb::Fill,
        ControlAction::Toggle => ControlVerb::Toggle,
        ControlAction::Select => ControlVerb::Select,
        ControlAction::Expand => ControlVerb::Expand,
        ControlAction::Collapse => ControlVerb::Collapse,
        ControlAction::Focus => ControlVerb::Focus,
    }
}

const fn past(action: ControlAction) -> &'static str {
    match action {
        ControlAction::Press => "pressed",
        ControlAction::Fill => "filled",
        ControlAction::Toggle => "toggled",
        ControlAction::Select => "selected",
        ControlAction::Expand => "expanded",
        ControlAction::Collapse => "collapsed",
        ControlAction::Focus => "focused",
    }
}

fn middle(bounds: MonitorBounds) -> (i64, i64) {
    (
        i64::from(bounds.x) + i64::from(bounds.width) / 2,
        i64::from(bounds.y) + i64::from(bounds.height) / 2,
    )
}

/// A point as fractions of a screen, if it is on it.
fn part_of(screen: MonitorBounds, (x, y): (i64, i64)) -> Option<(f64, f64)> {
    let along = |at: i64, start: i32, size: u32| {
        let at = u32::try_from(at - i64::from(start)).ok()?;
        (at < size).then(|| f64::from(at) / f64::from(size))
    };
    Some((
        along(x, screen.x, screen.width)?,
        along(y, screen.y, screen.height)?,
    ))
}

/// Whether `inner` is in `outer`, give or take `slack` pixels.
fn is_inside(inner: MonitorBounds, outer: MonitorBounds, slack: i64) -> bool {
    let edges = |b: MonitorBounds| {
        let (left, top) = (i64::from(b.x), i64::from(b.y));
        (
            left,
            top,
            left + i64::from(b.width),
            top + i64::from(b.height),
        )
    };
    let (left, top, right, bottom) = edges(inner);
    let (outer_left, outer_top, outer_right, outer_bottom) = edges(outer);
    left >= outer_left - slack
        && top >= outer_top - slack
        && right <= outer_right + slack
        && bottom <= outer_bottom + slack
}
