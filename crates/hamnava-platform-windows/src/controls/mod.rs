//! Reads and uses app controls through UI Automation.
mod read;
mod worker;

use std::time::Duration;

use async_trait::async_trait;
use hamnava_platform::{
    ActOutcome, ControlKey, ControlNode, ControlSource, ControlTarget, ControlVerb, PlatformError,
    WindowControls,
};

use self::{
    read::{unavailable, Session},
    worker::{Failure, Worker},
};

/// How long a caller waits for a read, a wake-up included.
const READ_WAIT: Duration = Duration::from_secs(8);

/// The controls of other apps' windows.
pub struct WindowsControls {
    worker: Worker<Session>,
}

impl WindowsControls {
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
        Failure::Unfinished => unavailable("the app did not show its controls in time"),
    }
}

#[async_trait]
impl ControlSource for WindowsControls {
    async fn read(&self, window_id: &str) -> Result<WindowControls, PlatformError> {
        let window_id = window_id.to_owned();
        self.worker
            .run(READ_WAIT, move |session, given_up| {
                session.read(&window_id, given_up)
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
        Err(unavailable("using controls is not available yet"))
    }
    async fn recognise_text(&self, window_id: &str) -> Result<Vec<ControlNode>, PlatformError> {
        crate::text::recognise(window_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows_list::WindowsWindowManager;
    use hamnava_platform::{ControlRole, WindowManager};

    /// Counts and times only: nothing of this PC's windows is printed.
    async fn live_read(app: &str) -> (WindowsControls, WindowControls) {
        let window = WindowsWindowManager
            .list()
            .await
            .unwrap()
            .into_iter()
            .find(|window| window.app.eq_ignore_ascii_case(app))
            .expect("open the app before running");
        let source = WindowsControls::new();
        let read = source.read(&window.id).await.unwrap();
        report(app, &read);
        (source, read)
    }

    fn report(app: &str, read: &WindowControls) {
        let usable = |node: &&ControlNode| node.verbs.iter().any(|v| *v != ControlVerb::Focus);
        println!(
            "{app}: {} controls, {} usable, {} values, {} ms, truncated {}",
            read.nodes.len(),
            read.nodes.iter().filter(usable).count(),
            read.nodes.iter().filter(|n| n.value.is_some()).count(),
            read.read_ms,
            read.truncated
        );
    }

    #[tokio::test]
    async fn a_window_that_is_not_there_is_an_error() {
        let source = WindowsControls::new();
        assert!(source.read("0").await.is_err());
        assert!(source.read_part("0", &ControlKey(vec![1])).await.is_err());
    }

    #[tokio::test]
    #[ignore = "Open Notepad and Chrome before running"]
    async fn live_reads_notepad() {
        let (_, read) = live_read("notepad").await;
        assert!(read.nodes.iter().any(|node| {
            matches!(node.role, ControlRole::Edit | ControlRole::Document)
                && node.verbs.contains(&ControlVerb::Fill)
        }));
    }

    #[tokio::test]
    #[ignore = "Open Notepad and Chrome before running"]
    async fn live_wakes_chrome() {
        let (source, first) = live_read("chrome").await;
        assert!(first.nodes.len() >= 50);
        let second = source.read(&first.window_id).await.unwrap();
        report("chrome again", &second);
        assert!(second.read_ms < 400, "{} ms", second.read_ms);
    }
}
