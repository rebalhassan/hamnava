//! Throwaway spike binaries live in `src/bin/`. This crate carries the
//! `benches/`-equivalent exemption for `.unwrap()`/`.expect()` per the
//! workspace's Rust rules — spike code is never shipped.
fn main() {
    println!("tools/bench: run one of the src/bin/ spike binaries instead");
}
