//! Events the `SessionActor` publishes on its `broadcast` channel.
use serde::Serialize;

use hamnava_platform::TierReport;

use hamnava_agent::teamwork::{TaskItem, WorkerId};

use crate::agents::{WorkerInfo, WorkerStatus};
use crate::fsm::SessionState;
use crate::types::{
    ActionId, CorrelationId, ErrorKind, MessageId, ProviderId, RiskLevel, StepOutcome, Usage,
};

/// Which background worker a confirm card is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkerLabel {
    /// The worker's id.
    pub id: WorkerId,
    /// The worker's name, shown as "{name} wants to:".
    pub name: String,
}

/// External call details shown in a confirm card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfirmDetails {
    /// Configured server name.
    pub server: String,
    /// Original server tool name.
    pub tool: String,
    /// Pretty JSON arguments; longer than 2000 characters is cut and marked.
    pub arguments_json: String,
    /// For a connected app, completes "Hamnava wants to …".
    pub label: Option<String>,
    /// Whether the card may offer to stop asking about this tool.
    pub can_always_allow: bool,
}

/// A one-shot answer from the canvas window. It travels inside a
/// [`CoreEvent`] and is never serialized.
#[derive(Debug, Clone)]
pub struct Reply<T>(std::sync::Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<T>>>>);

/// Where the canvas window reports an element's result or a delivery error.
pub type CanvasReply = Reply<Result<CanvasResult, String>>;

/// The outcome of running an element in the canvas window.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct CanvasResult {
    /// The current element's error, if it failed.
    pub error: Option<String>,
    /// Layout notes and earlier animation warnings, independent of success.
    pub notes: Vec<String>,
}
/// Where the canvas window sends what it shows, or `None` when it shows nothing.
pub type CanvasLookReply = Reply<Option<CanvasView>>;

impl<T> Reply<T> {
    pub(crate) fn channel() -> (Self, tokio::sync::oneshot::Receiver<T>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        (
            Self(std::sync::Arc::new(std::sync::Mutex::new(Some(tx)))),
            rx,
        )
    }

    /// Sends the answer. Only the first one counts.
    pub fn send(&self, value: T) {
        let sender = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(sender) = sender {
            // The run may have stopped waiting; that is not an error.
            let _ = sender.send(value);
        }
    }
}

impl<T> Default for Reply<T> {
    fn default() -> Self {
        Self(std::sync::Arc::default())
    }
}

impl<T> PartialEq for Reply<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}
impl<T> Eq for Reply<T> {}

/// What the canvas window shows right now, for the model's first look in a new run.
#[derive(Debug, Clone)]
pub struct CanvasView {
    /// The whole 2D board, or the current 3D view, as a JPEG.
    pub image: hamnava_llm::ImagePayload,
    /// Whether the canvas is a three.js scene or a 2D sketch.
    pub mode: hamnava_agent::CanvasMode,
    /// Window title.
    pub title: String,
    /// Whether `onFrame` callbacks are still running, so the image is one frame.
    pub animated: bool,
}

/// One shape as the overlay draws it; points are 0..=10000 ten-thousandths of the monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DrawShape {
    /// The shape's kind.
    pub kind: hamnava_agent::ShapeKind,
    /// `[u, v]` pairs in ten-thousandths.
    pub points: Vec<[u16; 2]>,
    /// Label text; empty for other kinds.
    pub text: String,
}

impl From<&hamnava_agent::Shape> for DrawShape {
    fn from(shape: &hamnava_agent::Shape) -> Self {
        // Inputs are validated to 0..=1, so the result fits in u16.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let scale = |f: f64| (f * 10_000.0).round().clamp(0.0, 10_000.0) as u16;
        Self {
            kind: shape.kind,
            points: shape
                .points
                .iter()
                .map(|p| [scale(p.u), scale(p.v)])
                .collect(),
            text: shape.text.clone(),
        }
    }
}

/// A single notification published by the `SessionActor`. See `DESIGN_Core.md` §5.2.
///
/// Serializes with serde's default externally tagged representation
/// (`{"TextDelta": {"text": "..."}}`) — the frontend's `bridge/coreEvents.ts`
/// (M2 Task 8) mirrors this shape exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum CoreEvent {
    /// The session FSM transitioned states.
    StateChanged {
        /// The state transitioned from.
        from: SessionState,
        /// The state transitioned to.
        to: SessionState,
    },
    /// A chunk of streamed response text.
    TextDelta {
        /// The text chunk.
        text: String,
    },
    /// The response finished streaming.
    ResponseComplete {
        /// The completed message's id.
        message_id: MessageId,
        /// Token accounting for the response, if available.
        usage: Option<Usage>,
    },
    /// A confirm-class agent action needs a user decision.
    /// A pending agent question, addressed by its action id.
    QuestionAsked {
        /// Correlation id for the answer.
        action_id: ActionId,
        /// Question to display.
        question: String,
    },
    /// A pending action requiring user approval.
    ConfirmRequested {
        /// The action awaiting confirmation.
        action_id: ActionId,
        /// A human-readable summary of the action.
        summary: String,
        /// The judged risk level.
        risk: RiskLevel,
        /// External call details, absent for built-in actions.
        details: Option<ConfirmDetails>,
        /// This card asks the session's one-time permission to control the computer.
        computer_use: bool,
        /// The background worker asking, absent for the main agent.
        #[serde(skip_serializing_if = "Option::is_none")]
        worker: Option<WorkerLabel>,
        /// The planned steps in plain words, the one being asked about first.
        /// Empty for a worker's card. A boxed slice keeps the event small.
        steps: Box<[String]>,
    },
    /// The main agent started a background worker.
    WorkerSpawned {
        /// The new worker.
        worker: WorkerInfo,
    },
    /// A worker's status changed.
    WorkerStatusChanged {
        /// The worker.
        id: WorkerId,
        /// Its new status.
        status: WorkerStatus,
    },
    /// A worker replaced its task list.
    WorkerTasksChanged {
        /// The worker.
        id: WorkerId,
        /// The whole new list.
        tasks: Vec<TaskItem>,
    },
    /// A worker's run ended.
    WorkerEnded {
        /// The worker.
        id: WorkerId,
        /// Its name, as on its tab.
        name: String,
        /// Where it ended up.
        status: WorkerStatus,
        /// Its report summary, or why it ended without one.
        summary: String,
    },
    /// The agent said what it is about to do, before doing it.
    AgentSaid {
        /// One short sentence from the model.
        text: String,
    },
    /// An agent tool is about to run.
    ToolStarted {
        /// The tool's name.
        tool: String,
        /// Whether its plan uses computer-use tools, so the user should keep hands off.
        drives_input: bool,
    },
    /// One step of an agent loop completed.
    AgentStep {
        /// The step number, starting at 1.
        step: u32,
        /// The tool invoked for this step.
        tool: String,
        /// The step's outcome.
        outcome: StepOutcome,
    },
    /// The agent drew on a monitor.
    Draw {
        /// Where the monitor is, in physical pixels.
        bounds: hamnava_platform::MonitorBounds,
        /// Shapes to draw; empty clears.
        shapes: Vec<DrawShape>,
        /// How long to keep them before fading.
        hold_ms: u32,
    },
    /// The agent added one element to the canvas window.
    Canvas {
        /// Whether the canvas is a three.js scene or a 2D sketch.
        mode: hamnava_agent::CanvasMode,
        /// Window title.
        title: String,
        /// Replace the canvas with `code`.
        fresh: bool,
        /// Logical dimensions for a fresh 2D board, if specified.
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<hamnava_agent::CanvasSize>,
        /// Sandboxed JavaScript for this element.
        code: String,
        /// Where the window says whether the code ran.
        #[serde(skip)]
        reply: CanvasReply,
    },
    /// The agent decided to draw: open the canvas, lit and empty, while it
    /// works out the first part. A canvas that is already open is left alone.
    CanvasOpen {
        /// Whether a three.js scene or a 2D sketch is expected.
        mode: hamnava_agent::CanvasMode,
        /// Title of the drawing, at most 80 characters.
        title: String,
        /// Size of the 2D board, when the agent chose one.
        size: Option<hamnava_agent::CanvasSize>,
    },
    /// The run asks what the canvas window shows, before its first plan.
    CanvasLook {
        /// Where the window sends a snapshot, or `None` when it is closed or empty.
        #[serde(skip)]
        reply: CanvasLookReply,
    },
    /// A cloud provider request started or finished.
    CloudRequestActive {
        /// The provider making the request.
        provider: ProviderId,
        /// Whether the request is now active.
        active: bool,
    },
    /// Starter credits were turned off because the account session is gone.
    CreditsDisabled,
    /// Memory nodes were written after a response.
    MemoryWritten {
        /// Number of committed nodes written.
        nodes: usize,
        /// Number of tentative nodes written.
        tentative: usize,
    },
    /// The platform capability tier was (re-)detected.
    CapabilityReport(TierReport),
    /// The session hit a curated, user-facing failure.
    Failed {
        /// Correlates this event with the matching `tracing::error!` record.
        correlation_id: CorrelationId,
        /// The curated failure classification.
        kind: ErrorKind,
        /// A short, user-facing message.
        user_message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{CorrelationId, ErrorKind};

    #[test]
    fn draw_points_become_ten_thousandths() {
        let shape = hamnava_agent::Shape {
            kind: hamnava_agent::ShapeKind::Arrow,
            points: vec![
                hamnava_agent::DrawPoint { u: 0.0, v: 1.0 },
                hamnava_agent::DrawPoint {
                    u: 0.123_45,
                    v: 0.5,
                },
            ],
            text: String::new(),
            target: String::new(),
        };
        assert_eq!(
            DrawShape::from(&shape).points,
            vec![[0, 10_000], [1_235, 5_000]]
        );
    }

    #[test]
    fn a_confirm_card_always_sends_its_steps_as_a_list() {
        for steps in [vec![], vec!["Press “Save”".to_owned()]] {
            let event = CoreEvent::ConfirmRequested {
                action_id: ActionId::new(),
                summary: "Press Save".into(),
                risk: RiskLevel::Low,
                details: None,
                computer_use: false,
                worker: None,
                steps: steps.clone().into(),
            };
            let sent = serde_json::to_value(event).unwrap();
            assert_eq!(sent["ConfirmRequested"]["steps"], serde_json::json!(steps));
        }
    }

    #[test]
    fn failed_event_carries_correlation_id_and_kind() {
        let correlation_id = CorrelationId::new();
        let event = CoreEvent::Failed {
            correlation_id,
            kind: ErrorKind::Network,
            user_message: "Connection problem, retrying".to_string(),
        };
        match event {
            CoreEvent::Failed { kind, .. } => assert_eq!(kind, ErrorKind::Network),
            other => panic!("unexpected variant: {other:?}"),
        }
    }
}
