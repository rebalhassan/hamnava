# Threat model

What could go wrong when a model can see a screen and use a computer, what
Hamnava does about it, and what it does not cover. Written from the code by
the project itself. There has been no outside audit or penetration test.

## What we protect

Screenshots, recordings, conversations, memories, API keys, files, and control
of the mouse and keyboard.

## Threats and controls

### Text on a screen, page or file tries to steer the agent

The main risk, and one no current model fully resists.

- A policy engine checks every action, not the model.
  [`policy.toml`](../crates/hamnava-agent/policy.toml) holds the default rules.
- Clicking, typing, opening apps and links, reading the clipboard, and editing,
  moving or deleting files ask first by default. A user can choose to always
  allow some of these.
- A web address opens without asking only if the user wrote it in the current
  request or a search returned it. A link on a page, or an address in a file, an
  earlier reply, a worker's orders or its report, asks first.
- Typing into a password prompt or a system permission window is refused, and so
  is using any control there. The value of a password field is never read.
- The controls of common password managers, Keychain Access and the privacy pages
  of the Mac's System Settings are not read or used, and nothing is clicked or
  typed there. A screenshot can still show such a window, or a password or
  permission prompt. The windows are recognised by the names of the program and the
  window. For the Mac's own programs these are the English names, so the rule can
  miss them on a Mac in another language.
- Text from tools and background workers is marked as data in the prompt. This
  lowers the risk; it does not remove it.
- Facts that read like instructions are not saved to memory.

### The agent does something unwanted

- A take-back-control key stops it. Where Hamnava can follow the pointer,
  moving the mouse pauses it.
- There is no built-in tool for running commands.
- File tools are limited to the folders the user allows, and refuse Hamnava's
  own settings and data.
- Clicks and typing are rate limited.
- Actions are recorded in a hash-chained log, so later edits to it show.

### Background workers

- By default at most four run at once, for up to 15 minutes each.
- They can use files, the web, memory lookups and MCP tools. They cannot see
  the screen or use the mouse, keyboard or clipboard.
- Their actions go through the same policy, and an approval names the worker.

### Model output runs code

- Windows load only bundled code under a content security policy.
- Canvas code from the model runs in a sandbox with no network and no access to
  the app.

### Data leaks from the computer

- Memory is an encrypted SQLCipher database. Its key is in the system keychain.
- API keys and sign-ins are kept in the system keychain.
- Recordings and screenshots stay in memory. Audio buffers are wiped after use.
- Text that looks like an email address, phone number, card number or API key is
  removed from facts before they are saved.
- [Telemetry](telemetry.md) never carries text written by a user or a model.

### Another program on the computer

- Hamnava's local control channel accepts two fixed commands: show
  itself, and report its status. It is limited to the same user.
- A program already running as the user can read what that user can, including
  saved conversations. Hamnava does not defend against that.

### A bad update or dependency

- Updates are installed only if signed with the project's key.
- Speech models are checked against fixed SHA-256 hashes.
- CI checks dependencies for known vulnerabilities. Accepted exceptions and the
  reasons are in [`deny.toml`](../deny.toml).

## Connectors and MCP servers

- An MCP server is an ordinary program with the user's permissions. Hamnava
  cannot limit what it does.
- Another program could pose as Fusion or Anki on their local ports, because
  neither app can prove who it is. It would get what the model sends that app.
- Fusion runs scripts written by the model, and a script can do anything Fusion
  can. Each one needs approval. See [connectors](connectors.md).

## Known gaps

1. Saved conversations are plain files, not encrypted.
2. The action log can hold text the agent typed. It is inside the encrypted
   database but is not redacted.
3. Prompt injection can still lead the agent to propose a harmful action, or to
   take one that does not ask, such as a web search or writing a new file.
4. The installers are not signed with a Windows or Apple certificate.
