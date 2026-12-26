fn main() {
    // Only the Linux spikes embed a Tauri context; elsewhere the binaries are
    // empty stubs, and tauri-build would demand Windows/macOS icon assets.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        tauri_build::build();
    }
}
