YOU MUST NOT WRITE: co-authored by claude, in the commit messages!

# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

**hamnava** is a desktop application built with:
- **Frontend**: React 19 + TypeScript + Vite
- **Backend**: Rust with Tauri 2
- **Platform**: Cross-platform desktop app (Windows, macOS, Linux)

The app follows the Tauri desktop pattern where the React frontend communicates with Rust backend commands via the Tauri IPC bridge.

## Architecture

### Frontend Structure (`/src`)
- **App.tsx**: Main React component — demonstrates Tauri command invocation
- **main.tsx**: React entry point
- Uses `@tauri-apps/api` to invoke Rust commands and interact with system APIs

### Backend Structure (`/src-tauri`)
- **src/lib.rs**: Rust command handlers decorated with `#[tauri::command]`
  - Commands defined here are automatically exposed to the frontend via `invoke()`
  - Use `tauri::generate_handler![command_name]` to register commands in the Tauri builder
- **Cargo.toml**: Rust dependencies (tauri, tauri-plugin-opener, serde, etc.)
- **tauri.conf.json**: App configuration (window size, build commands, bundle settings)

### Build Process
1. **Dev**: `npm run dev` starts Vite dev server on port 1420
2. **Frontend Build**: `npm run build` runs TypeScript type-check + Vite bundle to `/dist`
3. **Desktop Launch**: `npm run tauri -- dev` runs frontend via beforeDevCommand, then launches the Tauri window pointing to localhost:1420
4. **Production Build**: `npm run tauri -- build` compiles Rust + bundles frontend → distributable app

### Markdown Inspection Protocol
- NEVER read large Markdown files (>200 lines) entirely into context using file tools.
- Always inspect the structure first using grep:
  `grep -n -E '^(#{1,4}) ' <file.md>`
- Once you locate the line numbers for the target heading, read ONLY that section:
  `sed -n '<start_line>,<end_line>p' <file.md>`

## Development Commands

```bash
# Start development (full desktop app with hot reload)
cd apps/hamnava-desktop && npm run tauri -- dev

# Start frontend-only dev server (useful for testing API calls)
cd apps/hamnava-desktop && npm run dev

# Type-check + build frontend
cd apps/hamnava-desktop && npm run build

# Preview production build
cd apps/hamnava-desktop && npm run preview

# Build production desktop app
cd apps/hamnava-desktop && npm run tauri -- build

# Direct tauri-cli access
cd apps/hamnava-desktop && npm run tauri -- [command]
```

### Adding Rust Commands

1. Define a `#[tauri::command]` function in `src-tauri/src/lib.rs`
2. Register it in the `tauri::generate_handler!` macro in the `run()` function
3. From React, call it: `invoke("command_name", { arg1: value1 })`

### Frontend-Backend Communication

The app uses Tauri's strongly-typed command system:
- Frontend: `invoke<ReturnType>("command_name", { params })`
- Backend: `#[tauri::command] fn command_name(params) -> ReturnType`

## Configuration

- **Vite**: `vite.config.ts` — handles React plugin, Tauri dev server setup (port 1420, HMR)
- **TypeScript**: `tsconfig.json` — strict mode enabled, targets ES2020
- **Tauri App**: `src-tauri/tauri.conf.json` — window size (800x600), bundle settings, security (CSP disabled for dev)

## Key Dependencies

- **react**: UI framework (v19)
- **@tauri-apps/api**: Frontend bridge for invoking Rust + system APIs
- **@tauri-apps/plugin-opener**: Plugin for opening URLs/files
- **vite**: Frontend bundler
- **tauri**: Rust framework (v2)

## Notes

- TypeScript strict mode is enabled — all types must be explicit
- The app window runs at 800x600 by default (configurable in `tauri.conf.json`)
- CSP is disabled (`"csp": null`) for development ease
- Vite config ignores `src-tauri` in watch to avoid rebuilds when Rust changes (Tauri handles that separately)

## Rust rules to must remember!

### Core Rules

- Ownership: prefer owned types (`String`, `Vec<T>`, `PathBuf`) in public APIs; borrow inside implementations. Don't expose explicit lifetimes in `pub` signatures unless `Cow<'_, _>` is genuinely the right call.
- Borrowing: never hold a `std::sync::Mutex` guard across `.await`; use `tokio::sync::Mutex` or restructure to drop the guard first. No `&mut` aliasing tricks via raw pointers.
- Errors: libraries derive `thiserror::Error` on a typed `enum` per crate, with `#[from]` for transparent wrapping and `#[source]` for chains. Binaries return `anyhow::Result<T>` and add `.with_context(|| ...)?` at every boundary.
- `unsafe`: `#![deny(unsafe_code)]` (or `forbid`) at the crate root by default. Every `unsafe` block must have a `// SAFETY:` comment immediately above explaining which invariants hold and why. Every `unsafe fn` documents its preconditions in a `# Safety` doc section.
- Concurrency: spawned tasks (`tokio::spawn`) keep their `JoinHandle` and are awaited or aborted on shutdown — fire-and-forget tasks leak. Long-running loops honor cancellation via `tokio::select!` against a shutdown signal.

### Style Rules

- Lints: crate root sets `#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]` and `#![deny(unsafe_op_in_unsafe_fn)]`. CI runs `cargo clippy --all-targets --all-features -- -D warnings`. No blanket `#[allow]` at the crate root — narrow allows only, with a comment explaining why.
- Naming: `snake_case` for modules, functions, variables, fields; `CamelCase` (UpperCamelCase) for types, traits, enum variants; `SCREAMING_SNAKE_CASE` for `const` and `static`. No Hungarian notation, no abbreviations beyond well-known ones (`url`, `id`, `db`).
- Formatting: `cargo fmt --all -- --check` runs in CI. No hand-formatted blocks. Imports grouped: std, external crates, local — `rustfmt` handles the order.
- Docs: every `pub` item carries `///` doc comments with a one-sentence summary on the first line. `pub fn` returning `Result` documents `# Errors`; functions that can panic document `# Panics`; every `pub fn` has a `# Examples` block that compiles (`cargo test --doc`).
- Logging: use `tracing` (`info!`, `error!`, `#[tracing::instrument(skip(secrets))]`). Never `println!` / `eprintln!` in library code.

### Testing Rules

- Unit tests live inside the module in a `#[cfg(test)] mod tests { ... }` block — they have access to private items.
- Integration tests live in the top-level `tests/` directory; each `tests/foo.rs` is a separate crate that imports only the public API.
- Property-based testing with `proptest` (or `quickcheck`) for any function with non-trivial input space — parsers, validators, math, serde round-trips.
- Async tests use `#[tokio::test]`; sync tests use `#[test]`. Doc-tests run via `cargo test --doc` and gate API drift.
- CI runs `cargo test --all-features --workspace` AND `cargo test --no-default-features` so feature-gated code compiles both ways.
- Repository tests run against a real database (testcontainers or a dockerized DB) — never mock the DB; mocked tests pass while broken queries ship.

### Security Invariants

- No `unwrap()` or `expect()` in production paths. CI greps for `\.unwrap\(\)` and `\.expect\(` on `*.rs` outside `tests/`, `examples/`, `benches/` and fails the build. `expect("...")` is allowed only when the message documents an invariant the type system can't express.
- No `todo!()`, `unimplemented!()`, or `panic!()` as flow control in shipped code. CI fails on any of these reachable from `pub` APIs.
- Explicit lifetime annotations are required wherever elision is ambiguous; never relabel `'a`, `'b`, `'c` in public signatures — name them descriptively (`'src`, `'cfg`).
- Integer arithmetic on untrusted input uses `checked_*`, `saturating_*`, or `wrapping_*` explicitly — never rely on debug-only overflow checks for security-relevant math.
- Indexing (`vec[i]`, `map[k]`) panics on out-of-bounds; prefer `.get(i)` returning `Option`. Never index user-controlled offsets directly.
- Never log secrets, tokens, or PII. `#[serde(skip)]` on secret fields; redact at the boundary, not after the fact. Wire DTOs are separate types from domain types that hold credentials.

### Workflow Rules

- `cargo check --all-targets` before `cargo build` — it's faster and catches the same type errors. Configure your editor to run it on save.
- `cargo clippy --all-targets --all-features -- -D warnings` before every commit. Warnings are errors.
- `cargo fmt --all` before every commit. CI fails on unformatted code.
- `cargo audit` runs in CI weekly and on every `Cargo.lock` change — known advisories block the build until patched.
- `cargo deny check` enforces the license + advisory + source policy declared in `deny.toml`.
- `cargo update` is a deliberate action with its own PR — never bundled with feature work.
- `cargo doc --no-deps -- -D warnings` runs in CI; missing docs and broken intra-doc links fail the build.
- Library crates set `default-features = false` on every dependency and opt into exactly the features they use.
- Workspaces: one `Cargo.lock` at the workspace root, never per-crate. Shared dependency versions live under `[workspace.dependencies]` so all members agree.
- WASM targets: avoid `std::time::Instant`, threads, and blocking I/O — gate them behind `#[cfg(not(target_arch = "wasm32"))]` or use `wasm-bindgen-futures` and `web-time` shims.

### Common Cargo Commands

```bash
cargo check --all-targets
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cargo test --all-features --workspace
cargo test --no-default-features
cargo test --doc
cargo doc --no-deps -- -D warnings
cargo audit
cargo deny check
```
