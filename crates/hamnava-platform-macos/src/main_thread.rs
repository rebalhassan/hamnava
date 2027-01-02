//! Short questions that only the app's main thread can answer.
use std::time::Duration;

use objc2::MainThreadMarker;

/// Runs `work` on the main thread and waits at most `wait` for its answer.
/// Not `run_on_main`: that waits for ever when the app is stuck.
#[cfg(not(test))]
pub fn ask<T: Send + 'static>(wait: Duration, work: fn(MainThreadMarker) -> T) -> Option<T> {
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    dispatch2::DispatchQueue::main().exec_async(move || {
        let _ = send.try_send(MainThreadMarker::new().map(work));
    });
    receive.recv_timeout(wait).ok().flatten()
}

/// Runs `work` here: a test runs no app, so nobody serves the main queue.
#[cfg(test)]
#[allow(clippy::unnecessary_wraps)] // the app can fail here
pub fn ask<T: Send + 'static>(_wait: Duration, work: fn(MainThreadMarker) -> T) -> Option<T> {
    // SAFETY: for the same reason nothing else uses AppKit, and every `work` only
    // reads.
    Some(work(unsafe { MainThreadMarker::new_unchecked() }))
}
