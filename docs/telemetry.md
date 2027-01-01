# Telemetry

Anonymous usage and error reports, sent to PostHog by
`apps/hamnava-desktop/src-tauri/src/telemetry.rs`. Everything goes through
Rust; the webviews have no network access.

## Turning it on for a build

Set these when compiling. Without a key the build sends nothing, so dev
builds are silent.

| Variable | Value |
| --- | --- |
| `HAMNAVA_POSTHOG_KEY` | the project token (`phc_…`); it is public, not a secret |
| `HAMNAVA_POSTHOG_HOST` | optional; default `https://us.i.posthog.com`, use `https://eu.i.posthog.com` for an EU project |

`release.yml` reads both from repository **variables** (Settings → Secrets
and variables → Actions → Variables).

In PostHog, also turn on **Settings → Project → General → IP data capture:
discard**. The app asks PostHog to skip location lookup, but the IP address
of any HTTPS request reaches the server, and only that setting stops it from
being stored.

## Events

Every event carries the app version, OS, OS version, CPU architecture and a
random id. No person profiles are created.

| Event | When | Properties |
| --- | --- | --- |
| `app_started` | launch | `first_seen`, `last_run_cut_short`, `platform_tier`, `limited_capabilities`, `webview_version`, `cpu_threads`, `provider`, which features are on, number of MCP servers |
| `app_ready` | windows created | none |
| `turn_finished` | a request ends | `outcome` (`answered`, `failed`, `stopped`), `error`, `provider`, `seconds`, `steps`, `tools`, `failed_tools`, `approvals` |
| `$exception` | see below | source location, `module`, `code`, `os_error` |

- `app_started` without `app_ready` means startup broke on that machine.
- `last_run_cut_short` means the last run never reached a clean exit: a
  native crash, a kill, or the computer shutting down.
- `error: AgentFailed` covers every failed agent run. The matching
  `$exception` has the cause in `code`, e.g. `Provider.Network`. If there is
  none, the agent stopped itself at a limit.

`$exception` appears under PostHog's Error tracking, for:

- every `tracing::warn!` / `error!` in our crates, once per launch per place;
- errors Tauri logs, such as a window that can't open;
- panics, saved to disk and sent on the next launch;
- uncaught errors in our webviews.

## The one rule

**Never send text that a user, a model, a server or an error message wrote.**
Send enum names, tool names, counts and code locations. A log line can embed a
path or a prompt, so reports say which line logged it, not what it said; look
up `file:line` at that version's tag. To tell causes apart at one line, add a
fixed `code` field: `tracing::warn!(code = "short_name", %err, "…")`.

## The user's choice

On by default, disclosed at the first step of setup and switched under Settings →
Privacy. Turning it off drops anything unsent and deletes the id; turning it
back on makes a new one. State lives in `telemetry/` in Hamnava's local data
directory, not in `config.toml`.
