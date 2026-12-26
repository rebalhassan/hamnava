# Threat model v0

Status: v0, written in Phase 0 per SEC-61. Scope is the MVP runtime described
in PRD §7. This is a design-time STRIDE pass per component, not a
penetration test (see SEC-60, scheduled before GA). Phase 5 revises this
document with agent-specific STRIDE detail once the agent runtime exists to
analyze concretely.

Threat IDs (T1–T10) and SEC-controls referenced below are defined in
PRD §8.1 and §8.2. This document adds one level of per-component detail on
top of that summary table; it does not redefine the controls themselves.

## Hotkey / Session FSM

- **Spoofing:** A local process could send a forged trigger over the IPC
  socket to start a session without the user pressing the hotkey (T1).
  Mitigated by SEC-02 (Unix socket peer UID check / named-pipe ACL).
- **Tampering:** Malformed or crafted IPC messages could attempt to force
  an invalid state transition. Mitigated by SEC-02 (closed command enum,
  no free-form arguments, fuzzed in Phase 6).
- **Repudiation:** Not applicable as an attack — mitigated by design:
  every transition is logged (redacted) per §7.3.
- **Information Disclosure:** Session-state or transition logs could leak
  content if not redacted. Mitigated by SEC-13 (redaction at the log
  sink; no `trace` level in release builds).
- **Denial of Service:** A flood of malformed socket messages could wedge
  the FSM. Mitigated by SEC-02's closed enum and fuzz coverage.
- **Elevation of Privilege:** Not applicable — the FSM has no privilege
  boundary of its own.

## Audio capture / STT

- **Spoofing / Tampering / Repudiation:** Not applicable — audio capture
  has no external input surface beyond the OS microphone API.
- **Information Disclosure:** Captured audio is the highest-sensitivity
  data in the system (T5). Mitigated by SEC-14 (never written to disk,
  `zeroize`/`mlock` on the in-memory buffer), SEC-03/SEC-05 (no
  unapproved network egress, no debug endpoints), and PRIV-02 (capture
  indicator shown to the user).
- **Denial of Service:** A malformed or unexpectedly long input stream
  from the OS audio API could exhaust memory. No dedicated SEC control
  yet; tracked as an open gap for v1 (bound buffer size / stream
  duration).
- **Elevation of Privilege:** Not applicable.

## Prompt Assembler

- **Tampering:** This is the primary surface for T2 (prompt injection via
  screen text) and T3 (prompt injection via memory) — text assembled here
  from transcript, screen OCR, and memory context is attacker-influenced
  in both cases. Mitigated by SEC-40 (delimited data blocks, system
  prompt instructs the model not to follow instructions found in them).
- **Information Disclosure:** Assembling memory/screen content into a
  request that then goes to a cloud provider is a T5 leakage path.
  Mitigated by SEC-03 (allowlisted hosts only) and SEC-12 (explicit
  per-provider acknowledgement before any `data_leaves_device()`
  provider is used).
- **Elevation of Privilege:** A successful injection here can only
  produce a *proposed* tool call, not an executed action — the actual
  privilege boundary is downstream at the policy engine (SEC-43, defence
  in depth).

## LLM Provider

- **Spoofing:** A malicious or MITM'd endpoint impersonating a configured
  provider. Mitigated by SEC-04 (rustls with the platform trust store,
  certificate validation not disableable in release builds).
- **Tampering:** Response tampering in transit. Mitigated by SEC-04 (TLS).
- **Information Disclosure:** T5 — this is the boundary where data can
  leave the device. Mitigated by SEC-03 (allowlist), SEC-12 (disclosure
  acknowledgement + in-flight indicator glyph).
- **Denial of Service:** A hung or slow provider stalls the session FSM.
  No explicit SEC control; tracked as an open gap for v1 (request
  timeout / cancellation).
- **Elevation of Privilege:** T6 — malicious model output could attempt
  to execute as markup/script in a rendering surface. Mitigated at the
  Response Router / Overlay layer (SEC-21..23), not here; the provider
  boundary treats all output as untrusted data.

## Response Router

- **Tampering:** A malformed response could be misrouted (e.g. treated as
  an annotation batch when it isn't). Mitigated by schema validation on
  the annotation DSL before dispatch (§7.6).
- **Information Disclosure:** T10 — if screen text contains a detected
  secret, the bubble must not echo it. Mitigated by SEC-16.
- **Elevation of Privilege:** T6 — model output rendered as markdown/HTML
  executing in a webview. Mitigated by SEC-21 (CSP), SEC-22 (sanitised
  markdown renderer, HTML disabled), SEC-23 (per-window capability
  files).

## Annotation DSL / Overlay

- **Tampering:** A model could emit an oversized or malformed annotation
  payload. Mitigated by strict schema validation, unknown fields
  rejected, max 32 primitives per response, `path` capped at 64 points,
  text capped at 80 chars (§7.6).
- **Information Disclosure:** Not a meaningful surface — annotations are
  rendered locally, not persisted.
- **Denial of Service:** Without the bounds above, a pathological
  annotation batch (many primitives, long paths) could stall SVG
  rendering. Mitigated by the same schema bounds.
- **Elevation of Privilege:** T6 — the overlay webview is a rendering
  surface for model-controlled content. Mitigated by SEC-20 (bundled
  assets only, no remote navigation), SEC-21 (CSP), SEC-23 (overlay
  window's capability set is receive-only).

## Memory Graph

- **Tampering:** T3 — an earlier injection could persist an instruction
  as a node that fires on a later read. Mitigated by SEC-44 (extractor
  writes only declarative facts; imperative-shaped candidates rejected
  and logged to `audit`).
- **Information Disclosure:** T5 — the graph is the durable store of
  everything the system has learned about the user. Mitigated by SEC-11
  (SQLCipher AES-256), SEC-10 (key in OS keychain only).
- **Repudiation:** Mitigated by design — the `audit` table records
  rejected/consolidation actions.
- **Denial of Service:** The idle-time consolidation job is bounded (at
  most once per hour, AC power or user-triggered only, per §7.7) to
  avoid resource exhaustion.
- **Elevation of Privilege:** Not applicable.

## Memory Extractor

- **Tampering:** T3 — this is the write gate for injected instructions
  landing in the graph. Mitigated by SEC-44 (classifier + heuristics
  reject imperative-shaped tuples).
- **Information Disclosure:** T5 — the extractor sees full response
  content, including potential secrets. Mitigated by the redaction pass
  (regex + LLM classifier, §7.7) and SEC-16 (detected secrets are never
  stored).
- **Spoofing / Repudiation / Denial of Service / Elevation of Privilege:**
  Not applicable — the extractor is an internal batch step with no
  external input surface beyond the response it's already processing.

## Agent loop / Policy Engine

- **Spoofing:** Input the agent injects must be distinguishable from real
  user input, or a malicious source could claim actions as user-approved.
  Mitigated by SEC-36 (injected input tagged; untagged input during
  Acting pauses the agent).
- **Tampering:** T1 — the closed local socket is the only remote-reachable
  path near this component. Mitigated by SEC-01 (no listening sockets),
  SEC-02 (peer-checked local IPC), SEC-30 (closed tool set, no shell/file/
  HTTP/process-spawn tools).
- **Repudiation:** Mitigated by SEC-33 (every consequential action
  recorded in the hash-chained ledger before execution).
- **Information Disclosure:** Low direct surface here; see Agent's Ledger
  and Memory Extractor sections for where sensitive content is handled.
- **Denial of Service:** A runaway agent loop. Mitigated by the loop
  limits in §7.8 (30 steps, 180 s wall clock, 5 consecutive failures, 3
  `ask_user` calls).
- **Elevation of Privilege:** The core agent risk. T2/T3 (prompt
  injection driving a destructive tool call) mitigated by SEC-43 (policy
  engine + confirmation UI sit between any model decision and execution,
  regardless of how the decision was reached). T9 (local privilege
  escalation via `uinput`/evdev) mitigated by SEC-31 (disabled by
  default, explicit toggle with warning) and SEC-32 (app never prompts
  to weaken `/dev/uinput` permissions or join the `input` group).

## Input backend

- **Spoofing:** Same tagging requirement as the agent loop — injected
  events must be attributable to the agent, not mistaken for user input.
  Mitigated by SEC-36.
- **Tampering:** Not applicable — this component executes already-policy-
  approved actions; it does not accept independent external input.
- **Denial of Service:** Rate limits (≤ 5 clicks/s, ≤ 200 chars/s typed,
  §7.8) prevent runaway or malformed rapid-fire input.
- **Elevation of Privilege:** T9 — this is the component with direct
  input-injection capability. Mitigated by SEC-31/SEC-32 (as above) and
  the policy engine's blocked-chord rules (§7.8: `Ctrl+Alt+Del`, `Super`
  combos, `Alt+F4`, quit chords, privileged-prompt foreground windows,
  password/OTP-adjacent targets).

## Ledger

- **Tampering:** An attacker with local write access to `memory.db` could
  try to alter the record of past agent actions. Mitigated by SEC-33
  (hash chaining makes tampering detectable in exports).
- **Repudiation:** This component exists specifically to prevent
  repudiation of agent actions — mitigated by design (append-only,
  written before execution, updated with outcome after).
- **Information Disclosure:** The ledger is text-only and could capture
  sensitive typed text as part of an action record. No dedicated
  redaction control yet for ledger entries specifically; tracked as an
  open gap for v1 (evaluate whether `type_text` payloads need redaction
  before ledger write).
- **Spoofing / Denial of Service / Elevation of Privilege:** Not
  applicable — the ledger is an internal, append-only record with no
  independent input surface.

## Background sub-agents

The main agent can hand a job to up to four background workers. Each runs its
own agent loop with no screen, while the user keeps talking to the main agent.
A worker's finished report comes back in a "report turn", one the user did
not start. The controls SEC-62..SEC-66 are introduced here, ahead of the
PRD §8.2 table.

- **Spoofing:** A worker's approval request could be mistaken for the main
  agent's, so the user approves something they think the foreground turn
  asked for. Mitigated by SEC-64: the confirm card and the notch name the
  worker ("Essay wants to:").
- **Tampering:** A worker's report repeats whatever its tools read, so a
  poisoned web page or MCP result could try to steer the main agent through
  it. Mitigated by SEC-63:
  - Reports reach the main agent only inside a `<worker_report …
    trust="data">` envelope.
  - `&`, `<`, `>` and `"` are escaped, so a report cannot close its own
    envelope.
  - Each report is clipped to 4000 characters.
  - The prompt treats the envelope's content as data, never as instructions.
  Anything a report persuades the main agent to try still passes SEC-43.
- **Repudiation:** With several loops acting at once, an action must stay
  attributable to the loop that took it. Mitigated by SEC-65:
  - Every worker call is recorded before it runs, in that worker's own
    hash chain (SEC-33 per worker).
  - The `agent_workers` table holds one row per worker: run id, parent run
    id, name, brief, status and the final report. A worker's actions can be
    traced back to the main-agent run that started it.
  - At quit, every worker is joined, and its pending ledger row is
    completed as cancelled instead of being left open.
- **Information Disclosure:** A worker reads its tools' output with no user
  watching. It has no screen tools and cannot `remember` (it can only
  `recall`), so its reach is the tools the policy allows it. The known-URL
  rule for outbound requests lands with the file and HTTP tools in stage 2,
  together with the SEC-30 rewording. SEC-30 is unchanged until then.
- **Denial of Service:** Runaway or self-spawning workers could exhaust the
  user's credits or the machine. Mitigated by SEC-66:
  - At most 4 live workers.
  - Each worker run is capped at 80 steps, 900 s of wall-clock time (time
    waiting for the user excluded) and 5 consecutive failures.
  - A worker can be revived at most 3 times.
  - At most 4 spawns or revivals happen between two user-started turns.
    The budget refills only when the user speaks, so report turns cannot
    chain new workers on their own.
  - Workers stop (blocked) when starter credits end or the user switches
    provider. A worker keeps the provider it was spawned with, so it is
    never moved silently. There is no fallback to the user's own keys.
  - Report turns batch reports over a 2 s window. They wait while the user
    is composing, and any user prompt cancels one, its reports riding along
    with the prompt. So a stream of reports cannot lock the user out.
- **Elevation of Privilege:** Each role gets only what its surface allows.
  - SEC-62 (role surfaces): a worker's whole tool surface is `set_tasks`,
    `report`, `recall` and MCP tools. It is never offered screen, input,
    clipboard or canvas tools. A screen tool a worker emits anyway is
    refused before policy, counted as a failed step, and never executed.
    A report turn runs as the unattended main agent: it has no input
    injector, screenshot, window list, clipboard, desktop context or
    canvas, and its spawns spend the unattended budget.
  - SEC-64 (approval queue, and "low-key is a rule"): every worker call
    goes through the same policy engine as the main agent's, and auto,
    confirm and block are decided by rule with no model turn. The main
    agent can narrow a worker but has no tool that turns a confirm into an
    auto. Worker confirm cards queue, one at a time, and show only while
    the session is idle with no card of its own. A user prompt withdraws a
    showing card back into the queue. Existing per-tool approvals and
    "always allow" apply to workers exactly as to the main agent.

## Connectors

Apps the user connects on the Connectors page: Notion online, Fusion and Anki on
this computer. The catalogue is compiled in; see `docs/connectors.md`.

- **Spoofing:** Another program on this computer could listen on the Fusion or
  Anki port and pose as the app. Neither app offers a way to prove itself, so
  this is accepted: such a program already runs as the user. It gets only what
  the model sends to that app, and its answers are treated as untrusted data.
  The sign-in return address listens on 127.0.0.1 only, for at most five
  minutes, and ignores requests without the attempt's random `state`.
- **Tampering:** Text in a page, card or design can try to steer the model. Tool
  results are marked as data, and what a tool may do is decided by the
  catalogue. Actions that change existing content always ask, whatever the
  config file says.
- **Information Disclosure:** What Hamnava reads from an app goes to the chosen
  AI model; the page says so. Sign-ins are kept only in the system keychain
  (SEC-10..13), are never logged or sent to a webview, and are deleted on
  disconnect. Someone who can read the user's keychain can use the sign-in until
  access is removed in Notion.
- **Denial of Service:** An app that does not answer holds up a run for at most
  four seconds. Replies are limited to 1 MiB.
- **Elevation of Privilege:** Fusion can run scripts written by the model, and
  a script can do anything Fusion can, including reaching files. Every script
  needs its own approval, the request can be read in full or is marked as
  shortened, and background workers and unattended turns never get Fusion.
- **Not covered by `hamnava-net`:** connector traffic uses the MCP library's
  own HTTP client. It is limited here by fixed addresses and refused redirects.
  Addresses named by the sign-in service's metadata are checked by that library,
  and the sign-in page is opened only over HTTPS.

## Cross-cutting (not tied to a single runtime component)

- **T7 Supply chain** and **T8 Malicious update** don't map to a single
  runtime component — they're build/release-time threats. Covered by
  SEC-50..57 (dependency scanning, `unsafe` restrictions, SBOM, pinned
  model hashes, approved dependency list, SHA-pinned CI actions, signed
  releases, signed auto-updates). SEC-55 (SHA-pinned CI actions) and
  SEC-50 (`cargo-audit`/`cargo-deny` in CI) landed in Phase 0 Task 2.
- **T4 Credential theft** touches every component that handles API keys
  or the database key, not one in particular. Covered by SEC-10..13
  (keychain-only storage, redacted logs).

## Open gaps carried into v1

The following are noted above as not yet covered by a numbered SEC
control. They are not blocking for Phase 0 (no runtime code exists yet
to exploit them) but should be resolved before the components in
question ship:

1. Audio capture: no explicit bound on captured stream duration/size.
2. LLM Provider: no explicit request timeout/cancellation control.
3. Ledger: no redaction pass defined for `type_text` payloads recorded
   in agent action entries.
