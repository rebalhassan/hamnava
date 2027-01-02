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
- Clicking, typing, using an app's controls, opening apps and links, reading the clipboard, and editing,
  moving or deleting files ask first by default. A user can choose to always
  allow some of these.
- A web address opens without asking only if the user wrote it in the current
  request or a search returned it. A link on a page, or an address in a file, an
  earlier reply, a worker's orders or its report, asks first.
- Typing into a password prompt or a system permission window is refused, and so
  is using any control there. The value of a password field is never read.
- The controls of common password managers, Keychain Access and the privacy pages
  of the Mac's System Settings are not read or used, and nothing is clicked or
  typed while one of them is in front. A screenshot can still show such a window, or a password or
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
- Clicks and typing are rate limited. Using a control counts as a click.
- Actions are recorded in a hash-chained log, so later edits to it show.

### The agent uses the wrong control

On Windows and macOS the agent can read and use an app's controls: buttons,
fields, lists and menus. [How it works](agent-and-mcp.md#using-apps-through-their-controls).

- **Another item in the same row.** Lists reuse their rows, so the same "Delete"
  can suddenly belong to another item. Hamnava remembers what the row showed and
  compares it right before the action. If the row changed or cannot be read,
  nothing is pressed.
- **A control that changes after it was shown or approved.** An id only works
  while the control has the kind and name the agent, or the user on the card,
  was shown. An id is never given to another control in the same run. If two
  controls fit a name, neither is used.
- **Another window.** An action goes only to the window it was planned for, or to one the
  same program opened since, such as a dialog. That window must still be in front
  right before the action. Before it clicks a control, Hamnava asks the system
  which program would get the click. If that is another program, or the answer is
  unclear, it does not click.
- **Password fields.** Their contents are not read, and they are not filled. A
  text field that does not say whether it is one counts as one. Text that looks
  like a password or key is not filled into any field.
- **System prompts and Hamnava itself.** Lock, sign-in and permission windows are
  neither read nor used. Neither are the controls in Hamnava's own windows.
- **The user takes the mouse.** Where Hamnava can follow the pointer, it looks for
  this during an action too and stops before the next step. An action that was
  already sent is not undone.
- **No answer from the app.** The result is reported as unknown or only "sent",
  and the action is not repeated automatically.
- **Hostile pages and apps.** A page can have very many controls, or controls
  nested very deeply. One read stops at 5,000 controls and has a time limit, and
  the model gets at most 3,000 characters at a time.
- **Names that give orders.** Names and contents of controls are written by other
  programs. Each is cut to one line of 80 characters, and the whole text is marked
  as data in the prompt. This lowers the risk; it does not remove it.
- System commands come from a fixed list. None of them runs a program or script.

### Background workers

- By default at most four run at once, for up to 15 minutes each.
- They can use files, the web, memory lookups and MCP tools. They cannot see
  the screen or use the mouse, keyboard, clipboard or app controls.
- Their actions go through the same policy, and an approval names the worker.

### Model output runs code

- Windows load only bundled code under a content security policy.
- Canvas code from the model runs in a sandbox with no network and no access to
  the app.

### Data leaks from the computer

- Memory is an encrypted SQLCipher database. Its key is in the system keychain.
- API keys and sign-ins are kept in the system keychain.
- The names and contents of controls in the front window go to the chosen model as
  text while the agent works in an app. The map itself stays in memory and ends
  with the run.
- When a window's controls cannot be read, its text is recognised on the
  computer. The recognised text goes to the model.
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
2. The action log holds what the agent asked for: text it typed or filled in, and
   names of controls it searched for or used by name. It is inside the encrypted
   database but is not redacted.
3. Prompt injection can still lead the agent to propose a harmful action, or to
   take one that does not ask, such as a web search or writing a new file.
4. The installers are not signed with a Windows or Apple certificate.
5. Some changed rows are not noticed, so a control can act on another item:
   - The next row moves to exactly the same place and differs only in digits, such
     as "Order, no. 18" where "Order, no. 17" was.
   - A table has one column of text, and a row is replaced in place. That looks the
     same as typing. The agent is shown the new text, but the ids stay.
   - Chromium treats a table as layout and reports no rows. Its buttons then get no
     row check.
   - On macOS, an entry has more than 16 rows around it, one inside the other. Those
     further out are not checked.
6. Some controls never tell their state. Hamnava can use them but cannot confirm
   the result, and the agent may misjudge it.
7. Hamnava relies on apps to mark their password fields. A field that an app
   reports as an ordinary one is read like any other.
8. The rules for permission prompts and password managers look at the window in
   front. If one is visible without being in front, a click by position, or on a
   target found in a screenshot, can still land on it.
