//! Stage 0 checks for the macOS port. Run on the Mac with `cargo run` from
//! this folder and follow the prompts it prints; it exits by itself after
//! about 30 seconds.

#[cfg(target_os = "macos")]
mod mac;

fn main() {
    #[cfg(target_os = "macos")]
    mac::run();
    #[cfg(not(target_os = "macos"))]
    eprintln!("mac-spike only runs on macOS");
}
