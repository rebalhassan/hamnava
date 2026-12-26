# Starter credits — implementation verification

## Status

Implemented on `feat/starter-credits`, branched from `fe179d9`. No remote deployment, push, or merge was performed.

**Feature checks pass; dependency audit does not.** Merge/release remains blocked on the unchanged baseline advisories below. Hosted and platform launch gates are listed in [the operations runbook](starter-credits-ops.md).

## Independent verification and final fixes

A separate **gpt-6-luna** process ran the complete test matrix and one read-only whole-branch review of `fe179d9..8996c57`. It reported one Important issue: provider-path refresh rejection cleared the session but did not disable credits until Settings opened.

The author completed one test-driven fix pass, without a second review:
- Chat completion, agent completion, and abort now reconcile a missing account session, persist credits-off under the shared config writer gate, and rebuild the fallback provider. Three regression tests were observed failing and then passing; a stored session is preserved across transient failures.
- Account-provider errors use curated text instead of forwarding arbitrary server response text to core tracing. The privacy regression failed before the change and passed after it.
- The proxy admits Hamnava's text and one inline screenshot, rejects unmetered document/remote-image/cache features, and reserves a separate screenshot token allowance. The admission and image-budget regressions failed before the change and passed after it.
- Usage parsing accepts legitimate nonnumeric Anthropic metadata while validating token counters. A complete stream is refunded only when both input and final output usage are known. Metadata and missing-usage regressions failed before the change and passed after it.

## Post-fix verification

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Pass |
| `cargo check --all-targets` | Pass |
| `cargo clippy --all-targets --all-features -- -D warnings` | Pass; existing third-party bindgen warnings remain |
| `cargo test --workspace --all-features` | 881 passed, 0 failed; 24 normally ignored |
| `cargo test --workspace --no-default-features` | 866 passed, 0 failed; 23 normally ignored |
| Frontend Vitest | 226 passed across 29 files |
| Frontend TypeScript/Vite build | Pass |
| Deno proxy type check | Pass |
| Deno proxy/metering tests | 21 passed |
| Real local Postgres pgTAP | 25 passed |
| Real reservation/settlement concurrency | 2 passed |
| Real local Auth integration, explicitly `--ignored` | 2 passed: email-code sign-in/consent/balance/sign-out; password signup cannot skip email verification |
| Rust documentation, warnings denied | Pass |
| Dependency audit | **Failed on unchanged baseline vulnerabilities**; registry yanked-package checks also timed out |

The final post-fix matrix deliberately did not repeat the already-failing audit: no dependency versions changed during the fix pass. Its retained failure is a blocker, not an audit exemption or a green result.

Tests ran against an isolated, real local Supabase stack using rootless Podman's Docker-compatible socket. The CLI-generated database was PostgreSQL 17. No database was mocked. Native HTTP unit tests use loopback fixtures for deterministic failure/refresh cases. Rust builds used this worktree's private target directory; frontend runs used two workers to limit resource contention.

### Normally ignored all-feature tests

The two local Auth tests below were separately invoked and passed. Other ignored hardware/platform/model/manual tests were not executed.

```text
test password_signup_cannot_skip_email_verification ... ignored, needs supabase start with email confirmation enabled
test sign_in_use_and_sign_out ... ignored, needs `supabase start`
test inference::twenty_real_model_replays_release_pcm_switch_and_idle_unload ... ignored, requires independently verified pinned models and test-observers; set HAMNAVA_TEST_MODELS
test english_fixture_transcribes ... ignored, requires independently verified model artifacts; set HAMNAVA_TEST_MODELS
test switch_unloads_before_load_and_idle_timeout ... ignored, requires independently verified model artifacts; set HAMNAVA_TEST_MODELS
test embeddings::tests::real_model_downloads_and_embeds ... ignored, network: downloads ~130 MB from huggingface.co
test capture::tests::captures_real_frame ... ignored, requires a live KDE Wayland session and portal consent
test apps/hamnava-desktop/src-tauri/src/bridge/model_setup.rs - bridge::model_setup::fetch_provider_models (line 58) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/model_setup.rs - bridge::model_setup::model_credentials_available (line 23) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/model_setup.rs - bridge::model_setup::probe_provider_model_vision (line 97) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_acknowledge_disclosure (line 97) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_delete_key (line 82) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_new_prompt_attempt (line 194) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_preview (line 162) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_set_key (line 66) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_set_preferences (line 113) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_status (line 51) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_stop (line 177) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_voices_load_more (line 147) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/tts_commands.rs - bridge::tts_commands::tts_voices_refresh (line 132) ... ignored
test apps/hamnava-desktop/src-tauri/src/bridge/window_guard.rs - bridge::window_guard::require_window (line 53) ... ignored
test apps/hamnava-desktop/src-tauri/src/vision_cache.rs - vision_cache::CacheError (line 63) ... ignored
test apps/hamnava-desktop/src-tauri/src/vision_cache.rs - vision_cache::VisionCache (line 82) ... ignored
test apps/hamnava-desktop/src-tauri/src/vision_cache.rs - vision_cache::VisionCacheKey (line 23) ... ignored
```

## Dependency remediation required before merge/release

These package versions are present at the branch base; the feature did not update them:
- `ammonia 4.2.0`: RUSTSEC-2021-0157 and RUSTSEC-2021-0158. Reported patched version: 4.2.3.
- `rustls 0.23.45`: RUSTSEC-2026-0346, RUSTSEC-2026-0347, RUSTSEC-2026-0348, and RUSTSEC-2026-0349. Reported patched version: 0.23.46.

Dependency updates require their own deliberate remediation change and fresh audit/test results. No advisories were ignored or suppressed.

## Deferred minor

Very small positive balances can display `$0.00 left` because the UI rounds to cents. The server-side integer balance and exhaustion check are unchanged.

## Execution rulings

The following are the executor's recorded decisions and their costs if wrong, in execution order:

1. Ruling: Use repository-local git exclude for .worktrees rather than commit ignore changes on main — preserves the user's dirty main checkout — cost if wrong: other clones must add their own worktree ignore.
2. Ruling: Use gpt-6-luna for final suites and whole-branch review instead of the plan's Haiku requirement; run targeted RED/GREEN tests inline — explicit user request takes precedence — cost if wrong: higher verification compute cost.
3. Ruling: Use npx-pinned local tooling and rootless Podman instead of global installs or privileged Docker — Docker socket access is denied and global installs affect the host — cost if wrong: local Supabase compatibility may require follow-up.
4. Task 1: Ruling: Reject null disclosure versions, count all unsettled reservations (not just recent ones), and revoke PUBLIC table grants — strict consent/two-open/security invariants override sample omissions — cost if wrong: stale abandoned holds need explicit operator settlement.
5. Task 1: Ruling: Use current CLI-generated PostgreSQL 17 and the minimal Auth/REST/Mailpit stack; apply SQL with psql rather than reset during startup — optional analytics/realtime fail rootless readiness and reset races initial startup — cost if wrong: full-stack/PG15 compatibility needs separate validation.
6. Task 1: Ruling: Configure both confirmation and magic-link email templates as code-only — first-time signup must not send a magic link — cost if wrong: hosted templates must both be kept in sync.
7. Task 2: Ruling: Resolve @supabase/supabase-js 2.45.4 from npm (the published package) rather than the sample JSR coordinate — preserves the pinned version — cost if wrong: npm dependency transport differs from JSR.
8. Task 3: Ruling: Use exact BigInt metering with checked integer conversion and ignore malformed usage — money and hostile/invalid provider payloads must fail safely — cost if wrong: invalid deployment prices reject requests rather than silently mischarge.
9. Task 4: Ruling: Bound request streaming and SSE buffers, reject paid server tools, validate prices/caps, curate unexpected infrastructure errors and cap settlements — untrusted requests must not bypass the spend reservation or exhaust worker memory — cost if wrong: unsupported server-tool workloads are refused.
10. Task 4: Ruling: Defer live Anthropic smoke until an operator supplies model/prices/provider credentials — none are configured and a billed external call is not authorized — cost if wrong: deployment-specific stream integration remains a launch gate.
11. Task 5: Ruling: Keep the embedded Turnstile design provisionally and gate launch on Windows/Linux release validation; do not claim a successful origin spike or publish an untested fallback — no production widget/dashboard access or Windows runner is available — cost if wrong: hosted captcha fallback must be implemented before release.
12. Task 6: Ruling: Serialize keyring session operations across all AccountClient instances and forget locally before best-effort logout — registry and Settings otherwise race rotated refresh tokens or resurrect a signed-out session — cost if wrong: account operations wait behind a slow logout.
13. Task 7: Ruling: Reject non-success/malformed/negative balances and clear only the rejected current session on HTTP 401 — stale unauthorized responses must not preserve unusable sessions or delete a newly signed-in session — cost if wrong: transport failures remain retryable instead of looking like a zero balance.
14. Task 8: Ruling: Run scoped hamnava-llm clippy at the enum-extension boundary, then workspace clippy after Task 9 adds core matches — the next task consumes this new variant — cost if wrong: cross-crate match errors are discovered one task later, not shipped.
15. Task 9: Ruling: Use a private target directory with debug symbols/incremental disabled for remaining checks — another worktree is concurrently rebuilding shared target crates; observed missing AccountSession despite the source defining it — cost if wrong: clean builds take longer but avoid cross-branch cache contamination.
16. Task 9: Ruling: Runtime SetProvider and submitted expected-provider/endpoint checks must also use the effective provider — otherwise Save can silently bypass the credits toggle — cost if wrong: the selected direct provider remains dormant until credits are disabled.
17. Task 10: Ruling: Serialize account/config transitions, reconcile disabled builds and missing sessions, bound captcha input, and switch credits off after unauthorized balance calls — sign-out/enable races must not re-enable a signed-out account — cost if wrong: Settings account operations run sequentially.
18. Task 10: Ruling: Run filtered workspace/all-feature tests rather than rebuild a separate feature graph for package-only commands — equivalent named command tests plus wider compilation coverage — cost if wrong: default-feature coverage is checked in final verification instead.
19. Task 11: Ruling: Correct the sample Section children and sign-in mock transition, reset consumed captcha tokens, invalidate codes when email changes, allowlist native error text, and reload settings after initial reconciliation — these keep the intended flow testable and prevent stale/security-sensitive UI state — cost if wrong: users must request a fresh code after changing email.
20. Task 12: Ruling: Require email confirmation explicitly, including password signup outside the desktop flow, and document both hosted templates — generated local defaults otherwise give unverified password signups a verified session — cost if wrong: all signup paths now require email ownership.
21. Final: Ruling: Leave unchanged baseline vulnerable dependency versions for a dedicated remediation change; no cargo update is bundled with this feature — dependency updates are explicitly separate work — cost if wrong: audit remains failing and merge/release is blocked pending remediation.
22. Final: Ruling: Limit credit-proxy content to text and one inline screenshot, reject documents/remote images/prompt caching, and add an explicit screenshot allowance — encoded bytes do not bound those extra provider costs — cost if wrong: non-Hamnava Anthropic-wire clients and future multi-image/document features need a separate metering design.

## Not validated

No hosted project provisioning, paid Anthropic stream, hosted JWT signing-key compatibility check, or Windows/Linux release Turnstile origin spike was performed. The embedded captcha remains provisional; its specified hosted-page fallback is required if release-origin validation fails. These are explicit launch gates, not passing tests.

## Credits cover everything (2026-12-16)

Run on Windows 11 with Strawberry Perl and the VS CMake on `PATH`.

| Check | Result |
|---|---|
| `cargo test --workspace --all-features --no-fail-fast` | 1095 passed, 7 failed — all environmental, crates unchanged by this plan: `ort_runtime` (local ONNX runtime `RuntimeIncompatible`), MCP e2e echo (needs prebuilt `fake-mcp-server`), 5 `hamnava-ipc` named-pipe tests (OS error 233) |
| `cargo test --doc -p hamnava-account -p hamnava-audio --all-features` | 12 + 27 passed |
| `cargo clippy --all-targets --all-features -- -D warnings` | Clean for every file this plan touched. Fails on pre-existing findings in files identical to `main` (`windows/mod.rs`, `llm_warmup.rs`, `speech/settings.rs`, `follow.rs`, `threads.rs`, `canvas.rs`, `mcp_runtime.rs`, `input_safety.rs`, unused deps in `hamnava-memory`/`hamnava-vision`) |
| `cargo fmt --all -- --check` | Only `speech/settings.rs`, already unformatted on `main` |
| `npm test` | 55 files, 700 tests passed |
| `npm run build` / `tsc --noEmit` | Pass |
| `deno test` (proxy) | 36 passed |
| PGlite smoke of both migrations | Pass |
| `supabase test db` (pgTAP) and `credits_concurrency.test.ts` | **Not run locally** — no Docker/Podman. Written and type-checked |
| Hosted deploy, real metered voice request | **Not run** — operator step, see the launch gate in `starter-credits-ops.md` |

Known gap: a voice-only 401 does not clear the account session at once; the next chat request reconciles it and turns credits off.
