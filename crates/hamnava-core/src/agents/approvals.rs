//! The queue of background workers' approval requests, shown one at a time.
//!
//! The session has one confirm card. A worker's request is shown only while
//! the session is idle with no card of its own; a decision reaches a worker
//! only when its action id is the one showing, so a stale answer to a
//! withdrawn card is dropped.

use std::collections::VecDeque;

use hamnava_agent::teamwork::WorkerId;

use super::WorkerApproval;
use crate::types::ActionId;

/// Workers' approval requests, oldest first, with at most one showing.
#[derive(Debug, Default)]
pub struct ApprovalQueue {
    queued: VecDeque<WorkerApproval>,
    showing: Option<WorkerApproval>,
}

impl ApprovalQueue {
    /// Adds a request at the back.
    pub fn push(&mut self, approval: WorkerApproval) {
        self.queued.push_back(approval);
    }

    /// The action id of the request on screen, if one is.
    pub fn showing(&self) -> Option<ActionId> {
        self.showing.as_ref().map(|a| a.action_id)
    }

    /// Whether no request waits, on screen or in line.
    pub fn is_empty(&self) -> bool {
        self.showing.is_none() && self.queued.is_empty()
    }

    /// Puts the oldest request on screen and returns it; `None` when one is
    /// already showing or nothing waits.
    pub fn show_next(&mut self) -> Option<&WorkerApproval> {
        if self.showing.is_some() {
            return None;
        }
        self.showing = self.queued.pop_front();
        self.showing.as_ref()
    }

    /// Takes the request off screen and puts it first in line again.
    pub fn withdraw(&mut self) {
        if let Some(approval) = self.showing.take() {
            self.queued.push_front(approval);
        }
    }

    /// Takes the request off screen if `action_id` is the one showing.
    pub fn resolve(&mut self, action_id: ActionId) -> Option<WorkerApproval> {
        if self.showing() == Some(action_id) {
            return self.showing.take();
        }
        None
    }

    /// Drops every request from a worker that ended or was stopped.
    pub fn remove_worker(&mut self, id: WorkerId) {
        self.queued.retain(|a| a.worker != id);
        if self.showing.as_ref().is_some_and(|a| a.worker == id) {
            self.showing = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use hamnava_agent::teamwork::WorkerId;

    use super::ApprovalQueue;
    use crate::agents::WorkerApproval;
    use crate::types::{ActionId, RiskLevel};

    fn approval(worker: u32) -> WorkerApproval {
        WorkerApproval {
            action_id: ActionId::new(),
            worker: WorkerId(worker),
            name: format!("worker {worker}"),
            summary: "echo".into(),
            risk: RiskLevel::Medium,
            details: None,
        }
    }

    #[test]
    fn oldest_first_one_at_a_time() {
        let mut queue = ApprovalQueue::default();
        let (a, b) = (approval(1), approval(2));
        queue.push(a.clone());
        queue.push(b.clone());
        assert_eq!(queue.showing(), None);

        assert_eq!(queue.show_next(), Some(&a));
        assert_eq!(queue.showing(), Some(a.action_id));
        // While one is showing, nothing else is offered.
        assert_eq!(queue.show_next(), None);

        assert_eq!(queue.resolve(a.action_id), Some(a));
        assert_eq!(queue.showing(), None);
        assert_eq!(queue.show_next(), Some(&b));
    }

    #[test]
    fn withdraw_puts_the_showing_request_back_at_the_front() {
        let mut queue = ApprovalQueue::default();
        let (a, b) = (approval(1), approval(2));
        queue.push(a.clone());
        queue.push(b);
        assert_eq!(queue.show_next(), Some(&a));

        queue.withdraw();
        assert_eq!(queue.showing(), None);
        // The withdrawn one is first again, ahead of the one behind it.
        assert_eq!(queue.show_next(), Some(&a));
        // Withdrawing with nothing showing changes nothing.
        queue.withdraw();
        queue.withdraw();
        assert_eq!(queue.show_next(), Some(&a));
    }

    // Review Focus 5
    #[test]
    fn a_decision_for_a_withdrawn_or_unknown_action_resolves_nothing() {
        let mut queue = ApprovalQueue::default();
        let (a, b) = (approval(1), approval(2));
        queue.push(a.clone());
        queue.push(b.clone());
        assert_eq!(queue.show_next(), Some(&a));
        queue.withdraw();

        // Withdrawn: a stale answer to it resolves nothing and drops nothing.
        assert_eq!(queue.resolve(a.action_id), None);
        // Unknown id.
        assert_eq!(queue.resolve(ActionId::new()), None);
        // Queued but not showing.
        assert_eq!(queue.resolve(b.action_id), None);
        assert_eq!(queue.show_next(), Some(&a));
        // Showing a, an answer meant for b still resolves nothing.
        assert_eq!(queue.resolve(b.action_id), None);
        assert_eq!(queue.showing(), Some(a.action_id));

        // A worker that ends takes its queued and showing requests with it.
        queue.remove_worker(WorkerId(1));
        assert_eq!(queue.showing(), None);
        assert_eq!(queue.resolve(a.action_id), None);
        assert_eq!(queue.show_next(), Some(&b));
        queue.remove_worker(WorkerId(2));
        assert_eq!(queue.showing(), None);
        assert_eq!(queue.show_next(), None);
    }
}
