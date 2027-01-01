//! Checks for the macOS port. Run on the Mac from this folder.
//!
//! - `cargo run` does the Stage 0 checks: follow the prompts it prints; it
//!   exits by itself after about 30 seconds.
//! - `cargo run -- controls` asks how apps expose their controls. See
//!   `docs/notes/mac-live-checks.md`.

// Off macOS only its tests use it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod controls;
#[cfg(target_os = "macos")]
mod mac;

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.split_first() {
        Some((first, rest)) if first == "controls" => controls::run(rest),
        _ => {
            mac::run();
            std::process::ExitCode::SUCCESS
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("mac-spike only runs on macOS");
}
