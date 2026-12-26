# Contributing

Bug reports, fixes and new canvas assets are welcome. For a larger change, open
an issue first so we can agree on the approach before you write it.

## Set up

Follow [Build from source](README.md#build-from-source). `CLAUDE.md` holds the
code rules for people and coding agents alike.

## Before you open a pull request

CI runs these on Linux, Windows and macOS. `bash tools/ci/run_local.sh` runs them
all here and prints a summary:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo build -p hamnava-mcp --features test-server --bin fake-mcp-server
cargo test --workspace --all-features

cd apps/hamnava-desktop
npm run build
npm test
```

- Add a test that fails without your fix.
- Keep one change per pull request.
- Say which operating system you tried it on. Tests cannot check overlays,
  hotkeys, microphones or real typing.
- A new agent tool needs an entry in `crates/hamnava-agent/policy.toml`. If it
  changes something the user cares about, it asks first.
- A new connector follows [docs/connectors.md](docs/connectors.md).
- Telemetry never carries text written by a user, a model or a server. See
  [docs/telemetry.md](docs/telemetry.md).

## Licence

Contributions are licensed under [Apache-2.0](LICENSE), as section 5 of the
licence describes. There is no separate agreement to sign.
