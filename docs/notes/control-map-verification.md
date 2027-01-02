# Control map verification

What was tested before the agent could use apps through their own controls, and what was not. [How it works](../agent-and-mcp.md#using-apps-through-their-controls).

## Windows

Run on 2 January 2027 on a real Windows 11 desktop. 11 of the 12 tests listed below were run, and all 11 passed. `live_reads_notepad` was not run. The others used small test windows, a Windows Forms table and Chrome.

| Measured | Result |
|---|---|
| Chrome window with 283 controls, first read | 748 ms |
| The same window, later reads | 153 to 170 ms |
| Press in a list row, with the check of the row | 19 to 54 ms |

## macOS

Run on 1 January 2027 on GitHub's macOS runner, at commit `6906cc7`, before that code was merged with the rest. 171 unit tests, 15 doc tests and 17 live tests passed. The live tests used TextEdit, System Settings and small test windows.

## Not checked yet

- The whole agent doing a task on a real desktop, on either system
- Browsers and Electron apps on macOS
- The merged macOS code in a live run

## Running the live tests

Live tests are marked `#[ignore]`, so an ordinary `cargo test` skips them. The text in `#[ignore = "..."]` says what each one needs. Run one at a time:

```bash
cargo test --locked -p hamnava-platform-windows NAME -- --ignored --test-threads=1 --nocapture
```

Some tests take the keyboard focus or read the window in front. Save your work first, and do not use the computer while they run.

| Windows test | What it needs |
|---|---|
| `live_fills_and_uses_its_own_window` | Nothing; opens a small window without the focus |
| `live_an_app_hears_of_every_action` | The same |
| `live_a_recycled_row_is_refused` | The same |
| `live_a_grid_row_that_shows_another_value_is_refused` | The same |
| `live_a_covered_point_does_not_take_the_click` | Nothing; opens two small windows without the focus |
| `live_window_commands_are_confirmed` | Nothing; opens a window and moves only that one |
| `live_focus_goes_to_a_control` | Nobody using the PC; **takes the focus** |
| `live_a_page_hears_of_every_fill` | Opens a browser window, which **may take the focus** |
| `live_reads_notepad`, `live_wakes_chrome` | Notepad and Chrome open |
| `live_reads_text` | A window with text in front |
| `live_volume_reads_back` | A sound device; sets the volume to the value it already has |

For macOS, follow [the guide for live checks on a Mac](mac-live-checks.md). It lists the permissions and what each test needs.
