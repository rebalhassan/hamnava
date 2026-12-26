<p align="center">
  <img src="apps/hamnava-desktop/public/pet/states.png" alt="Hamnava's pet: idle, listening, thinking, working and speaking" width="720">
</p>

<h1 align="center">Hamnava</h1>

<p align="center"><em>ہمنوا, "hum-na-vaa": Urdu for a companion who sings along with you.</em></p>

<p align="center">
  A small desktop pet that sees your screen, answers out loud, draws on what you're looking at, and can do the task for you.
</p>

<p align="center">
  <a href="https://github.com/rebalhassan/hamnava/releases/latest">Download for Windows</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

Hold a key, ask "where do I change the export format?", and let go. Hamnava looks at your screen and circles the button. Ask how a jet engine works and it builds a 3D model you can turn around. Ask it to do something and it uses your mouse and keyboard, checking with you before the steps that matter.

You choose the model: local through Ollama, or a cloud provider with your own API key.

> [!NOTE]
> Hamnava is early software (0.2). It works best on Windows. Expect rough edges, and watch it while it drives.

## What it does

- **Answers about your screen.** Hold the talk key, circle something if you like, and speak. The answer can be drawn right on top of the app you're in.
- **Draws explanations.** A canvas for 2D diagrams and 3D scenes, built part by part while you watch.
- **Does tasks.** Clicks, types, opens apps, reads and writes files in folders you allow, and searches the web. It can hand work to up to four background agents.
- **Types what you say.** Dictation into any text field, transcribed on your machine (Windows).
- **Remembers.** Facts go into an encrypted database on your computer that you can read, edit and wipe.
- **Connects to tools.** Add any local [MCP server](docs/agent-and-mcp.md). Connectors for Notion, Fusion and Anki are [still being tested](docs/connectors-verification.md).

## Get started

1. Download the installer from the [latest release](https://github.com/rebalhassan/hamnava/releases/latest) and open it. It isn't code signed yet, so Windows may warn you: choose **More info**, then **Run anyway**.
2. Open **Settings → Model** and pick a provider.
3. Hold **Alt+C**, ask something, and let go.

| | Windows | macOS | Linux |
|---|---|---|---|
| Talk about your screen (hold) | `Alt+C` | `Option+C` | `Super+Shift+S` |
| Open chat | `Alt+A` | `Option+Space` | `Super+Space` |
| Take back control | `Ctrl+Alt+X` | `Ctrl+Option+X` | `Ctrl+Alt+X` |
| Dictate (hold, once enabled) | `Ctrl+Alt+D` | not available | not available |

You can change these in Settings.

### Models

| Provider | You need |
|---|---|
| Ollama | A local model. Pick one that accepts images for screen questions. |
| Anthropic | An API key |
| OpenAI-compatible | An API key and base URL |
| Custom API | Gemini and Z.ai presets, or [describe your own endpoint](docs/custom-api.md) |

Agent mode needs a model that supports tool calls. Spoken replies use ElevenLabs with your own key, and are optional.

## Platforms

| Platform | State |
|---|---|
| Windows 10 and 11 | Main platform. Installers and automatic updates. |
| macOS 13+, Apple silicon | Works when built from source. No download yet. |
| Linux, KDE and GNOME on Wayland | Works when built from source. GNOME uses a [bundled extension](docs/notes/gnome-wayland.md). |
| Linux, X11 | Not supported yet. |

## Safety and privacy

Hamnava can act on your computer, so here is what stands between a model and your mouse.

- **A policy decides, not the model.** Every action is checked against [a fixed set of rules](crates/hamnava-agent/policy.toml). Clicking, typing, opening apps, and editing, moving or deleting files ask first by default. Looking, reading, and writing new files in allowed folders do not.
- **Some things are always refused**, such as typing into a password prompt or a system permission window.
- **You can stop it at any time** with the take-back-control key. On platforms where Hamnava can follow the pointer, moving the mouse pauses it.
- **No shell.** The agent has no tool for running commands. MCP servers you add are ordinary programs with your permissions, so add only ones you trust.
- **Speech is transcribed locally.** Recordings and screenshots are held in memory and not written to disk.
- **Keys live in your system keychain**, never in the config file.

What leaves your computer: your prompt, any screenshot and any recalled memories go to the provider you picked. With Ollama they stay on your machine. Reply text goes to ElevenLabs if you turn on spoken replies. Web searches and pages go to the sites involved.

Release builds send anonymous usage and error reports, never your text. Turn them off under **Settings → Privacy**. Builds you make yourself send nothing unless you set a key. [Everything that is sent](docs/telemetry.md) is listed.

Read [the threat model](docs/threat-model.md) for the details, and [SECURITY.md](SECURITY.md) to report a problem.

## Build from source

You need:

- Rust (stable) and Node.js 22
- [Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/) for your system
- CMake, a C++ compiler and libclang, for the speech models
- **Windows:** a native Perl such as Strawberry Perl, and ONNX Runtime. [The audio guide](crates/hamnava-audio/README.md#windows-onnx-runtime-selection) explains `ORT_LIB_LOCATION`.
- **Linux:** the packages listed in [ci.yml](.github/workflows/ci.yml)

```sh
git clone https://github.com/rebalhassan/hamnava.git
cd hamnava/apps/hamnava-desktop
npm ci
npm run tauri -- dev
```

The first build compiles the speech engines and takes a while.

## How it's put together

A Rust workspace does the work. The React windows only show it: they have no network access.

| Path | What's there |
|---|---|
| `apps/hamnava-desktop` | The Tauri app: windows, pet, settings, canvas |
| `crates/hamnava-core` | The session: turns, configuration, connectors, sub-agents |
| `crates/hamnava-agent` | Agent loop, tools, policy and action ledger |
| `crates/hamnava-llm` | Model providers |
| `crates/hamnava-audio` | Speech to text, voice output, dictation |
| `crates/hamnava-vision` | Screen capture, in memory |
| `crates/hamnava-memory` | Encrypted memory |
| `crates/hamnava-tools` | Files, documents and web, limited to allowed folders |
| `crates/hamnava-mcp` | MCP client |
| `crates/hamnava-platform*` | Windows, macOS, Wayland and X11 |
| `supabase` | The optional starter-credits server |

More: [agent tools and MCP](docs/agent-and-mcp.md) · [custom APIs](docs/custom-api.md) · [architecture decisions](docs/adr) · [releasing](docs/releasing.md)

## Contributing

Bug reports and pull requests are welcome. Linux, macOS and unusual display setups need testing most. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

[Apache License 2.0](LICENSE). Third-party code in this repository keeps its own licence, listed in [NOTICE](NOTICE). Speech models are downloaded separately under their own terms.
