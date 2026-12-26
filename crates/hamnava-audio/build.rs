//! Links Windows system libraries that the bundled Whisper build needs but
//! does not declare.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // ggml's CPU backend reads CPU details from the registry (RegOpenKeyExA and
    // friends, in advapi32), but whisper-rs-sys never asks for advapi32. Most
    // binaries pick it up from other crates; one that links only Whisper, such
    // as the `whisper_bindings` test, fails with LNK2019 without this.
    let inference = std::env::var_os("CARGO_FEATURE_INFERENCE").is_some();
    if inference && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }
}
