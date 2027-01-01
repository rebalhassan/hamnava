//! Reads and uses app controls through Accessibility.
#[cfg(target_os = "macos")]
mod read;
mod registry;
mod roles;
mod walk;
mod worker;

#[cfg(any(test, target_os = "macos"))]
pub use roles::bounds;

#[cfg(all(test, target_os = "macos"))]
mod live;

#[cfg(target_os = "macos")]
#[allow(unused_imports)] // not offered yet, see `lib.rs`
pub use native::MacControls;
#[cfg(target_os = "macos")]
pub use read::check_process;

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

    /// How long a caller waits for a read, a wake-up included.
    const READ_WAIT: Duration = Duration::from_secs(8);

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
            _target: &ControlTarget,
            _verb: ControlVerb,
            _text: Option<&str>,
        ) -> Result<ActOutcome, PlatformError> {
            Ok(ActOutcome::Unsupported)
        }

        async fn recognise_text(&self, window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
            crate::text::recognise(window_id).await
        }
    }
}
