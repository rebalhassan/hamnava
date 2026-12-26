//! Native-only authoritative assistant completions; never a webview/telemetry payload.
use std::{fmt, time::Instant};

use zeroize::Zeroize;

use crate::MessageId;

/// A normally completed assistant answer, owned independently of UI events.
#[derive(Clone)]
pub struct CompletedReply {
    /// The same identity as the UI's response-complete event.
    pub message_id: MessageId,
    /// Only concatenated assistant text deltas, never provider metadata.
    pub text: String,
}

impl CompletedReply {
    /// Transfers the answer to its native consumer without copying it.
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::{CompletedReply, MessageId};
    /// let reply = CompletedReply { message_id: MessageId::new(), text: "Hello".into() };
    /// assert_eq!(reply.into_text(), "Hello");
    /// ```
    #[must_use]
    pub fn into_text(mut self) -> String {
        std::mem::take(&mut self.text)
    }
}

impl fmt::Debug for CompletedReply {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompletedReply")
            .field("message_id", &self.message_id)
            .field("text", &"[REDACTED]")
            .finish()
    }
}

impl Drop for CompletedReply {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// One speakable piece of a streaming reply; native-only, never serialized.
#[derive(Clone)]
pub struct ReplySegment {
    /// The turn this segment belongs to (same id as `ReplyLifecycle::Started`).
    pub message_id: MessageId,
    /// Zero-based position within the turn; consecutive, never skipped.
    pub index: u32,
    /// Raw markdown text, possibly empty on the final segment.
    pub text: String,
    /// `true` on the final segment of a normally completed reply.
    pub last: bool,
    /// What to point at when this segment starts being spoken.
    pub cue: Option<PointCue>,
}

/// Shapes the overlay shows while one reply segment is spoken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointCue {
    /// The monitor to draw on, in physical pixels.
    pub bounds: hamnava_platform::MonitorBounds,
    /// What to draw there; points in ten-thousandths of the monitor.
    pub shapes: Vec<crate::DrawShape>,
}

impl fmt::Debug for ReplySegment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReplySegment")
            .field("message_id", &self.message_id)
            .field("index", &self.index)
            .field("text", &"[REDACTED]")
            .field("last", &self.last)
            .field("cue", &self.cue.is_some())
            .finish()
    }
}

impl Drop for ReplySegment {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// A native latest-value lifecycle; missing a start must fail closed for speech.
#[derive(Clone, Debug)]
pub enum ReplyLifecycle {
    /// No currently eligible turn.
    Idle,
    /// An accepted turn, before capture/provider work starts.
    Started {
        /// Process-owned turn identity, not the provider's message identifier.
        message_id: MessageId,
        /// Monotonic acceptance time for authorization invalidation.
        started_at: Instant,
    },
    /// A matching successful normal answer; never restored history or extraction.
    Completed(CompletedReply),
}
