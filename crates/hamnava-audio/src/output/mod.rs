//! Bounded native speech playback, independent of microphone capture and inference.
mod device;
mod factory;
pub use factory::CpalOutputFactory;
mod pcm;
mod player;
mod queue;

pub use pcm::PcmDecoder;
pub use player::play_stream;

/// Longest spoken reply, in seconds: caps both audio length and wall-clock time.
/// Streaming speaks whole long replies, so this must cover 20+ sentences.
pub const MAX_SPEECH_SECS: u64 = 600;

use crate::TtsError;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::{watch, Notify};
use zeroize::Zeroizing;

/// Shared cancellation with immediate atomic output-feed invalidation.
#[derive(Clone, Default)]
pub struct PlaybackCancel(Arc<CancelState>);
#[derive(Default)]
struct CancelState {
    cancelled: AtomicBool,
    notify: Notify,
}
impl PlaybackCancel {
    /// Creates an independent cancellation identity.
    /// # Examples
    /// ```
    /// let cancel=hamnava_audio::output::PlaybackCancel::new();
    /// assert!(!cancel.is_cancelled());
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Invalidates the feed immediately and wakes all asynchronous waiters.
    /// # Examples
    /// ```
    /// let cancel=hamnava_audio::output::PlaybackCancel::new();
    /// cancel.cancel(); assert!(cancel.is_cancelled());
    /// ```
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        self.0.notify.notify_waiters();
    }
    /// Reads cancellation without locks or asynchronous work.
    /// # Examples
    /// See [`Self::cancel`].
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    /// Waits for cancellation without losing a signal sent before registration.
    /// # Examples
    /// ```
    /// # async fn example() {
    /// let cancel=hamnava_audio::output::PlaybackCancel::new();cancel.cancel();
    /// cancel.cancelled().await;
    /// # }
    /// ```
    pub async fn cancelled(&self) {
        loop {
            let notified = self.0.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// Native device preparation boundary; factories retain scoped worker join ownership.
#[async_trait]
pub trait OutputFactory: Send + Sync {
    /// Resolves the default device before POST; does not synthesize.
    /// # Errors
    /// Returns Device/Busy/Cancelled/Worker on unavailable preparation.
    /// # Examples
    /// See the implementer's preparation example.
    async fn prepare(&self, cancel: PlaybackCancel) -> Result<Box<dyn PreparedOutput>, TtsError>;
    /// Stops and joins only the worker associated with this cancellation identity.
    /// # Errors
    /// Returns a curated device or worker cleanup failure.
    /// # Examples
    /// See [`Self::shutdown`].
    async fn reap(&self, cancel: PlaybackCancel) -> Result<(), TtsError>;
    /// Cancels and awaits all owned output workers.
    /// # Errors
    /// Returns a curated device/worker failure; never waits for a remote server.
    /// # Examples
    /// ```
    /// # async fn example(factory:&dyn hamnava_audio::output::OutputFactory) {
    /// let _result=factory.shutdown().await;
    /// # }
    /// ```
    async fn shutdown(&self) -> Result<(), TtsError>;
}

/// A prepared bounded output lease, stopped on drop as well as explicit close.
#[async_trait]
pub trait PreparedOutput: Send {
    /// Feeds at most 4800 source samples with cancellable bounded backpressure.
    /// # Errors
    /// Returns curated device, limit or cancellation failures.
    /// # Examples
    /// ```
    /// # async fn example(output:&mut dyn hamnava_audio::output::PreparedOutput) {
    /// let _result=output.push(zeroize::Zeroizing::new(vec![0.0;2400])).await;
    /// # }
    /// ```
    async fn push(&mut self, samples: Zeroizing<Vec<f32>>) -> Result<(), TtsError>;
    /// Reports actual valid-source playback, not HTTP headers or silence underrun.
    /// # Examples
    /// ```
    /// # fn example(output:&dyn hamnava_audio::output::PreparedOutput) {
    /// let _metadata=output.started();
    /// # }
    /// ```
    fn started(&self) -> watch::Receiver<bool>;
    /// Marks source EOF and waits for valid samples to drain.
    /// # Errors
    /// Returns cancellation/device/worker errors.
    /// # Examples
    /// See [`Self::push`].
    async fn finish(&mut self) -> Result<(), TtsError>;
    /// Stops the device and joins its owned worker.
    /// # Errors
    /// Returns curated cleanup failures.
    /// # Examples
    /// ```
    /// # async fn example(output:Box<dyn hamnava_audio::output::PreparedOutput>) {
    /// let _result=output.close().await;
    /// # }
    /// ```
    async fn close(self: Box<Self>) -> Result<(), TtsError>;
}
