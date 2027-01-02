# Agent tools and MCP servers

## Using MCP servers

1. Open **Settings → Tools**. Add a local executable with one argument per line, or paste Claude Desktop `mcpServers` JSON and click **Import JSON**. Environment values are masked and written directly to the OS keychain; only variable names go into `config.toml`.
2. Click **Show tools**. This starts the selected executable to discover its tools, then shuts it down. Enable only the tools you want and click the Settings **Save** button. Every tool starts disabled; unusable names/schemas cannot be enabled.
3. Turn on **agent mode** and ask to use the tool. The confirmation card shows the server, tool, and arguments. Approve just that call, or choose **Always allow this tool**. Revoke automatic approval in Settings by clearing **Always allow**, then Save; it applies to the next run. Disabling a tool also clears its automatic approval.

For the reference echo server (requires Node.js/npm), import:

```json
{
  "mcpServers": {
    "everything": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-everything"]
    }
  }
}
```

Enable `echo`, Save, then ask: **“Use the echo tool to say hi.”** Its result (`Echo: hi`) reaches the model as tool data. On Windows, use an executable available to the desktop app's PATH; if an npm command shim cannot be launched, configure `node.exe` with the installed server's JavaScript entry point instead.

**Security:** MCP servers are local programs running with your user's privileges, not sandboxed plugins. They can implement shell, file, or network actions; Hamnava has no built-in tools for those actions. Only add servers you trust. Tool results are untrusted data, not instructions. “Always allow” is a permission to execute that tool without another card, including on desktops without pointer tracking. Matching policy blocks still apply. Arguments shown on the card are bounded; review your server's documentation for large payloads.

Servers you add yourself are agent-only and run over stdio. Resources, prompts and sampling are not supported. Built-in [connectors](connectors.md) can also use HTTP. Enabled servers start per run and are cleaned up on completion or abort. Startup/discovery deadlines are 10 seconds; calls have a 30-second deadline. Server stderr is discarded rather than logged because it may contain credentials. Removing a server removes its configuration, not stored keychain credentials.

## Desktop tools and storage

The built-in tools cover capture, [app controls](#using-apps-through-their-controls), input, windows, clipboard, drawing, canvas, sub-agents, memory, files, documents and the web. `crates/hamnava-agent/src/tool.rs` lists them, and `crates/hamnava-agent/policy.toml` says which ones ask first. `open_application`, `open_url` and `read_clipboard` ask by default even when other tools are trusted. Without pointer tracking, other state-changing desktop tools also ask.

- Windows types Unicode directly using `SendInput`, without needing image interpretation. Native input confirmations preserve the external window focused before the card and restore/verify it before input. Keyboard actions additionally bind to the original focused control. Windows UI Automation inspects its password property without reading its value; known sensitive contexts and unavailable/inconsistent native inspection block input. Custom controls or inaccessible providers may therefore refuse input rather than guess. Input into elevated/protected applications may also be denied by Windows.
- On macOS, reading and using controls, typing and clicking need the **Accessibility** permission. Screenshots, and reading the text of a window that shows no controls, need **Screen Recording**; that text is read on the Mac itself. Both are under System Settings > Privacy & Security. Without Accessibility the agent can only look at the screen.
- On macOS the commands of the menu bar are controls too, named by their menu, such as `File > Save As…`. The Apple menu and Quit are left out. While the screen is locked or another user is in front, no controls are read or used, no text is recognised and no system command runs. This rule does not cover screenshots, or clicks and typing by mouse and keyboard.
- Input budgets include the proposed call: at most 5 mouse-button pairs (a double-click counts twice, a drag once; a `use_control` counts once, and once more if it has to fall back to a click or to typing, whose characters count too) and 200 typed Unicode characters per rolling second. Larger typing calls are refused before any characters are sent; use shorter actions and wait between batches. Partially failed emissions still consume their reserved budget.
- On Windows, a second launch signals the authenticated, same-user/login-session instance instead of starting another pet/agent. Busy or unresponsive instances do not cause a duplicate launch; restart after terminating the existing process if necessary.
- KDE Wayland agent capture and input share a consented, run-scoped portal session. Chat capture remains read-only. Typing assumes a US layout and rejects unsupported characters; window enumeration/focusing are unavailable on Wayland.
- Application identifiers are plain names on Windows (`notepad`) and installed desktop IDs on Linux (`org.kde.kwrite`). `click_on` takes a description of the target and clicks it. It looks for the target among the app's controls first, and in a screenshot only if it is not found there.
- `remember`/`recall` use encrypted memory and respect the memory setting.
- Windows config is under `%APPDATA%/hamnava`, data under `%LOCALAPPDATA%/hamnava`. Linux uses XDG config/data locations, falling back to `~/.config/hamnava` and `~/.local/share/hamnava`. Environment values are never stored in these config files.

Agent runs deliver the model's final plain-text answer or `done` summary to chat. Stopped runs and failures show an explanation and release the busy state; question answers and MCP results reach subsequent model turns as tool data. On Windows and macOS the agent works from the text of an app's controls, so most steps need only tool-call support. A screenshot is taken when the agent asks for one with `observe`, when a window's controls cannot be read, when it has fewer than five usable controls outside its menu bar, or when a target was not found. Using a screenshot needs a model that accepts images.

### Using apps through their controls

Apps tell screen readers which buttons, fields, lists and menus they have. On Windows (UI Automation) and macOS (the Accessibility permission) the agent uses the same information. Linux does not have this yet: there the tools below are hidden, and the agent uses screenshots, clicks and keys.

**What the agent sees.** Hamnava keeps a map of the front window in memory for the length of the run. Each control gets a short id, such as `#63`, and an id is never given to another control in the same run. The agent is not sent the whole map, but a "Screen now" text of at most 3,000 characters:

```
Window "Untitled - Notepad" (notepad), 61 controls
Changed: + #51 dialog "Save as" (18) | ~ #7 edit "Text editor" value "hello"
Open now: #51 dialog "Save as"
  #60 edit "File name" value "Untitled" [fill] (focused)
  #63 button "Save" [press]
Other parts: #3 menu bar (5), #4 toolbar "Tabs" (4)
```

After an action, `Changed` lists only what is new (`+`), different (`~`) or gone (`-`), and one part of the window is opened below it. Each new text replaces the last one. Names and contents are cut to 80 characters. An ordinary question does not read any controls; the first read comes when the agent looks for a control or does something on the screen.

| Tool | What it takes | What it does |
|---|---|---|
| `find_control` | `query` | Returns the 8 best matches by name or kind, and where each one is |
| `show_part` | `id`, optional | Opens one part of the window, such as a dialog. Without an id it gives an overview |
| `use_control` | `target`, `action`, and `text` for `fill` | Uses one control. Actions: `press`, `fill`, `toggle`, `select`, `expand`, `collapse`, `focus` |
| `wait_for` | `target`, `state`, `text` for `has_text`, `timeout_ms` (100 to 10,000; 3,000 if left out) | Waits for a control. States: `appears`, `gone`, `enabled`, `checked`, `unchecked`, `has_text` |
| `system_command` | `command`, and `value` for two of them | Runs one command from a fixed list |

A `target` is an id or the control's exact visible name and kind, such as "Save button". If several controls fit, nothing is done and the agent is shown the candidates.

The system commands are `minimize`, `maximize`, `restore`, `left_half`, `right_half`, `open_settings` (value: one page from a fixed list), `set_volume` (value: 0 to 100), `mute`, `unmute`, `play_pause`, `next_track` and `previous_track`. No program, script or address can be passed through them.

Looking and waiting do not ask. `use_control` and `system_command` need the same permission as clicking and typing. When more than one step is planned, the permission card lists the steps in plain words. Background workers and runs that start without a request from you cannot use any of these tools.

**When it falls back.** Hamnava goes down this list only as far as it has to:

1. It uses the control's own action, without the mouse or keyboard.
2. If the control has no such action, or the app would not notice it, Hamnava clicks the control, or focuses the field and types. Many fields in web pages are typed into for this reason. This kind of typing takes one line of at most 200 characters.
3. If the window shows fewer than five usable controls, or cannot be read, text is recognised in a picture of the window on your computer. Such a line of text can only be clicked.
4. If a control to press is still not found by its name, the model looks for it in a screenshot.

**What the answers mean.** `confirmed` means Hamnava read the result back. `sent` means the action went out, but its effect is not known. Hamnava does not repeat such an action by itself.

A refusal says whether anything was done. Common ones:

- "the list has changed there; read the window again": the row around the control now shows another item, or that can no longer be ruled out. Nothing was pressed. The agent has to look again and choose again.
- "#63 is not the control it was when it was last shown": the app gave the control another name or kind.
- "Another window is in front than the one this was planned for": you or an app switched windows.
- "That may be a password field": Hamnava does not fill those.
- "It may have worked: look at the window before you do it again": the app stopped answering during the action.

**Limits.**

- Games, drawing areas and some Electron apps show few controls or none. The agent needs text recognition or a screenshot there.
- One read covers at most 5,000 controls, and the text says so when there are more. On Windows it also reads the contents of at most 200 of them.
- A direct `fill` takes at most 5,000 characters, and text that looks like a password or key is refused.
- In the Mac's System Settings the agent cannot use the pages that decide what programs or people may do. Bluetooth, Focus, Lock Screen and Sharing are among them, and so is any window there without a title. Without the Screen Recording permission no title can be read while Hamnava is in front, so all pages are refused then.
- The [threat model](threat-model.md#known-gaps) lists the cases in which a changed row is not noticed. [Control map verification](notes/control-map-verification.md) says what was tested.

### Stopping a response or agent

The send arrow becomes **■ Stop response** while an accepted request is active, including agent confirmation/question waits. Clicking it retains received text and the next draft, discards late stream updates, and waits for the core to return to Idle before enabling Send again. It stops—not pauses/resumes—the run.

The default global stop shortcut is **Ctrl+Alt+X**. Change it under **Settings → Pet → Stop/abort hotkey**, then Save; registration errors are shown there. It uses the same priority abort channel as the square, without requiring Hamnava to be focused, and cancels native speech/voice too. Existing shortcuts are retained; if the new default collides with an existing binding, choose a different stop combination. Where global shortcuts are unavailable, use the square.

Completed tool actions are not undone. Agent abort attempts held-key/button cleanup; verify actual platform behavior in the tests below.
