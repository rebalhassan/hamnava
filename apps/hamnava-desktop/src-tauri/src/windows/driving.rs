//! Pre-created, click-through status window pinned top-centre: a notch that
//! shows "Listening", "Thinking" or, while the agent's plan uses computer-use
//! tools, "driving" plus a full-monitor edge vignette. Hidden once everything
//! finishes.
use std::sync::Mutex;

use hamnava_core::{AgentState, SessionState};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

/// Window label of the status bar.
pub const DRIVING_LABEL: &str = "driving";
/// Logical size of the bar's window; the notch is centred inside it.
const WIDTH: f64 = 560.0;
const HEIGHT: f64 = 96.0;

/// What the bar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The microphone is recording.
    Listening,
    /// Waiting on the model or a non-input tool.
    Thinking,
    /// The agent's plan uses computer-use tools: hands off the mouse.
    Working,
}

/// The inputs the bar's status is derived from.
#[derive(Debug, Default)]
pub struct StatusBar {
    inner: Mutex<Inputs>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Inputs {
    listening: bool,
    busy: bool,
    driving: bool,
    stop: Option<String>,
    shown: Option<Status>,
}

impl Inputs {
    const fn status(&self) -> Option<Status> {
        if self.listening {
            Some(Status::Listening)
        } else if self.busy && self.driving {
            Some(Status::Working)
        } else if self.busy {
            Some(Status::Thinking)
        } else {
            None
        }
    }
}

/// True while the session is working on a request without needing the user;
/// a confirm card or question hands control back, so the bar hides.
pub const fn is_busy(state: &SessionState) -> bool {
    !matches!(
        state,
        SessionState::Idle
            | SessionState::Agent(
                AgentState::AwaitingConfirm
                    | AgentState::AwaitingAnswer
                    | AgentState::Paused
                    | AgentState::Done
            )
    )
}

impl StatusBar {
    fn update(&self, app: &AppHandle, change: impl FnOnce(&mut Inputs)) {
        let Ok(mut inputs) = self.inner.lock() else {
            return;
        };
        change(&mut inputs);
        let next = inputs.status();
        if next == inputs.shown {
            return;
        }
        inputs.shown = next;
        let stop = (next == Some(Status::Working))
            .then(|| inputs.stop.clone())
            .flatten();
        drop(inputs);
        show(app, next, stop);
    }

    /// The microphone started or stopped recording.
    pub fn listening(&self, app: &AppHandle, on: bool) {
        self.update(app, |inputs| inputs.listening = on);
    }

    /// The session moved to `state`. Driving outlives a plan, a confirm or a
    /// question: only a next plan without computer use, or the run's end, clears it.
    pub fn session(&self, app: &AppHandle, state: &SessionState) {
        let busy = is_busy(state);
        let ended = matches!(state, SessionState::Idle);
        self.update(app, |inputs| {
            inputs.busy = busy;
            inputs.driving &= !ended;
        });
    }

    /// An agent tool started; `drives_input` when its plan uses computer-use
    /// tools, and `stop` is the abort hotkey to show meanwhile.
    pub fn tool(&self, app: &AppHandle, drives_input: bool, stop: Option<String>) {
        self.update(app, |inputs| {
            inputs.driving = drives_input;
            inputs.stop = stop;
        });
    }
}

/// Builds the hidden bar once at startup.
///
/// # Errors
/// Returns Tauri's error if creation or click-through configuration fails.
pub fn create_driving_window(app: &AppHandle) -> tauri::Result<()> {
    let window =
        WebviewWindowBuilder::new(app, DRIVING_LABEL, WebviewUrl::App("index.html".into()))
            .additional_browser_args(super::BROWSER_ARGS)
            .title("Hamnava status")
            .transparent(true)
            .shadow(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .focusable(false)
            .inner_size(WIDTH, HEIGHT)
            // Keeps the bar out of the agent's own screenshots where the OS supports it.
            .content_protected(super::capture_protected())
            .visible(false)
            .build()?;
    #[cfg(target_os = "macos")]
    super::macos::configure_overlay(&window);
    super::click_through(&window)
}

/// How long the notch's FOLD plays before the window goes (380ms shrink + 160ms fade, plus slack).
const FOLD: std::time::Duration = std::time::Duration::from_millis(600);

/// Bumped on every show or hide, so a hide whose FOLD was interrupted by a new status is dropped.
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Shows `status` top-centre on the cursor's monitor, or folds the notch and hides the bar.
fn show(app: &AppHandle, status: Option<Status>, stop: Option<String>) {
    let generation = GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    if status.is_none() {
        // The webview plays FOLD first; the window only hides once it is done.
        let _ = app.emit_to(DRIVING_LABEL, "status", None::<Status>);
        let handle = app.clone();
        // shortcut: unjoined task, but it is bounded to FOLD and does nothing after shutdown.
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(FOLD).await;
            let dispatched = handle.clone().run_on_main_thread(move || {
                if GENERATION.load(std::sync::atomic::Ordering::SeqCst) != generation {
                    return;
                }
                if let Some(window) = handle.get_webview_window(DRIVING_LABEL) {
                    if let Err(err) = window.hide() {
                        tracing::warn!(%err, "status bar hide failed");
                    }
                }
            });
            if let Err(err) = dispatched {
                tracing::warn!(%err, "status bar hide dispatch failed");
            }
        });
        return;
    }
    let handle = app.clone();
    let dispatched = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(DRIVING_LABEL) else {
            tracing::warn!("status bar missing");
            return;
        };
        let Some(status) = status else {
            return;
        };
        let monitor = super::cursor_monitor(&handle);
        let placed = (|| -> tauri::Result<()> {
            let target = monitor.map(|monitor| {
                if status == Status::Working {
                    // Driving covers the whole monitor so the edge vignette frames it.
                    super::covering(&monitor)
                } else {
                    let scale = monitor.scale_factor();
                    let width = WIDTH * scale;
                    let x = f64::from(monitor.position().x)
                        + (f64::from(monitor.size().width) - width) / 2.0;
                    // Flush with the top edge: the notch hangs from it.
                    let y = f64::from(monitor.position().y);
                    super::on_monitor(
                        tauri::PhysicalPosition::new(x, y),
                        tauri::PhysicalSize::new(width, HEIGHT * scale),
                        scale,
                    )
                }
            });
            if let Some((position, size)) = target {
                window.set_size(size)?;
                window.set_position(position)?;
            }
            super::click_through(&window)?;
            window.show()?;
            // Again once mapped: GNOME's extension can only move a shown window.
            if let Some((position, _)) = target {
                super::place(&window, position)?;
            }
            // Some platforms reset click-through on show.
            super::click_through(&window)
        })();
        if let Err(err) = placed {
            tracing::warn!(%err, "status bar placement failed");
        }
        if let Err(err) = handle.emit_to(DRIVING_LABEL, "status", Some((status, stop))) {
            tracing::warn!(%err, "status bar emit failed");
        }
    });
    if let Err(err) = dispatched {
        tracing::warn!(%err, "status bar dispatch failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_only_while_the_user_is_not_needed() {
        assert!(is_busy(&SessionState::Agent(AgentState::Executing)));
        assert!(is_busy(&SessionState::Agent(AgentState::Planning)));
        assert!(is_busy(&SessionState::Preparing));
        assert!(!is_busy(&SessionState::Agent(AgentState::AwaitingConfirm)));
        assert!(!is_busy(&SessionState::Agent(AgentState::Done)));
        assert!(!is_busy(&SessionState::Idle));
    }

    #[test]
    fn listening_wins_then_working_then_thinking() {
        let mut inputs = Inputs::default();
        assert_eq!(inputs.status(), None);
        inputs.busy = true;
        assert_eq!(inputs.status(), Some(Status::Thinking));
        inputs.driving = true;
        assert_eq!(inputs.status(), Some(Status::Working));
        // Waiting on the user hides it, and it comes back when work resumes.
        inputs.busy = false;
        assert_eq!(inputs.status(), None);
        inputs.busy = true;
        assert_eq!(inputs.status(), Some(Status::Working));
        inputs.listening = true;
        assert_eq!(inputs.status(), Some(Status::Listening));
    }
}
