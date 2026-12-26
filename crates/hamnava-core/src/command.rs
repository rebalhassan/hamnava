//! Commands the `SessionActor` consumes from its `mpsc` channel.
use hamnava_agent::teamwork::WorkerId;

use crate::types::{ActionId, ConfirmDecision, ProviderId, TriggerSource};

/// Curated refusal at the actor's prompt-acceptance boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PromptSubmissionError {
    /// The selected provider no longer matches the reviewed provider.
    #[error("Provider changed. Review your message and send again.")]
    ProviderChanged,
    /// The current cloud provider has no disclosure acknowledgment.
    #[error("Confirm the current cloud-provider disclosure before sending.")]
    DisclosureRequired,
    /// An earlier response is still in flight.
    #[error("Wait for the current reply before sending again.")]
    Busy,
    /// The selected provider is unavailable.
    #[error("The selected reply provider is unavailable.")]
    ProviderUnavailable,
}

type SubmissionChannel = std::sync::Arc<
    std::sync::Mutex<Option<tokio::sync::oneshot::Sender<Result<(), PromptSubmissionError>>>>,
>;

/// Cloneable, one-shot actor acceptance receipt; never contains prompt or image data.
#[derive(Clone)]
pub struct PromptReceipt(SubmissionChannel);
impl std::fmt::Debug for PromptReceipt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PromptReceipt")
            .finish_non_exhaustive()
    }
}
impl PartialEq for PromptReceipt {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for PromptReceipt {}
impl PromptReceipt {
    /// Creates a reliable acceptance channel, independent of broadcast event lag.
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::PromptReceipt;
    /// let (_receipt, receiver) = PromptReceipt::channel();
    /// drop(receiver);
    /// ```
    #[must_use]
    pub fn channel() -> (
        Self,
        tokio::sync::oneshot::Receiver<Result<(), PromptSubmissionError>>,
    ) {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        (
            Self(std::sync::Arc::new(std::sync::Mutex::new(Some(sender)))),
            receiver,
        )
    }
    pub(crate) fn complete(&self, result: Result<(), PromptSubmissionError>) {
        let sender = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(sender) = sender {
            let _ = sender.send(result);
        }
    }
}

/// A single instruction sent to the `SessionActor`. See `DESIGN_Core.md` §5.2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreCommand {
    /// Open the panel, recording what triggered it.
    OpenPanel {
        /// What caused the panel to open.
        trigger: TriggerSource,
    },
    /// Close the panel.
    ClosePanel,
    /// The user started speaking: a prompt is likely within seconds. Lets
    /// the actor do the work that does not depend on the words while they
    /// are still being said. Carries nothing and promises nothing: a prompt
    /// may never follow, and one may arrive without this.
    TurnComing,
    /// Legacy local-only submission; cloud callers must use `SubmitReviewedPrompt`.
    SubmitPrompt {
        /// The prompt text.
        text: String,
        /// Whether to attach a screen capture to the prompt.
        attach_screen: bool,
        /// Whether to attach the pending snip (see `SnipSlot`) instead of
        /// a fresh capture.
        attach_snip: bool,
        /// Whether the workers circled on their tabs (see `SnipSlot`) ride
        /// along, telling the main agent whom the prompt is about.
        circled_workers: bool,
        /// Whether to run this prompt in agent mode.
        agent_mode: bool,
    },
    /// Submit reviewed input, checking provider/consent atomically inside the actor.
    SubmitReviewedPrompt {
        /// Reviewed prompt text.
        text: String,
        /// Whether to attach a fresh screen capture.
        attach_screen: bool,
        /// Whether to consume the current explicit snip.
        attach_snip: bool,
        /// Whether to consume the workers circled on their tabs.
        circled_workers: bool,
        /// Whether to use agent mode.
        agent_mode: bool,
        /// Provider whose disclosure the user reviewed.
        expected_provider: ProviderId,
        /// Exact reviewed custom endpoint; required for custom API submissions.
        expected_endpoint: Option<String>,
        /// Reliable acceptance acknowledgment; rejection does not consume the snip.
        receipt: PromptReceipt,
    },
    /// Resolve a pending confirm-class agent action.
    /// Answer a pending agent question.
    AnswerQuestion {
        /// Pending question identifier.
        action_id: ActionId,
        /// User answer, bounded to 1000 characters by the agent loop.
        answer: String,
    },
    /// Resolve a pending confirmation.
    ConfirmAction {
        /// The action being confirmed or denied.
        action_id: ActionId,
        /// The user's decision.
        decision: ConfirmDecision,
        /// Explicit approval to remember this MCP permission; ignored on denial.
        always_allow: bool,
    },
    /// Abort the in-flight response or agent run.
    Abort,
    /// Switch the active LLM provider.
    SetProvider {
        /// The provider to switch to.
        id: ProviderId,
    },
    /// Reload configuration from disk.
    ReloadConfig,
    /// Stop one background worker.
    StopWorker {
        /// The worker.
        id: WorkerId,
    },
    /// Stop every background worker.
    StopAllWorkers,
    /// The user started or stopped dictating or reviewing a prompt. While
    /// they compose, no report turn starts; one already running goes on.
    SetUserComposing {
        /// Whether the user is composing now.
        composing: bool,
    },
    /// Stop a worker if it runs and take it off the roster.
    DismissWorker {
        /// The worker.
        id: WorkerId,
    },
    /// Shut the session down.
    Shutdown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::TriggerSource;

    #[test]
    fn submit_prompt_carries_agent_mode_flag() {
        let cmd = CoreCommand::SubmitPrompt {
            text: "hello".to_string(),
            attach_screen: false,
            attach_snip: false,
            circled_workers: false,
            agent_mode: true,
        };
        match cmd {
            CoreCommand::SubmitPrompt { agent_mode, .. } => assert!(agent_mode),
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn open_panel_carries_trigger_source() {
        let cmd = CoreCommand::OpenPanel {
            trigger: TriggerSource::Ipc,
        };
        assert!(matches!(
            cmd,
            CoreCommand::OpenPanel {
                trigger: TriggerSource::Ipc
            }
        ));
    }
}
