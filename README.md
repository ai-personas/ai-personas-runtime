# AI Personas

Open-source desktop studio and runtime for continuing AI personas that collaborate on shared work, stream live thoughts and real-time visual file changes, and deliver verifiable local artifacts.

## Quick Start

Start with one command on Linux or macOS:

```sh
git clone https://github.com/ai-personas/ai-personas-runtime.git && cd ai-personas-runtime && ./personas
```

Already cloned? Just run:

```sh
./personas
```

In a graphical session, `./personas` builds **Persona Studio** if needed and opens it. Without a display it opens the terminal UI instead. For first-time Codex sign-in, use **New workspace → Model connection → Codex** in the desktop app.

### Requirements

- **OS**: Linux or macOS
- **Rust 1.88+**: install via [rustup.rs](https://rustup.rs) (`curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`)
- **Model provider**: OpenAI / Codex, Anthropic, or a compatible API (configured inside Studio on launch)

<details>
<summary>Linux build dependencies (Ubuntu / Debian)</summary>

```sh
sudo apt-get update && sudo apt-get install -y build-essential pkg-config libgtk-3-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```

</details>

## First Steps

1. Create a workspace, pick starting personas, and connect your model provider.
2. Click **+ Brief** (`Ctrl+K` / `⌘K`) to describe what you want built, attach files, and invite personas.
3. Watch personas collaborate live on the **Stage** — live thoughts, real-time visual deltas (KiCad schematics/PCBs, SPICE circuits, code, metrics, images), and verifiable deliveries.

## Commands

| Command | Description |
| --- | --- |
| `./personas` | Open Persona Studio (builds if needed); use the terminal UI without a display |
| `./personas --build` | Rebuild release binaries and open Persona Studio |
| `./personas --gui [DIR \| FILE]` | Open Persona Studio on a workspace folder or open a file directly in the native viewer |
| `./personas --terminal` | Open the interactive terminal UI |
| `./personas --neural --help` | Run individual CLI commands |

## Documentation

- [Desktop Guide](docs/desktop.md) — Stage UI, Living Mind Stream, visual deltas, and extensible file renderers
- [Examples & Trials](docs/examples-and-trials.md) — Recorded multi-persona projects and downloadable artifacts
- [Runtime Reference](RUNTIME-REFERENCE.md) — CLI commands, state format, and provider setup
- [Contributing](CONTRIBUTING.md)

## License

[Apache-2.0](LICENSE)
