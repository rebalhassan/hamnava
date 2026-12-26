//! Live check of global hotkeys. Not a `cargo test`, because Carbon delivers
//! hotkeys only while the main thread runs an event loop.
//!
//! `cargo run -p hamnava-platform-macos --example live_hotkeys`, then hold
//! Option+C for about two seconds and let go. Exits by itself within 15 s.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    live::main()
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod live {
    use std::ffi::c_void;
    use std::process::ExitCode;
    use std::ptr::{null, null_mut};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use hamnava_platform::{HotkeyEdge, HotkeyError, PlatformBackend};
    use hamnava_platform_macos::MacosBackend;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn ReceiveNextEvent(
            type_count: usize,
            types: *const c_void,
            timeout_seconds: f64,
            pull: u8,
            event: *mut *mut c_void,
        ) -> i32;
        fn GetEventDispatcherTarget() -> *mut c_void;
        fn SendEventToEventTarget(event: *mut c_void, target: *mut c_void) -> i32;
        fn ReleaseEvent(event: *mut c_void);
    }

    pub fn main() -> ExitCode {
        let deadline = Instant::now() + Duration::from_secs(15);
        let checks = std::thread::spawn(checks);
        while !checks.is_finished() {
            if Instant::now() > deadline {
                eprintln!("FAIL: timed out");
                return ExitCode::FAILURE;
            }
            pump();
        }
        match checks.join() {
            Ok(Ok(())) => {
                println!("PASS");
                ExitCode::SUCCESS
            }
            Ok(Err(reason)) => {
                eprintln!("FAIL: {reason}");
                ExitCode::FAILURE
            }
            Err(_) => ExitCode::FAILURE,
        }
    }

    /// Waits up to 0.1 s for one event and dispatches it. Waiting also runs the main queue.
    fn pump() {
        let mut event = null_mut();
        // SAFETY: called on the main thread; zero types with a null list means
        // any event, and `event` is a valid place for the result.
        if unsafe { ReceiveNextEvent(0, null(), 0.1, 1, &mut event) } == 0 {
            // SAFETY: the call above succeeded and pulled the event, so `event`
            // is valid and ours to release exactly once.
            unsafe {
                SendEventToEventTarget(event, GetEventDispatcherTarget());
                ReleaseEvent(event);
            }
        }
    }

    #[tokio::main(flavor = "current_thread")]
    async fn checks() -> Result<(), String> {
        let registrar = || MacosBackend::new().hotkeys().ok_or("no hotkey backend");
        let (mut first, mut second) = (registrar()?, registrar()?);

        first
            .register("Alt+C", Box::new(|| {}))
            .await
            .map_err(|err| err.to_string())?;
        let taken = second.register("Alt+C", Box::new(|| {})).await;
        if !matches!(taken, Err(HotkeyError::NotGranted)) {
            return Err(format!("a chord already held gave {taken:?}"));
        }
        first.unregister().await;
        second
            .register("Alt+C", Box::new(|| {}))
            .await
            .map_err(|err| format!("after unregister: {err}"))?;
        drop(second);
        println!("ok: a chord is refused while held, and moves after unregister");

        let (tx, edges) = mpsc::channel();
        first
            .register_hold(
                "Alt+C",
                Box::new(move |edge| {
                    println!("{edge:?}");
                    let _ = tx.send(edge);
                }),
            )
            .await
            .map_err(|err| format!("after drop: {err}"))?;
        println!("ok: dropping a registrar releases its chord");

        println!("Hold Option+C for about two seconds, then let go.");
        for expected in [HotkeyEdge::Pressed, HotkeyEdge::Released] {
            let got = edges.recv_timeout(Duration::from_secs(12));
            if got != Ok(expected) {
                return Err(format!("expected {expected:?}, got {got:?}"));
            }
        }
        Ok(())
    }
}
