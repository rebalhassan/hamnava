# Checks before a release

```sh
cargo build -p hamnava-mcp --features test-server --bin fake-mcp-server
cargo test -p hamnava-agent -p hamnava-core -p hamnava-memory -p hamnava-mcp \
  -p hamnava-platform -p hamnava-platform-windows -p hamnava-secrets -p hamnava-llm \
  --all-features
cargo test -p hamnava-platform-wayland --no-default-features
cargo fmt --all -- --check
```

The MCP tests launch real fixture subprocesses, exercising confirmation, persistent automatic approval, denial, timeouts, malformed responses, and abort cleanup. They do not replace live desktop validation. Before release, run these checks on Windows and KDE Wayland:

- Windows: “Open Notepad and type hello wörld”; approve both actions and verify the text lands in Notepad. Repeat with a normal browser text input, then a password input containing no real credentials; the password action must be blocked. Verify unavailable inspection refuses input, switching fields during approval does not redirect typing, and global Stop still cleans up held input.
- Windows single instance: launch twice (including simultaneous launches), verify only one pet/process and that the second launch shows the existing pet. Close and relaunch, then terminate the primary in Task Manager and relaunch. Native automated coverage: `cargo test -p hamnava-ipc`; it includes real named-pipe clients and an independent child-process crash test.
- KDE Wayland: open KWrite and type ASCII text; verify portal consent, matching capture/input monitor, and key/button release after abort.
- Ask a question with `ask_user`; answer it and verify the next model turn uses the answer.
- Stop a streaming response with ■; verify partial text and the next draft remain, late tokens do not appear, and another prompt can be sent after Idle. Stop a waiting agent with Ctrl+Alt+X while Notepad/KWrite has focus; verify its card clears and held input is released. Rebind the stop shortcut in Settings, then verify the new combination and registration feedback.
- With reference `echo` enabled: approve a call, then use Always allow and verify the next call skips confirmation. Revoke it in Settings and verify the next run asks again.
