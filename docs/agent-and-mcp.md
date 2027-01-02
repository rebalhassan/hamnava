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

The built-in tools cover capture, input, windows, clipboard, drawing, canvas, sub-agents, memory, files, documents and the web. `crates/hamnava-agent/src/tool.rs` lists them, and `crates/hamnava-agent/policy.toml` says which ones ask first. `open_application`, `open_url` and `read_clipboard` ask by default even when other tools are trusted. Without pointer tracking, other state-changing desktop tools also ask.

- Windows types Unicode directly using `SendInput`, without needing image interpretation. Native input confirmations preserve the external window focused before the card and restore/verify it before input. Keyboard actions additionally bind to the original focused control. Windows UI Automation inspects its password property without reading its value; known sensitive contexts and unavailable/inconsistent native inspection block input. Custom controls or inaccessible providers may therefore refuse input rather than guess. Input into elevated/protected applications may also be denied by Windows.
- On Windows and macOS the agent reads the controls of the window in front, such as buttons, fields and menus, and uses them directly, without the mouse. The policy and the cards are the same as for clicks. A screenshot is taken only when the controls say too little. Linux still uses names and screenshots.
- On macOS, reading and using controls, typing and clicking need the **Accessibility** permission. Screenshots, and reading the text of a window that shows no controls, need **Screen Recording**; that text is read on the Mac itself. Both are under System Settings > Privacy & Security. Without Accessibility the agent can only look at the screen.
- On macOS the commands of the menu bar are controls too, named by their menu, such as `File > Save As…`. The Apple menu and Quit are left out. While the screen is locked or another user is in front, no controls are read or used, no text is recognised and no system command runs. This rule does not cover screenshots, or clicks and typing by mouse and keyboard.
- Input budgets include the proposed call: at most 5 mouse-button pairs (a double-click counts twice; a drag counts once) and 200 typed Unicode characters per rolling second. Larger typing calls are refused before any characters are sent; use shorter actions and wait between batches. Partially failed emissions still consume their reserved budget.
- On Windows, a second launch signals the authenticated, same-user/login-session instance instead of starting another pet/agent. Busy or unresponsive instances do not cause a duplicate launch; restart after terminating the existing process if necessary.
- KDE Wayland agent capture and input share a consented, run-scoped portal session. Chat capture remains read-only. Typing assumes a US layout and rejects unsupported characters; window enumeration/focusing are unavailable on Wayland.
- Application identifiers are plain names on Windows (`notepad`) and installed desktop IDs on Linux (`org.kde.kwrite`). `find_on_screen` returns normalized coordinates on the captured monitor, not an automatic click.
- `remember`/`recall` use encrypted memory and respect the memory setting.
- Windows config is under `%APPDATA%/hamnava`, data under `%LOCALAPPDATA%/hamnava`. Linux uses XDG config/data locations, falling back to `~/.config/hamnava` and `~/.local/share/hamnava`. Environment values are never stored in these config files.

Agent runs deliver the model's final plain-text answer or `done` summary to chat. Stopped runs and failures show an explanation and release the busy state; question answers and MCP results reach subsequent model turns as tool data. Screenshots are requested through `observe`/`find_on_screen`; visual interpretation requires an image-capable model, while direct keyboard tools only require tool-call support and a focused target.

### Stopping a response or agent

The send arrow becomes **■ Stop response** while an accepted request is active, including agent confirmation/question waits. Clicking it retains received text and the next draft, discards late stream updates, and waits for the core to return to Idle before enabling Send again. It stops—not pauses/resumes—the run.

The default global stop shortcut is **Ctrl+Alt+X**. Change it under **Settings → Pet → Stop/abort hotkey**, then Save; registration errors are shown there. It uses the same priority abort channel as the square, without requiring Hamnava to be focused, and cancels native speech/voice too. Existing shortcuts are retained; if the new default collides with an existing binding, choose a different stop combination. Where global shortcuts are unavailable, use the square.

Completed tool actions are not undone. Agent abort attempts held-key/button cleanup; verify actual platform behavior in the tests below.
