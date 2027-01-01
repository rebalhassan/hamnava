# Live checks on a Mac

For a Claude Code session on a Mac, or a person with a terminal. You need to know nothing else about this work.

Hamnava is learning to read and use the controls of Mac apps. The code was written on a Windows PC, where it compiles for the Mac but cannot run. Your job is to run what is listed here and write down what happened. **Do not fix code, and do not guess an answer: "not run" is a good answer.**

Nothing here prints or stores names, values or window titles. Do not add any to this file either: this repository is public.

## Before you start

1. Xcode command line tools: `xcode-select -p`. If that fails, `xcode-select --install`.
2. Rust: `rustc --version`. If that fails, install it from <https://rustup.rs>.
3. Two permissions for the **program the commands run in** (Terminal, iTerm, VS Code, or the Claude app), not for the probe itself: System Settings, Privacy & Security, **Accessibility**, and **Screen & System Audio Recording** (called Screen Recording before macOS 15). Only the person at the Mac can switch these on. Quit that program and open it again afterwards.
4. Be on the branch this file is on, and make the branch for the answers from it: `git switch -c mac-live/answers`.
5. Check: `cargo run --locked --manifest-path tools/mac-spike/Cargo.toml -- controls 1`. Both answers must be `yes`. If not, go back to step 3.

## Part 1: the probe

`P` stands for `cargo run --locked --manifest-path tools/mac-spike/Cargo.toml -- controls`. Each question ends by itself. Run the commands from the repository's main folder.

For a Claude Code session: the person does not see the probe's instructions while a command runs. So **tell them first** what the table says, wait until they are ready, and only then start that command, in the background.

| Command | What the person does |
|---|---|
| `P 1 2 4 5 7 9` | Before: open TextEdit with a new empty document, a Finder window, System Settings, and Chrome with any web page. During (about three minutes): hands off. Small windows open and close by themselves. |
| `P 3` | Within two minutes: quit Chrome with Cmd+Q and open it again with any web page. When that is reported, or after two minutes: the same with an Electron app, such as VS Code, Slack or Discord, but **not the one this session runs in**. If the app shows no page by itself, the probe sets its accessibility switch, which lasts until the app quits. |
| `P 6` | First hands off for about 20 seconds. Then, with the Chrome page visible: right-click an empty part of the page and leave the menu open for 30 seconds. |
| `P 8` | Three things, in this order. 0 to 25 s: a password prompt opens; click **Cancel** and type nothing. 25 to 50 s: a question about controlling System Events may open; click **Don't Allow**. 50 to 110 s: lock the screen with Ctrl+Cmd+Q, wait five seconds, unlock. |

To do all nine in one go, a person can run `P` in their own terminal and follow the text on the screen (at most 12 minutes).

### What each answer decides

| Question | Decides |
|---|---|
| 1. Permissions | Whether anything below means something. On GitHub's Mac: whether live tests can run there |
| 2. Time to read a window | Time limits and how many controls one read may take. The goal is 331 controls in 400 ms |
| 3. Page after a fresh start | How long Hamnava waits for a browser page, and whether Electron apps need the accessibility switch |
| 4. Same hash on two reads | Whether a control can be recognised by its hash, or only by its place and name |
| 5. Save panel | How the panel gets a window id, and whether its controls count as the app's |
| 6. Open menus | Where the read looks for a menu that is open |
| 7. Press that opens an alert | Which return codes mean "sent", so that nothing is pressed twice |
| 8. System prompts | Which programs Hamnava must never read or press in |
| 9. Click-through window | How Hamnava finds out where a click would go while its own overlay is on the screen |

## Part 2: live tests

```bash
cargo test --locked -p hamnava-platform-macos live_ci_ -- --ignored --test-threads=1 --nocapture
```

| Test | Before you run it | Expected |
|---|---|---|
| `live_ci_both_permissions_are_granted` | Both permissions, as above | pass |

More tests come here as the code is written.

## Answers

Replace "not run". Copy the `answer N:` lines as they are; put long ones under the table.

- macOS version, Mac model and chip:
- Commit tested (`git rev-parse --short HEAD`):
- Date:

| Question or test | Answer |
|---|---|
| 1 | not run |
| 2 | not run |
| 3, Chrome | not run |
| 3, Electron (say which app) | not run |
| 4 | not run |
| 5 | not run |
| 6 | not run |
| 7 | not run |
| 8 | not run |
| 9 | not run |
| `live_ci_both_permissions_are_granted` | not run |
| Anything unexpected | |

## Report back

Commit only this file, without any "Co-Authored-By" or other AI line in the message, and push it to the branch `mac-live/answers`. Never push to `main`, and do not open or merge a pull request.

```bash
git add docs/notes/mac-live-checks.md
git commit -m "docs(macos): record live check answers"
git push -u origin mac-live/answers
```
