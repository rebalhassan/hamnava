# Security policy

Hamnava can see the screen, type, click and edit files, so security reports
are taken seriously.

## Report a vulnerability

Please do not open a public issue. Use GitHub's private reporting instead:
[report a vulnerability](https://github.com/rebalhassan/hamnava/security/advisories/new).
If that doesn't work for you, email
[rebalhassan007@gmail.com](mailto:rebalhassan007@gmail.com).

Include:

- the affected part (a crate, or `apps/hamnava-desktop`)
- your operating system and Hamnava version
- steps to reproduce, and what an attacker could do with it

I reply to every report as soon as I can, usually somewhere between 4 hours and
a week. I can't pay a bounty, because I'm broke, but I'm happy to credit you in
the release notes. Fixes go into the latest release; older versions are not
patched.

Please test only on your own computer and account, not on the starter-credits
server or other people's data.

## Scope

[The threat model](docs/threat-model.md) lists the threats Hamnava is designed
against and the gaps we know about. Reports we most want to see:

- an action that runs without the approval the policy requires
- text on a screen, web page or tool result that steers the agent past the policy
- an API key, screenshot, recording or memory leaving the machine unexpectedly
- file access outside the folders the user allowed
- canvas code that reaches the network or the app
