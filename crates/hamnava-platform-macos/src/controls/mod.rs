//! Reads and uses app controls through Accessibility.
mod act;
mod point;
#[cfg(target_os = "macos")]
mod read;
mod registry;
mod roles;
mod walk;
pub mod worker;

#[cfg(any(test, target_os = "macos"))]
pub use roles::bounds;

#[cfg(all(test, target_os = "macos"))]
mod live;

#[cfg(target_os = "macos")]
#[allow(unused_imports)] // not offered yet, see `lib.rs`
pub use native::MacControls;
#[cfg(target_os = "macos")]
pub use read::open_window;

#[cfg(target_os = "macos")]
mod native {
    use std::time::Duration;

    use async_trait::async_trait;
    use hamnava_platform::{
        ActOutcome, ControlKey, ControlNode, ControlSource, ControlTarget, ControlVerb,
        PlatformError, WindowControls,
    };

    use super::read::{unavailable, Session};
    use super::worker::{Failure, Worker};
    use super::{act, point};

    /// How long a caller waits for a read, a wake-up included.
    const READ_WAIT: Duration = Duration::from_secs(8);
    /// How long a caller waits for an action, its checks and the look after it.
    const ACT_WAIT: Duration = Duration::from_secs(3);

    /// The controls of other apps' windows.
    pub struct MacControls {
        worker: Worker<Session>,
    }

    impl MacControls {
        /// Starts nothing yet: the thread comes with the first read.
        pub fn new() -> Self {
            Self {
                worker: Worker::new(),
            }
        }
    }

    fn read_failure(failure: Failure) -> PlatformError {
        match failure {
            Failure::Refused(error) => error,
            Failure::TimedOut | Failure::Unfinished => {
                unavailable("the app did not show its controls in time")
            }
        }
    }

    /// A wait that ends before the action prevents it. One that ends during it
    /// leaves the result open, and a press then counts as sent, so that nobody
    /// presses again.
    fn act_result(
        verb: ControlVerb,
        result: Result<ActOutcome, Failure>,
    ) -> Result<ActOutcome, PlatformError> {
        match result {
            Ok(outcome) => Ok(outcome),
            Err(Failure::Refused(error)) => Err(error),
            Err(Failure::TimedOut) => Err(unavailable(
                "the app did not answer in time; nothing was done",
            )),
            Err(Failure::Unfinished) if verb == ControlVerb::Press => Ok(ActOutcome::Sent),
            Err(Failure::Unfinished) => Err(act::unknown()),
        }
    }

    #[async_trait]
    impl ControlSource for MacControls {
        async fn read(&self, window_id: &str) -> Result<WindowControls, PlatformError> {
            let window_id = window_id.to_owned();
            self.worker
                .run(READ_WAIT, move |session, caller| {
                    session.read(&window_id, caller)
                })
                .await
                .map_err(read_failure)
        }

        async fn read_part(
            &self,
            window_id: &str,
            key: &ControlKey,
        ) -> Result<WindowControls, PlatformError> {
            let (window_id, key) = (window_id.to_owned(), key.clone());
            self.worker
                .run(READ_WAIT, move |session, _| {
                    session.read_part(&window_id, &key)
                })
                .await
                .map_err(read_failure)
        }

        async fn act(
            &self,
            target: &ControlTarget,
            verb: ControlVerb,
            text: Option<&str>,
        ) -> Result<ActOutcome, PlatformError> {
            let (target, text) = (target.clone(), text.map(str::to_owned));
            let result = self
                .worker
                .run(ACT_WAIT, move |session, caller| {
                    act::act(session, &target, verb, text.as_deref(), caller)
                })
                .await;
            act_result(verb, result)
        }

        async fn recognise_text(&self, window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
            crate::text::recognise(window_id).await
        }

        async fn takes_click(
            &self,
            window_id: &str,
            x: i32,
            y: i32,
        ) -> Result<bool, PlatformError> {
            point::takes_click(window_id, x, y).await
        }
    }
}
