# Connectors

A connector lets a user connect an app with one button. Each one is an entry in
`crates/hamnava-core/src/connectors/catalogue.rs`. There is no open directory:
adding an app is a reviewed code change.

## Before adding one

All of these must hold.

1. **Who runs it.** The app's own maker, or a community project with a public
   repository, at least 500 stars, several contributors, a release in the last
   six months and a licence. The project owner may accept an exception; write it
   in the verification file with the reason.
2. **No downloads.** Hamnava never installs or runs a connector's code. It
   connects to an online service, or to something the user already installed.
3. **Fixed address.** `https://` for online services, `http://127.0.0.1:<port>`
   for local apps. Redirects are refused.
4. **Sign-in in the browser.** Hamnava never asks for a password or an API key.
5. **Read every tool.** List only tools you understand. Anything not listed is
   hidden from the model, including tools added later.

## Choosing permissions

| Level | Use it for |
|---|---|
| `Read` | Looks something up and changes nothing |
| `Ask` | Adds something new that is easy to remove |
| `AlwaysAsk` | Changes or sends something that exists, or runs code |

Leave tools that delete out of the list. If you are unsure whether a tool can
change anything, choose `AlwaysAsk`. Labels complete "Hamnava wants to …".

Set `workers` to false for an app that acts on what is open on the screen.

## What the model sees

An app's tool descriptions can be long: Notion's 13 tools carry about 66,000
characters. So a run starts with one line per app, `mcp__<App>__open_app`,
built from the labels in the catalogue. The first call to the app loads its
real tools for the rest of that run and changes nothing in the app. A call that
guesses a tool name before then only opens the app; it is not run.

If the tools would fill more than half of the model's context window, the app
stays closed and the assistant is told to say so.

## Steps

1. List the real tools: `cargo run -p hamnava-mcp --example probe -- [--sign-in] <address>`.
   It calls none of them.
2. Add the entry. An online app also needs its own `SecretKey`.
3. Add its text to `connectorGuides.ts` in the desktop app.
4. Pass its live checks and record them in `docs/connectors-verification.md`.

A connector whose live checks have not passed does not ship: remove it from the
catalogue before a release.
