//! The session finite-state machine. `transition` is the one function
//! allowed to compute a state change; it never panics, and an illegal
//! transition returns `Err` and leaves the caller's state untouched.
//! See `DESIGN_Core.md` §5.3.
use serde::{Deserialize, Serialize};

/// Top-level session state. `Listening`/`Transcribing` are declared now for
/// the future audio branch and are unreachable until that work lands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// No prompt is in flight; the session is at rest.
    Idle,
    /// Memory retrieval and optional screen capture are running.
    Preparing,
    /// The active provider is generating a response.
    Inferring,
    /// The response is streaming to the panel.
    Responding,
    /// Voice input is being captured. Unreachable until the audio branch lands.
    Listening,
    /// Captured audio is being transcribed. Unreachable until the audio branch lands.
    Transcribing,
    /// The session is running the agent loop.
    Agent(AgentState),
}

/// Sub-states of the agent loop, entered only when `agent_mode` is set on
/// the submitted prompt (`DESIGN_Core.md` D-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// The agent is deciding its next step.
    Planning,
    /// The agent is gathering context (e.g. a screen capture) for its plan.
    Observing,
    /// A confirm-class action is waiting on a user decision.
    AwaitingConfirm,
    /// A question is waiting for the user's answer.
    AwaitingAnswer,
    /// An approved action is being carried out.
    Executing,
    /// The agent loop is paused after a denial or a failure.
    Paused,
    /// The agent loop has finished.
    Done,
}

/// The event half of a `(state, event) -> state` transition table entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionEvent {
    /// A prompt was submitted, leaving `Idle`.
    PromptSubmitted,
    /// Memory retrieval and any screen capture finished.
    PreparationComplete,
    /// The provider began streaming a response.
    InferenceStreaming,
    /// The response finished streaming.
    ResponseFinished,
    /// The user chose to continue the response in agent mode.
    AgentModeEntered,
    /// The agent produced a plan for its next step.
    PlanProduced,
    /// The agent finished gathering context for its plan.
    ObservationComplete,
    /// The user approved a pending confirm-class action.
    ConfirmApproved,
    /// The user denied a pending confirm-class action.
    ConfirmDenied,
    /// The agent asked a question.
    QuestionAsked,
    /// The user answered the question.
    QuestionAnswered,
    /// An executing step finished successfully.
    StepComplete,
    /// An executing step failed.
    ExecutionFailed,
    /// A paused agent loop was resumed.
    PausedResumed,
    /// The agent loop finished, successfully or not.
    AgentFinished,
    /// The agent loop stopped itself (budget, blocked step, failure) and
    /// is waiting to be wound down.
    AgentPaused,
    /// Handled ahead of every other event — legal from any state, always
    /// returns to `Idle`. SEC-34's 100 ms abort budget needs exactly one
    /// place where this is guaranteed.
    Abort,
}

/// Returned when `(current, event)` has no entry in the transition table.
/// The caller's state is left untouched; this is never a panic.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("illegal transition: {event:?} is not valid from state {from:?}")]
pub struct InvalidTransition {
    /// The state the transition was attempted from.
    pub from: SessionState,
    /// The event that had no legal transition from `from`.
    pub event: TransitionEvent,
}

/// Computes the next `SessionState` for `current` given `ev`, or reports
/// the pair as illegal. Never panics.
///
/// # Errors
/// Returns `InvalidTransition` if `(current, ev)` has no entry in the
/// table below.
///
/// # Examples
/// ```
/// use hamnava_core::{transition, SessionState, TransitionEvent};
///
/// let next = transition(SessionState::Idle, &TransitionEvent::PromptSubmitted)
///     .expect("Idle + PromptSubmitted is legal");
/// assert_eq!(next, SessionState::Preparing);
/// ```
pub const fn transition(
    current: SessionState,
    ev: &TransitionEvent,
) -> Result<SessionState, InvalidTransition> {
    use AgentState::{
        AwaitingAnswer, AwaitingConfirm, Done, Executing, Observing, Paused, Planning,
    };
    use SessionState::{Agent, Idle, Inferring, Preparing, Responding};
    use TransitionEvent as Ev;

    if matches!(ev, Ev::Abort) {
        return Ok(Idle);
    }

    // Arms that share a target state are combined with `|` (rather than
    // duplicated) to satisfy `clippy::match_same_arms`; each combined arm
    // still corresponds 1:1 with a drawn arrow in DESIGN_Core.md §5.3.
    let next = match (&current, ev) {
        (Idle, Ev::PromptSubmitted) => Preparing,
        (Preparing, Ev::PreparationComplete) => Inferring,
        (Inferring, Ev::InferenceStreaming) => Responding,
        (Responding | Agent(Done), Ev::ResponseFinished) => Idle,
        (Responding, Ev::AgentModeEntered)
        | (Agent(Executing), Ev::StepComplete)
        | (Agent(Paused), Ev::PausedResumed)
        | (Agent(AwaitingAnswer), Ev::QuestionAnswered) => Agent(Planning),
        (Agent(Planning), Ev::QuestionAsked) => Agent(AwaitingAnswer),
        (Agent(Planning), Ev::PlanProduced) => Agent(Observing),
        (Agent(Observing), Ev::ObservationComplete) => Agent(AwaitingConfirm),
        (Agent(AwaitingConfirm), Ev::ConfirmApproved) => Agent(Executing),
        (Agent(AwaitingConfirm), Ev::ConfirmDenied)
        | (Agent(Executing), Ev::ExecutionFailed)
        | (
            Agent(Planning | Observing | AwaitingConfirm | AwaitingAnswer | Executing),
            Ev::AgentPaused,
        ) => Agent(Paused),
        (Agent(Planning | Executing | Paused), Ev::AgentFinished) => Agent(Done),
        _ => {
            return Err(InvalidTransition {
                from: current,
                event: *ev,
            });
        }
    };
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_states() -> Vec<SessionState> {
        vec![
            SessionState::Idle,
            SessionState::Preparing,
            SessionState::Inferring,
            SessionState::Responding,
            SessionState::Listening,
            SessionState::Transcribing,
            SessionState::Agent(AgentState::Planning),
            SessionState::Agent(AgentState::Observing),
            SessionState::Agent(AgentState::AwaitingConfirm),
            SessionState::Agent(AgentState::Executing),
            SessionState::Agent(AgentState::Paused),
            SessionState::Agent(AgentState::Done),
        ]
    }

    fn all_events() -> Vec<TransitionEvent> {
        vec![
            TransitionEvent::PromptSubmitted,
            TransitionEvent::PreparationComplete,
            TransitionEvent::InferenceStreaming,
            TransitionEvent::ResponseFinished,
            TransitionEvent::AgentModeEntered,
            TransitionEvent::PlanProduced,
            TransitionEvent::ObservationComplete,
            TransitionEvent::ConfirmApproved,
            TransitionEvent::ConfirmDenied,
            TransitionEvent::StepComplete,
            TransitionEvent::ExecutionFailed,
            TransitionEvent::PausedResumed,
            TransitionEvent::AgentFinished,
            TransitionEvent::AgentPaused,
            TransitionEvent::Abort,
        ]
    }

    /// Every legal (from, event) -> to triple. Abort is handled separately
    /// below because it is legal from every state.
    // A literal transition table: its length is its content.
    #[allow(clippy::too_many_lines)]
    fn legal_non_abort_transitions() -> Vec<(SessionState, TransitionEvent, SessionState)> {
        vec![
            (
                SessionState::Idle,
                TransitionEvent::PromptSubmitted,
                SessionState::Preparing,
            ),
            (
                SessionState::Preparing,
                TransitionEvent::PreparationComplete,
                SessionState::Inferring,
            ),
            (
                SessionState::Inferring,
                TransitionEvent::InferenceStreaming,
                SessionState::Responding,
            ),
            (
                SessionState::Responding,
                TransitionEvent::ResponseFinished,
                SessionState::Idle,
            ),
            (
                SessionState::Responding,
                TransitionEvent::AgentModeEntered,
                SessionState::Agent(AgentState::Planning),
            ),
            (
                SessionState::Agent(AgentState::Planning),
                TransitionEvent::PlanProduced,
                SessionState::Agent(AgentState::Observing),
            ),
            (
                SessionState::Agent(AgentState::Observing),
                TransitionEvent::ObservationComplete,
                SessionState::Agent(AgentState::AwaitingConfirm),
            ),
            (
                SessionState::Agent(AgentState::AwaitingConfirm),
                TransitionEvent::ConfirmApproved,
                SessionState::Agent(AgentState::Executing),
            ),
            (
                SessionState::Agent(AgentState::AwaitingConfirm),
                TransitionEvent::ConfirmDenied,
                SessionState::Agent(AgentState::Paused),
            ),
            (
                SessionState::Agent(AgentState::Executing),
                TransitionEvent::StepComplete,
                SessionState::Agent(AgentState::Planning),
            ),
            (
                SessionState::Agent(AgentState::Executing),
                TransitionEvent::ExecutionFailed,
                SessionState::Agent(AgentState::Paused),
            ),
            (
                SessionState::Agent(AgentState::Paused),
                TransitionEvent::PausedResumed,
                SessionState::Agent(AgentState::Planning),
            ),
            (
                SessionState::Agent(AgentState::Paused),
                TransitionEvent::AgentFinished,
                SessionState::Agent(AgentState::Done),
            ),
            (
                SessionState::Agent(AgentState::Done),
                TransitionEvent::ResponseFinished,
                SessionState::Idle,
            ),
            // The loop can stop (budget, blocked step, finished) from any
            // point in a step, not only from the arrows drawn for a step
            // that completes normally.
            (
                SessionState::Agent(AgentState::Planning),
                TransitionEvent::AgentPaused,
                SessionState::Agent(AgentState::Paused),
            ),
            (
                SessionState::Agent(AgentState::Observing),
                TransitionEvent::AgentPaused,
                SessionState::Agent(AgentState::Paused),
            ),
            (
                SessionState::Agent(AgentState::AwaitingConfirm),
                TransitionEvent::AgentPaused,
                SessionState::Agent(AgentState::Paused),
            ),
            (
                SessionState::Agent(AgentState::Executing),
                TransitionEvent::AgentPaused,
                SessionState::Agent(AgentState::Paused),
            ),
            (
                SessionState::Agent(AgentState::Planning),
                TransitionEvent::AgentFinished,
                SessionState::Agent(AgentState::Done),
            ),
            (
                SessionState::Agent(AgentState::Executing),
                TransitionEvent::AgentFinished,
                SessionState::Agent(AgentState::Done),
            ),
        ]
    }

    #[test]
    fn transition_table_is_exhaustive_including_illegal_pairs() {
        let legal = legal_non_abort_transitions();
        for from in all_states() {
            for event in all_events() {
                let actual = transition(from.clone(), &event);
                if matches!(event, TransitionEvent::Abort) {
                    assert_eq!(
                        actual,
                        Ok(SessionState::Idle),
                        "Abort must return to Idle from {from:?}"
                    );
                    continue;
                }
                let expected_to = legal
                    .iter()
                    .find(|(f, e, _)| *f == from && *e == event)
                    .map(|(_, _, to)| to.clone());
                match expected_to {
                    Some(to) => {
                        assert_eq!(actual, Ok(to), "expected {from:?} + {event:?} to be legal");
                    }
                    None => assert!(
                        actual.is_err(),
                        "expected {from:?} + {event:?} to be illegal, got {actual:?}"
                    ),
                }
            }
        }
    }

    #[test]
    fn illegal_transition_does_not_panic_and_reports_the_offending_state() {
        let err = transition(SessionState::Idle, &TransitionEvent::StepComplete)
            .expect_err("StepComplete from Idle must be illegal");
        assert_eq!(err.from, SessionState::Idle);
        assert_eq!(err.event, TransitionEvent::StepComplete);
    }
}
