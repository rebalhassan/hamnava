//! Window and app handles are cloned on background threads all the time (the
//! pet's follow loop alone does it ~60 times a second). In `tauri-runtime-wry`
//! 2.11.4 each clone also copied a non-atomic `Rc` owned by the main thread,
//! which corrupted memory and closed the app after minutes to hours.
//!
//! A failure here is a crash of this test binary, not an assertion.
#![cfg(windows)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn handles_can_be_cloned_on_two_threads_at_once() {
    let app = tauri::Builder::default()
        .any_thread()
        .build(tauri::test::mock_context::<tauri::Wry, _>(
            tauri::test::noop_assets(),
        ))
        .expect("the app builds");

    let done = Arc::new(AtomicBool::new(false));
    let background = std::thread::spawn({
        let (handle, done) = (app.handle().clone(), Arc::clone(&done));
        move || {
            while !done.load(Ordering::Relaxed) {
                drop(handle.clone());
            }
        }
    });
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        drop(app.handle().clone());
    }
    done.store(true, Ordering::Relaxed);
    background.join().expect("the background thread finishes");
}
