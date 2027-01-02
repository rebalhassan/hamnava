# Privacy policy

Last updated: 2 January 2027

Hamnava is made by one person, Rebal Hassan. Questions and requests:
[rebalhassan007@gmail.com](mailto:rebalhassan007@gmail.com).

## The short version

- You can use Hamnava without an account.
- If you sign in for starter credits, I store your email and how much credit you
  have used. I do not store your prompts, screenshots, recordings or answers.
- I don't sell your data or use it for ads or marketing emails.

## What stays on your computer

Your settings, memories, saved conversations and API keys. Memories are
encrypted and keys are in your system's keychain. Saved conversations are
ordinary files and are not encrypted. A log of the agent's actions is kept in the
same encrypted database as your memories. It includes text the agent typed or
filled in, and names of buttons and fields it looked for or used by name. Your
voice is turned into text on your computer; the recording is not sent anywhere.

## If you sign in for starter credits

I store:

- **your email address**, to send you a sign-in code and to give each person
  starter credits only once
- **your balance and usage**: the time, size and cost of each request, not what
  was in it
- **sign-in records**, such as when you signed in

While starter credits are on, your prompts, screenshots, text from app windows,
recalled memories, answers and web searches pass through Hamnava's server on
their way to the services below. The server does not save them.

## Who else gets data

| Service | What it gets | When |
|---|---|---|
| Your model provider, such as Anthropic | Prompts, screenshots, text from app windows, recalled memories | You ask something or the agent works for you. Not with a model on your own computer. |
| ElevenLabs | The text of spoken answers | Hamnava speaks |
| Tavily | Web searches | Hamnava searches the web |
| Supabase | Your account data; it hosts the server and database | You sign in or use starter credits |
| Cloudflare Turnstile | Your IP address and browser details, to block bots | You open the sign-in form |
| Hugging Face and GitHub | Your IP address; they host the voice models | A voice model downloads, which starts by itself on first launch |
| PostHog | Anonymous usage and error reports | Release builds, unless you turn it off |

On Windows and macOS, when the agent works in an app, it sends the names and
contents of buttons, fields and other controls in the front window to your model
provider as text. It often does this instead of sending a screenshot. Fields that
the app marks as password fields are not read.

Websites Hamnava opens, and any connectors or MCP servers you add, get what is
sent to them. Each service has its own privacy policy and may keep data for its
own period. These services may process data outside your country, including in
the United States. Like any online service, they can see your IP address.

## Usage and error reports

Reports carry a random id, the app version, your system details, and what kind
of thing worked or failed. They never include your text, screen, files or email.
They are on by default. Turn them off under **Settings → Privacy**.
[The full list](docs/telemetry.md) is public.

## How long I keep it, and deleting it

Account data is kept until you ask me to delete it. Email me from the address
you signed in with and I will delete your account and usage records within 30
days. If you want, I will also remove your email from the list that stops
people claiming credits twice; otherwise it stays there. Backups may take a
little longer to clear.

You can also ask for a copy of your data or a correction. Depending on where you
live, you may have other rights, including complaining to your local data
protection authority.

You can delete what is on your computer yourself, under **Settings → Memory**
and **Settings → Conversations**.

## Why I'm allowed to use it

Account and usage data is needed to provide the credits you asked for. Stopping
abuse and fixing errors are legitimate interests in keeping Hamnava working.

## Changes

Changes are made in this file, and its history on GitHub shows every one.
