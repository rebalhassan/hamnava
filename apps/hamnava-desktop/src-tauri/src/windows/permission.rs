//! Pre-created notch prompt hanging from the top-centre of the cursor's
//! monitor. It holds everything that needs the user: the agent's confirm
//! requests and questions, the provider disclosure, errors (dismissed with OK) and the
//! "speaking" notice with its Stop button. Hidden while there is none.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use hamnava_core::CoreEvent;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, Window};

use crate::bridge::window_guard::{require_window, WindowError};

/// Window label of the notch prompt.
pub const PERMISSION_LABEL: &str = "permission";
/// Logical width; the page sets the height to fit what it shows.
const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 120.0;

/// What the panel wants shown beside any confirm request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// An error to show until the user presses OK.
    pub error: Option<String>,
    /// Where a cloud request would go, while the user decides whether to send it.
    pub disclosure: Option<String>,
    /// "Speaking" or "Preparing speech" while a reply is read aloud.
    pub speaking: Option<String>,
}

impl Notice {
    const fn is_empty(&self) -> bool {
        self.error.is_none() && self.disclosure.is_none() && self.speaking.is_none()
    }
}

/// The user's answer to a notice, passed back to the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeReply {
    /// Send the disclosed request.
    Send,
    /// Do not send it.
    Cancel,
    /// The error was read.
    Dismiss,
    /// Stop speaking.
    StopSpeech,
}

/// Whether a confirm request is open, and the panel's latest notice.
#[derive(Debug, Default)]
pub struct NotchState {
    confirm: AtomicBool,
    /// A question is open and needs the keyboard; otherwise the notch must
    /// never take focus from the app the agent is working in.
    typing: AtomicBool,
    /// The background worker whose card is open, 0 for the main agent's.
    /// Worker cards show while the session is idle, so no state change
    /// clears them: the worker moving on does.
    worker_card: AtomicU32,
    notice: Mutex<Notice>,
}

impl NotchState {
    fn visible(&self) -> bool {
        self.confirm.load(Ordering::Acquire)
            || !self
                .notice
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }
}

/// Builds the hidden notch once at startup.
///
/// # Errors
/// Returns Tauri's error if the window cannot be created.
pub fn create_permission_window(app: &AppHandle) -> tauri::Result<()> {
    app.manage(NotchState::default());
    let window =
        WebviewWindowBuilder::new(app, PERMISSION_LABEL, WebviewUrl::App("index.html".into()))
            .additional_browser_args(super::BROWSER_ARGS)
            .title("Hamnava — Permission")
            .transparent(true)
            .shadow(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .focusable(false)
            .inner_size(WIDTH, HEIGHT)
            // The agent must never see, and so never "click", its own permission prompt.
            .content_protected(true)
            .visible(false)
            .build()?;
    #[cfg(target_os = "macos")]
    super::macos::configure_overlay(&window);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    Ok(())
}

/// Opens the notch for a confirm request and clears it once the session
/// moves on (decided, aborted or finished).
pub fn follow(app: &AppHandle, event: &CoreEvent) {
    let Some(state) = app.try_state::<NotchState>() else {
        return;
    };
    match event {
        // A question needs typing, so it takes focus; a confirm is a click and
        // leaves the keyboard with the app the agent is working in.
        CoreEvent::ConfirmRequested { .. } | CoreEvent::QuestionAsked { .. } => {
            let worker = match event {
                CoreEvent::ConfirmRequested {
                    worker: Some(label),
                    ..
                } => label.id.0,
                _ => 0,
            };
            state.worker_card.store(worker, Ordering::Release);
            state.confirm.store(true, Ordering::Release);
            state.typing.store(
                matches!(event, CoreEvent::QuestionAsked { .. }),
                Ordering::Release,
            );
            if let Err(err) = app.emit_to(PERMISSION_LABEL, "core-event", event) {
                tracing::warn!(%err, "permission request emit failed");
            }
            sync(app, matches!(event, CoreEvent::QuestionAsked { .. }));
        }
        CoreEvent::StateChanged { .. }
        | CoreEvent::ResponseComplete { .. }
        | CoreEvent::Failed { .. }
            if !awaiting(event) && state.confirm.swap(false, Ordering::AcqRel) =>
        {
            state.typing.store(false, Ordering::Release);
            state.worker_card.store(0, Ordering::Release);
            let _ = app.emit_to(PERMISSION_LABEL, "notch-confirm-clear", ());
            sync(app, false);
        }
        // The worker whose card is open was answered, stopped or ended.
        CoreEvent::WorkerStatusChanged { id, .. } | CoreEvent::WorkerEnded { id, .. }
            if worker_moved_on(event)
                && id.0 != 0
                && state
                    .worker_card
                    .compare_exchange(id.0, 0, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok() =>
        {
            state.confirm.store(false, Ordering::Release);
            state.typing.store(false, Ordering::Release);
            let _ = app.emit_to(PERMISSION_LABEL, "notch-confirm-clear", ());
            sync(app, false);
        }
        _ => {}
    }
}

/// A worker event that means it no longer waits on its card.
const fn worker_moved_on(event: &CoreEvent) -> bool {
    !matches!(
        event,
        CoreEvent::WorkerStatusChanged {
            status: hamnava_core::agents::WorkerStatus::WaitingApproval,
            ..
        }
    )
}

const fn awaiting(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::StateChanged {
            to: hamnava_core::SessionState::Agent(
                hamnava_core::AgentState::AwaitingConfirm
                    | hamnava_core::AgentState::AwaitingAnswer
            ),
            ..
        }
    )
}

/// True while the notch shows anything; the pet stops trailing the cursor
/// meanwhile so it never sits under the pointer on the way to a button.
pub fn is_open(app: &AppHandle) -> bool {
    app.try_state::<NotchState>()
        .is_some_and(|state| state.visible())
}

/// Replaces what the panel shows in the notch.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] if called from any window other than `panel`.
// Owned `Window`/`State`: Tauri command arguments.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub fn notch_notice(
    window: Window,
    state: State<'_, NotchState>,
    notice: Notice,
) -> Result<(), WindowError> {
    require_window(&window, &["panel"])?;
    let app = window.app_handle();
    let _ = app.emit_to(PERMISSION_LABEL, "notch-notice", &notice);
    *state.notice.lock().unwrap_or_else(PoisonError::into_inner) = notice;
    sync(app, false);
    Ok(())
}

/// Passes the user's answer to a notice back to the panel.
///
/// # Errors
/// Returns [`WindowError::Forbidden`] if called from any window other than the notch.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
pub fn notch_reply(window: Window, reply: NoticeReply) -> Result<(), WindowError> {
    require_window(&window, &[PERMISSION_LABEL])?;
    let _ = window.app_handle().emit_to("panel", "notch-reply", reply);
    Ok(())
}

/// Shows the notch top-centre, flush with the top edge, or hides it when
/// there is nothing left in it. `focus` for decisions taken with the keyboard.
fn sync(app: &AppHandle, focus: bool) {
    let state = app.state::<NotchState>();
    let visible = state.visible();
    let typing = state.typing.load(Ordering::Acquire);
    let handle = app.clone();
    let dispatched = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(PERMISSION_LABEL) else {
            tracing::warn!("notch window missing");
            return;
        };
        if !visible {
            let _ = window.hide();
            return;
        }
        let monitor = super::cursor_monitor(&handle);
        let shown = (|| -> tauri::Result<()> {
            // Showing a focusable window activates it on Windows, so every
            // "Speaking" notice or confirm card stole the agent's target app.
            window.set_focusable(typing)?;
            if !window.is_visible()? {
                let position = monitor.map(|monitor| {
                    let scale = monitor.scale_factor();
                    let x = f64::from(monitor.position().x)
                        + WIDTH.mul_add(-scale, f64::from(monitor.size().width)) / 2.0;
                    let y = f64::from(monitor.position().y);
                    let size = tauri::PhysicalSize::new(WIDTH * scale, HEIGHT * scale);
                    super::on_monitor(tauri::PhysicalPosition::new(x, y), size, scale).0
                });
                if let Some(position) = position {
                    window.set_position(position)?;
                }
                window.show()?;
                // Again once mapped: GNOME's extension can only move a shown window.
                if let Some(position) = position {
                    super::place(&window, position)?;
                }
            }
            if focus && typing {
                window.set_focus()?;
            }
            Ok(())
        })();
        if let Err(err) = shown {
            tracing::warn!(%err, "notch failed to show");
        }
    });
    if let Err(err) = dispatched {
        tracing::warn!(%err, "notch dispatch failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_core::{AgentState, SessionState};

    #[test]
    fn stays_up_only_while_awaiting_a_decision() {
        let to = |to| CoreEvent::StateChanged {
            from: SessionState::Agent(AgentState::Planning),
            to,
        };
        assert!(awaiting(&to(SessionState::Agent(
            AgentState::AwaitingConfirm
        ))));
        assert!(awaiting(&to(SessionState::Agent(
            AgentState::AwaitingAnswer
        ))));
        assert!(!awaiting(&to(SessionState::Agent(AgentState::Executing))));
        assert!(!awaiting(&to(SessionState::Idle)));
    }

    #[test]
    fn shows_while_a_confirm_or_any_notice_is_open() {
        let state = NotchState::default();
        assert!(!state.visible());
        state.confirm.store(true, Ordering::Release);
        assert!(state.visible());
        state.confirm.store(false, Ordering::Release);
        state.notice.lock().unwrap().error = Some("Model unreachable".into());
        assert!(state.visible());
    }
}
