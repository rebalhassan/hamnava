//! Forwards `CoreEvent`s from the session actor's broadcast channel to
//! the windows that care.
//!
//! Per §7.5: the panel gets session and agent events, the settings window
//! gets `MemoryWritten`, the settings window gets `CapabilityReport`.

use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast;

use hamnava_core::{AgentState, CoreEvent, SessionState};

use crate::state::AppState;

/// Spawns the long-lived task that drains the event broadcast channel
/// and emits each event to its target window.
///
/// The task runs for the life of the app; the caller keeps the returned
/// handle and aborts it on shutdown (`lib.rs::run`) rather than leaking
/// a fire-and-forget task.
#[must_use]
pub fn spawn_event_bridge(app: AppHandle) -> tauri::async_runtime::JoinHandle<()> {
    let state = app.state::<AppState>();
    let mut rx: broadcast::Receiver<CoreEvent> = state.events.subscribe();
    tauri::async_runtime::spawn(async move {
        // The reply streams in pieces; the transcript keeps it whole.
        let mut reply = String::new();
        loop {
            match rx.recv().await {
                Ok(event) => {
                    update_status_bar(&app, &event).await;
                    record(&app, &event, &mut reply);
                    crate::windows::permission::follow(&app, &event);
                    forward(&app, &event);
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!(skipped, "event bridge lagged, events dropped");
                }
                Err(broadcast::error::RecvError::Closed) => {
                    tracing::info!("event broadcast closed, bridge task exiting");
                    break;
                }
            }
        }
    })
}

/// Which window label a given `CoreEvent` variant is routed to (§7.5).
///
/// The match has no wildcard arm on purpose: if a new `CoreEvent`
/// variant is added upstream without updating routing here, this file
/// fails to compile — an intended guard rail, not an oversight.
const fn target_window(event: &CoreEvent) -> &'static str {
    match event {
        CoreEvent::StateChanged { .. }
        | CoreEvent::TextDelta { .. }
        | CoreEvent::ResponseComplete { .. }
        | CoreEvent::ConfirmRequested { .. }
        | CoreEvent::QuestionAsked { .. }
        | CoreEvent::AgentStep { .. }
        | CoreEvent::AgentSaid { .. }
        | CoreEvent::ToolStarted { .. }
        | CoreEvent::CloudRequestActive { .. }
        | CoreEvent::WorkerSpawned { .. }
        | CoreEvent::WorkerStatusChanged { .. }
        | CoreEvent::WorkerTasksChanged { .. }
        | CoreEvent::WorkerEnded { .. }
        | CoreEvent::Failed { .. } => "panel",
        CoreEvent::MemoryWritten { .. }
        | CoreEvent::CapabilityReport(_)
        | CoreEvent::CreditsDisabled => "settings",
        CoreEvent::Draw { .. } => "draw",
        CoreEvent::Canvas { .. } | CoreEvent::CanvasOpen { .. } | CoreEvent::CanvasLook { .. } => {
            crate::windows::canvas::CANVAS_LABEL
        }
    }
}

fn forward(app: &AppHandle, event: &CoreEvent) {
    if let CoreEvent::Draw {
        bounds,
        shapes,
        hold_ms,
    } = event
    {
        crate::windows::draw::present(app, *bounds, shapes, *hold_ms);
        return;
    }
    if let CoreEvent::Canvas {
        mode,
        title,
        fresh,
        size,
        code,
        reply,
    } = event
    {
        crate::windows::canvas::present(app, *mode, title, *fresh, *size, code, reply);
        return;
    }
    if let CoreEvent::CanvasOpen { mode, title, size } = event {
        crate::windows::canvas::open_ahead(app, *mode, title, *size);
        return;
    }
    if canvas_not_coming(event) {
        crate::windows::canvas::close_if_empty(app);
    }
    if let CoreEvent::CanvasLook { reply } = event {
        crate::windows::canvas::look(app, reply);
        return;
    }
    if matches!(event, CoreEvent::CreditsDisabled) {
        credits_disabled(app);
        return;
    }
    if reaches_tabs(event) {
        if matches!(event, CoreEvent::WorkerSpawned { .. }) {
            // A window that is still loading reads the roster snapshot.
            if let Err(error) = crate::windows::agents::show(app) {
                tracing::warn!(%error, "worker tabs could not be shown");
            }
        }
        emit_or_log(app, crate::windows::agents::AGENTS_LABEL, event);
    }
    emit_or_log(app, target_window(event), event);
}

/// True once a run ended, or turned to driving the screen: a canvas opened
/// ahead and still empty is not going to be drawn on.
const fn canvas_not_coming(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::StateChanged {
            to: SessionState::Idle | SessionState::Agent(AgentState::Done),
            ..
        } | CoreEvent::ToolStarted {
            drives_input: true,
            ..
        }
    )
}

/// Worker events also go to the worker tabs window.
const fn reaches_tabs(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::WorkerSpawned { .. }
            | CoreEvent::WorkerStatusChanged { .. }
            | CoreEvent::WorkerTasksChanged { .. }
            | CoreEvent::WorkerEnded { .. }
    )
}

async fn update_status_bar(app: &AppHandle, event: &CoreEvent) {
    let Some(bar) = app.try_state::<crate::windows::driving::StatusBar>() else {
        return;
    };
    match event {
        CoreEvent::StateChanged { to, .. } => bar.session(app, to),
        CoreEvent::ToolStarted { drives_input, .. } => {
            let stop = match app.try_state::<crate::hotkey::HotkeyControl>() {
                Some(hotkeys) if *drives_input => {
                    let abort = hotkeys.statuses().await.abort;
                    abort.active.then_some(abort.accelerator)
                }
                _ => None,
            };
            bar.tool(app, *drives_input, stop);
        }
        _ => {}
    }
}

/// Longest tool failure kept in the transcript: a canvas failure lists every part the kit dropped.
const MAX_FAILURE_CHARS: usize = 1500;

/// Writes what the user should see in the session transcript, and says the
/// agent's narration aloud.
fn record(app: &AppHandle, event: &CoreEvent, reply: &mut String) {
    use crate::bridge::threads::{EntryKind, Transcript};
    let Some(transcript) = app.try_state::<Transcript>() else {
        return;
    };
    match event {
        CoreEvent::TextDelta { text } => reply.push_str(text),
        CoreEvent::ResponseComplete { .. } => {
            transcript.record(EntryKind::Assistant, reply);
            // Every request is an agent turn now, so its answer is spoken here.
            say(app, std::mem::take(reply));
        }
        CoreEvent::StateChanged {
            to: hamnava_core::SessionState::Idle,
            ..
        } => {
            // Stopped mid-reply: keep what was said.
            transcript.record(EntryKind::Assistant, reply);
            reply.clear();
        }
        CoreEvent::AgentSaid { text } => {
            transcript.record(EntryKind::Assistant, text);
            say(app, text.clone());
        }
        CoreEvent::Canvas {
            mode,
            title,
            fresh,
            size,
            code,
            ..
        } => {
            // The code itself, so a drawing that came out wrong can be traced to what the model sent.
            transcript.record(
                EntryKind::Tool,
                &format!(
                    "canvas element ({mode:?}, \"{title}\", fresh {fresh}, size {size:?}):\n{code}"
                ),
            );
        }
        CoreEvent::AgentStep { tool, outcome, .. } => {
            let line = match outcome {
                hamnava_core::StepOutcome::Failure { reason } => {
                    format!(
                        "{tool}: failed: {}",
                        reason.chars().take(MAX_FAILURE_CHARS).collect::<String>()
                    )
                }
                _ => format!("{tool}: done"),
            };
            transcript.record(EntryKind::Tool, &line);
        }
        CoreEvent::ConfirmRequested {
            summary, details, ..
        } => {
            let what = details.as_ref().map_or_else(
                || summary.clone(),
                |details| format!("{} · {}: {summary}", details.server, details.tool),
            );
            transcript.record(EntryKind::Permission, &format!("Asked: {what}"));
        }
        CoreEvent::QuestionAsked { question, .. } => {
            transcript.record(EntryKind::Assistant, question);
        }
        CoreEvent::WorkerEnded {
            name,
            status,
            summary,
            ..
        } => transcript.record_from_worker(name, &worker_message(*status, summary)),
        CoreEvent::Failed { user_message, .. } => {
            transcript.record(EntryKind::Assistant, reply);
            reply.clear();
            transcript.record(EntryKind::Error, user_message);
        }
        _ => {}
    }
}

/// What a worker's entry says: its summary, or a line built from how it ended.
fn worker_message(status: hamnava_core::agents::WorkerStatus, summary: &str) -> String {
    let summary = summary.trim();
    if summary.is_empty() {
        format!(
            "Ended without a report ({}).",
            status.as_str().replace('_', " ")
        )
    } else {
        summary.to_owned()
    }
}

/// Sign-out turned credits off: stop credit speech and refresh Settings.
fn credits_disabled(app: &AppHandle) {
    if let Some(speech) = app.try_state::<std::sync::Arc<crate::speech::SpeechController>>() {
        speech.set_credits(false);
    }
    if let Err(error) = app.emit_to(
        target_window(&CoreEvent::CreditsDisabled),
        "credits-changed",
        false,
    ) {
        tracing::debug!(%error, "credits-changed not delivered");
    }
}

fn say(app: &AppHandle, text: String) {
    if let Some(speech) = app.try_state::<std::sync::Arc<crate::speech::SpeechController>>() {
        speech.say(text);
    }
}

fn emit_or_log(app: &AppHandle, label: &str, event: &CoreEvent) {
    if let Err(err) = app.emit_to(label, "core-event", event) {
        tracing::warn!(%err, window = label, "failed to forward core event");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamnava_platform::{NullBackend, TierDetector};

    #[test]
    fn session_and_agent_events_route_to_panel() {
        assert_eq!(
            target_window(&CoreEvent::TextDelta {
                text: "hi".to_string()
            }),
            "panel"
        );
        assert_eq!(
            target_window(&CoreEvent::StateChanged {
                from: hamnava_core::SessionState::Idle,
                to: hamnava_core::SessionState::Preparing,
            }),
            "panel"
        );
    }

    #[test]
    fn an_empty_canvas_goes_when_the_run_ends_or_drives_the_screen() {
        let to = |to| CoreEvent::StateChanged {
            from: SessionState::Agent(AgentState::Planning),
            to,
        };
        let tool = |drives_input| CoreEvent::ToolStarted {
            tool: "canvas_assets".into(),
            drives_input,
        };
        assert!(canvas_not_coming(&to(SessionState::Idle)));
        assert!(canvas_not_coming(&to(SessionState::Agent(
            AgentState::Done
        ))));
        assert!(canvas_not_coming(&tool(true)));
        assert!(!canvas_not_coming(&tool(false)));
        assert!(!canvas_not_coming(&to(SessionState::Agent(
            AgentState::Executing
        ))));
    }

    #[test]
    fn a_worker_entry_uses_its_summary_or_says_how_it_ended() {
        use hamnava_core::agents::WorkerStatus;
        assert_eq!(
            worker_message(WorkerStatus::Done, "  Wrote 3 files.\n"),
            "Wrote 3 files."
        );
        assert_eq!(
            worker_message(WorkerStatus::Stopped, " \n"),
            "Ended without a report (stopped)."
        );
        assert_eq!(
            worker_message(WorkerStatus::WaitingApproval, ""),
            "Ended without a report (waiting approval)."
        );
    }

    #[test]
    fn worker_events_also_reach_the_tabs_window_and_others_do_not() {
        let id = hamnava_core::WorkerId(1);
        assert!(reaches_tabs(&CoreEvent::WorkerStatusChanged {
            id,
            status: hamnava_core::agents::WorkerStatus::Done,
        }));
        assert!(reaches_tabs(&CoreEvent::WorkerTasksChanged {
            id,
            tasks: Vec::new(),
        }));
        assert!(!reaches_tabs(&CoreEvent::TextDelta {
            text: "hi".to_string()
        }));
        assert_eq!(
            target_window(&CoreEvent::WorkerStatusChanged {
                id,
                status: hamnava_core::agents::WorkerStatus::Done,
            }),
            "panel",
            "the panel keeps hearing worker events"
        );
    }

    #[test]
    fn memory_written_routes_to_settings() {
        assert_eq!(
            target_window(&CoreEvent::MemoryWritten {
                nodes: 1,
                tentative: 0,
            }),
            "settings"
        );
    }

    #[test]
    fn credits_disabled_routes_to_settings() {
        assert_eq!(target_window(&CoreEvent::CreditsDisabled), "settings");
    }

    #[test]
    fn capability_report_routes_to_settings() {
        let backend = NullBackend::new("test");
        let report = TierDetector::detect(&backend);
        assert_eq!(
            target_window(&CoreEvent::CapabilityReport(report)),
            "settings"
        );
    }
}
