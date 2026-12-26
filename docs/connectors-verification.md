# Connector live checks

A connector ships only after its row here has passed against the real app.
**None has passed yet.** Until then, treat all three as unreleased.

Use throwaway content. Record the app version, OS, date and result.

| App | Must pass | Result |
|---|---|---|
| Notion | Connect, search, read, create a page; have a background worker search; restart Hamnava and search again; revoke access in Notion and see "Sign in again", both at once and after more than an hour | **Not passed.** See below |
| Fusion | Steps shown when closed; connect; read the open design; create a 10 mm cube after approval; reject once and confirm nothing changed | **Not run.** Fusion is not installed on the development machine |
| Anki | Steps shown without the add-on; connect; list decks; add one card after approval | **Not run.** Anki is not installed on the development machine |

## Notion, 2026-12-22, Windows 11

Checked against `https://mcp.notion.com/mcp`:

- Without a sign-in, the service answers that one is needed.
- It accepts Hamnava's registration with a `http://127.0.0.1:<port>/callback`
  return address and serves the approval page.

On 2026-12-23 the project owner approved access with the probe:

- Signing in works. The saved sign-in is 781 characters; Windows allows 2,560
  bytes per keychain entry.
- Notion offers 66 tools. Of the 12 listed here, 11 names were right.
  `notion-list-recent-pages` is really `notion-list-pages`.
  `notion-get-async-task` was added, because Notion may create or edit pages in
  the background.
- `notion-update-data-source` can move a database to the trash. It always asks,
  and its label says so.
- The 13 listed tools carry about 66,000 characters of descriptions, so a
  run loads them only when it first needs Notion.

## Still to confirm

- **Tool names.** Notion's are confirmed. Fusion's come from a
  third-party write-up and Anki's from the add-on's README.
- **`fusion_mcp_read`.** If it can change anything, make it `AlwaysAsk`.
- **Time added to a run by Notion.** Measure ten starts with and without it. If
  the median grows by more than 1 second, save its tool list between runs.

## Accepted exceptions

- **Anki.** The AnkiMCP add-on had 119 stars and 7 contributors when chosen,
  below the 500-star guide. The project owner chose to include it. It runs
  locally, is installed by the user from AnkiWeb, and the page says it is not
  made by Anki.
