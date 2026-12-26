//! SEC-14 / §11 "Security | No disk writes": runs one capture-cycle-worth
//! of downscale+encode work under `strace`, then asserts zero write-mode
//! `openat` calls. Skips (rather than fails) when `strace` isn't
//! installed, since this is a Linux-specific tool not present on every
//! dev machine or CI image.
// Linux-only: `strace` and `openat` are Linux concepts, and the Windows CI
// image ships an unrelated MSYS `strace.exe` that would otherwise be picked up.
#![cfg(target_os = "linux")]

use std::process::Command;

const WORKER_ENV: &str = "HAMNAVA_VISION_STRACE_WORKER";

fn synthetic_frame(width: u32, height: u32) -> hamnava_platform::CaptureFrame {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            rgba.push((x % 256) as u8);
            rgba.push((y % 256) as u8);
            rgba.push(((x + y) % 256) as u8);
            rgba.push(255);
        }
    }
    hamnava_platform::CaptureFrame {
        rgba,
        width,
        height,
        monitor: 0,
    }
}

#[test]
fn capture_cycle_makes_zero_write_mode_openat_calls() {
    // Re-entrancy: when invoked as the strace worker, just do the work
    // and return — no assertions here, the parent process checks the log.
    if std::env::var(WORKER_ENV).is_ok() {
        let frame = synthetic_frame(3840, 2160);
        hamnava_vision::encode_frame(frame).expect("encode should succeed under strace");
        return;
    }

    if Command::new("strace").arg("-V").output().is_err() {
        eprintln!("skipping: strace is not installed");
        return;
    }

    let exe = std::env::current_exe().expect("test binary path");
    let log_path =
        std::env::temp_dir().join(format!("hamnava-vision-strace-{}.log", std::process::id()));

    let status = Command::new("strace")
        .args(["-f", "-e", "trace=openat", "-o"])
        .arg(&log_path)
        .arg(&exe)
        .arg("--exact")
        .arg("capture_cycle_makes_zero_write_mode_openat_calls")
        .env(WORKER_ENV, "1")
        .status()
        .expect("failed to launch strace worker process");
    assert!(status.success(), "worker process failed under strace");

    // Reading our own strace log is the one disk read this test itself
    // does — it is not part of the capture cycle under test, matching
    // spike S5's convention (tools/bench/s5-results.md: "expect: only the
    // strace log itself").
    let log = std::fs::read_to_string(&log_path).expect("read strace log");
    let write_opens: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("openat("))
        .filter(|line| {
            line.contains("O_WRONLY") || line.contains("O_RDWR") || line.contains("O_CREAT")
        })
        .collect();

    let _ = std::fs::remove_file(&log_path);

    assert!(
        write_opens.is_empty(),
        "capture cycle made write-mode openat calls: {write_opens:#?}"
    );
}
