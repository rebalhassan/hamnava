# Live checks on a Mac

For a Claude Code session on a Mac, or a person with a terminal. You need to know nothing else about this work.

Hamnava is learning to read and use the controls of Mac apps. The code was written on a Windows PC, where it compiles for the Mac but cannot run. Your job is to run what is listed here and write down what happened. **Do not fix code, and do not guess an answer: "not run" is a good answer.**

Nothing here prints or stores names, values or window titles. Do not add any to this file either: this repository is public.

## Before you start

1. Xcode command line tools: `xcode-select -p`. If that fails, `xcode-select --install`.
2. Rust: `rustc --version`. If that fails, install it from <https://rustup.rs>.
3. Start from the branch `mac-live/probe`, and make the branch for the answers from it:

   ```bash
   git fetch origin
   git switch --no-track -c mac-live/answers origin/mac-live/probe
   ```

4. Two permissions for the **program the commands run in** (Terminal, iTerm, VS Code, or the Claude app), not for the probe itself: System Settings, Privacy & Security, **Accessibility**, and **Screen & System Audio Recording** (called Screen Recording before macOS 15). Only the person at the Mac can switch these on.
   - **First write down which of the two are off now.** They are switched off again at the end.
   - Then quit that program and open it again. This ends a Claude Code session that runs in it. To go on with the same session: in a terminal, go to the repository's folder and run `claude --continue`; in the Claude app, open the session from the list.
5. Check: `cargo run --locked --manifest-path tools/mac-spike/Cargo.toml -- controls 1`. Both answers must be `yes`. If not, go back to step 4.

## Part 1: the probe

`P` stands for `cargo run --locked --manifest-path tools/mac-spike/Cargo.toml -- controls`. Each question ends by itself. Run the commands from the repository's main folder.

For a Claude Code session: the person does not see the probe's instructions while a command runs. So **tell them first** what the table says, wait until they are ready, and only then start that command, in the background.

| Command | What the person does |
|---|---|
| `P 1 2 4 5 7 9` | Before: open TextEdit with a new empty document, a Finder window, System Settings, and Chrome with any web page. During (about three minutes): hands off. Small windows open and close by themselves. |
| `P 3` | **Before: save your work in Chrome and in the other app.** Within two minutes: quit Chrome with Cmd+Q and open it again with any web page. When that is reported, or after two minutes: the same with an Electron app, such as VS Code, Slack or Discord, but **not the one this session runs in**. If the app shows no page by itself within ten seconds, the probe sets its accessibility switch, which lasts until the app quits. Leave each app alone for 25 seconds after it opens. |
| `P 6` | First hands off for about 20 seconds. Then, with the Chrome page visible: right-click an empty part of the page and leave the menu open for 30 seconds. |
| `P 8` | Three things, in this order. 0 to 25 s: a password prompt opens; click **Cancel** and type nothing. 25 to 50 s: a question about controlling System Events may open; click **Don't Allow**. 50 to 110 s: lock the screen with Ctrl+Cmd+Q, wait five seconds, unlock. |

To do all nine in one go, a person can run `P` in their own terminal and follow the text on the screen (at most 13 minutes).

Two answers need care:

- Question 8: `no prompt was shown, not answered` means that macOS had an answer from before, and `nothing new was seen` that the probe could not see what was on the screen. Write them down like that, and say what you saw yourself.
- Question 9 counts only when the **ordinary** cover was NOT passed through. The probe says so in the line `the answer counts`. If that says no, the answer about the click-through cover means nothing.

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

## Part 3: live tests that use the controls

Only once the code for them is on the branch you were given; say "not there" otherwise. The command of Part 2 runs every test whose name starts with `live_ci_`: hands off while it runs. Quit System Settings first: a test that needs it stops when it is open already. The tests close the windows they open, and quit TextEdit and System Settings if they started them. When TextEdit opens files as tabs, its tests stop, and the tab `hamnava-live-...` stays for you to close. Run each of the others by its name, when the person has done what the table says:

```bash
cargo test --locked -p hamnava-platform-macos NAME -- --ignored --test-threads=1 --nocapture
```

Copy the counts and times that a test prints, also when it passes.

| Test | Before you run it | Expected |
|---|---|---|
| `live_ci_reads_textedit` | nothing; it opens a TextEdit window of its own | pass |
| `live_ci_reads_the_same_keys_twice` | nothing, as above | pass |
| `live_wakes_chrome` | save work, quit Chrome, open it again with any web page, and leave it in front | pass, the second read under 400 ms |
| `live_leaves_fields_of_a_page_to_typing` | Chrome in front, with this address in a new tab: `data:text/html,<input aria-label="plain test field"><div contenteditable role="textbox" aria-label="editable test part">text</div>` | pass; the page does not change |
| `live_ci_halves_and_restores_textedit` | nothing; its TextEdit window moves, and is minimized at the end | pass |
| `live_sets_the_volume_and_puts_it_back` | nothing; the volume changes for a moment | pass. "no volume control" is an answer too: say which sound output it is |
| `live_opens_each_settings_page` | quit System Settings; the person watches the Mac for 75 seconds. The test prints each page's name before it opens | every page is the one named; "apps" opens the Applications folder. Write down each one that is wrong |
| `live_ci_reads_a_settings_page` | quit System Settings | pass |
| `live_ci_fills_textedit` | nothing | pass |
| `live_ci_uses_every_kind_of_control` | nothing; it opens a small window of its own | pass |
| `live_ci_selecting_a_row_lets_go_of_the_other` | nothing; it opens a small window of its own | pass |
| `live_ci_an_app_notices_a_fill` | nothing; four small windows open, one after the other | pass, as on GitHub's Mac. If it fails, `APPS_NOTICE` in `controls/act.rs` has to become false. Write down its two lines "is noticed" |
| `live_ci_presses_a_button_in_a_row_only_while_the_row_is_the_same` | nothing; it opens a small window of its own | pass |
| `live_ci_opens_and_closes_a_triangle` | nothing; it opens a small window of its own | pass |
| `live_ci_refuses_a_password_field_and_a_disabled_button` | nothing; it opens a small window of its own | pass |
| `live_ci_menus_belong_to_an_open_sheet` | nothing; it opens a small window of its own and a sheet on it | pass |
| `live_ci_presses_a_closed_menu_entry` | macOS in English | pass |
| `live_ci_a_covered_point_does_not_take_the_click` | nothing; three windows open over each other | pass |
| `live_ci_a_window_without_a_focused_control_is_found_and_read` | nothing; it opens a small window of its own | pass, with its line "bare window" |
| `live_ci_chrome_is_found_before_it_is_woken` | nothing; Chrome opens with an empty profile of its own and closes again | pass, with its lines "Chrome before the first read" and "after it" |
| `live_ci_this_session_is_in_front` | nothing; the screen must not be locked | pass |
| `live_a_locked_screen_is_refused` | lock the screen with Ctrl+Cmd+Q within 10 s, wait 10 s, unlock it | pass; a fail means that macOS does not say so under the name we expect |
| `live_ci_a_press_that_opens_an_alert_is_sent_once` | nothing; a window and an alert open and close by themselves | pass |
| `live_ci_reads_text` | nothing; it opens a TextEdit window with two words | pass, with the number of lines and the time |

## Clean up

Do this at the end, also when the probe was stopped half-way. For a Claude Code session: tell the person each step, because they do not see what the probe prints.

1. Is a password prompt still open? Click **Cancel**. It can stay open after the probe has ended or was killed.
2. Quit the Electron app from question 3 and open it again. That switches its accessibility switch off.
3. Look at System Settings, Privacy & Security, **Automation**. After "Don't Allow", the program the commands run in has an entry **System Events** there, switched off. Leave it off, unless that program should control System Events; macOS will not ask again by itself.
4. Switch off the permissions that were off before the start (step 4 above): **Accessibility** and **Screen & System Audio Recording**. Do this last, after Part 2 and Part 3.
5. Close the apps that were opened only for this.
6. TextEdit lists the files of the tests, `hamnava-live-...`, under File, **Open Recent**. The files are gone. "Clear Menu" there removes them, and the person's own recent files with them, so ask first.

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
| `live_ci_reads_textedit` | not run |
| `live_ci_reads_the_same_keys_twice` | not run |
| `live_wakes_chrome` | not run |
| `live_leaves_fields_of_a_page_to_typing` | not run |
| `live_ci_halves_and_restores_textedit` | not run |
| `live_sets_the_volume_and_puts_it_back` | not run |
| `live_opens_each_settings_page` (pages that were wrong) | not run |
| `live_ci_reads_a_settings_page` | not run |
| `live_ci_fills_textedit` | not run |
| `live_ci_uses_every_kind_of_control` | not run |
| `live_ci_selecting_a_row_lets_go_of_the_other` | not run |
| `live_ci_an_app_notices_a_fill` | not run |
| `live_ci_presses_a_button_in_a_row_only_while_the_row_is_the_same` | not run |
| `live_ci_opens_and_closes_a_triangle` | not run |
| `live_ci_refuses_a_password_field_and_a_disabled_button` | not run |
| `live_ci_menus_belong_to_an_open_sheet` | not run |
| `live_ci_presses_a_closed_menu_entry` | not run |
| `live_ci_a_covered_point_does_not_take_the_click` | not run |
| `live_ci_a_window_without_a_focused_control_is_found_and_read` | not run |
| `live_ci_chrome_is_found_before_it_is_woken` | not run |
| `live_ci_this_session_is_in_front` | not run |
| `live_a_locked_screen_is_refused` | not run |
| `live_ci_a_press_that_opens_an_alert_is_sent_once` | not run |
| `live_ci_reads_text` | not run |
| Anything unexpected | |

## Report back

Commit only this file, without any "Co-Authored-By" or other AI line in the message, and push it to the branch `mac-live/answers`. Never push to `main`, and do not open or merge a pull request.

```bash
git add docs/notes/mac-live-checks.md
git commit -m "docs(macos): record live check answers"
git push -u origin mac-live/answers
```
