//! Linux-only spike; see `spike.rs`. Other targets build an empty binary so
//! the workspace still compiles (and CI stays green) on Windows and macOS.
#[cfg(target_os = "linux")]
mod spike;

fn main() {
    #[cfg(target_os = "linux")]
    spike::main();
}
