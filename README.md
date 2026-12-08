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
- **Model provider**: OpenAI / Codex, Anthropic, OpenRouter, Local LLM, or Google Colab GPU/TPU via `google-colab-cli` (configured inside Studio on launch)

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
| `ai-personas colab --help` | Manage Google Colab CLI auth, GPU/TPU runtimes, models, Compute Units, and loopback inference bridge |

## Google Colab GPU & TPU Inference (`google-colab-cli`)

Google Gemini and Colab subscribers can run **any open-weight model** on remote Colab **CPU** (standard / `--high-mem`), **NVIDIA GPUs** (`T4` standard / `--high-mem`, `L4` 24 GB, `G4` 96 GB, `A100` 40 GB / `--high-mem` 80 GB, `H100` 80 GB), and **Google Cloud TPUs** (`v5e1` 16 GB HBM, `v6e1` 31.25 GB HBM) via the official `google-colab-cli` (`AccessMode::ColabCli` / `colab_cli_chat_v1`):

- **Any model, any serving format**: run any Hugging Face safetensors repo via `vLLM` / `vLLM-TPU` (with automatic `config.json` context-length clamping and `tokenizer_config.json` / `chat_template.jinja` inspection for `enable_thinking` support), any Hugging Face GGUF via `llama-server`, or any Ollama tag via `ollama` (routed through `kernel_proxy` so per-session loopback Bearer auth is always enforced). Curated TPU/GPU presets (such as `Qwen/Qwen3-8B-FP8`, `Qwen/Qwen3-4B-Instruct-2507`, and `Qwen/Qwen3.5-9B`) are filtered automatically for memory and FP8 hardware support.
- **Official OAuth2 or Google Cloud ADC**: sign in via `ai-personas colab login`, or use headless/keyring-free ADC with `gcloud auth application-default login --scopes=openid,https://www.googleapis.com/auth/cloud-platform,https://www.googleapis.com/auth/userinfo.email,https://www.googleapis.com/auth/colaboratory` (`--auth-mode adc`).

```sh
# 1. Install google-colab-cli (optional) and sign in via OAuth2 (or use gcloud ADC above)
ai-personas colab install-cli
ai-personas colab login
ai-personas colab usage

# 2. Browse runnable models and start any model on a Colab GPU or Cloud TPU
ai-personas colab models --tpu v5e1 --runnable-only
ai-personas colab start --tpu v5e1 --model Qwen/Qwen3-8B-FP8
ai-personas colab start --gpu a100 --high-mem --model <any-hf-repo-or-gguf-or-ollama-tag>
ai-personas colab sessions                     # shows active & adoptable orphan/Web UI runtimes
ai-personas colab status                       # inherits live bridge auth-mode & binary
ai-personas colab stop                         # add --keep-vm to leave the remote VM running

# 3. Initialize or reconnect a workspace directly against Google Colab GPU / TPU
ai-personas --state-root <DIR> neural init --seeds <SEEDS_JSON> --working-directory <DIR> --colab --colab-gpu l4 --colab-engine auto --colab-auto-setup
ai-personas --state-root <DIR> neural connect-colab --tpu v5e1 --model Qwen/Qwen3-4B-Instruct-2507 --auto-start
```

- **Dual loopback bridge & automatic orphan adoption**: forwards the remote serving engine (`llama_server`, `vllm`, `vllm_tpu`, or `ollama`) over an `0o600` ed25519 SSH tunnel (`colab ssh`) with automatic Jupyter kernel-proxy fallback (`http://127.0.0.1:18081/v1`) and zero Google OAuth secret exposure. Matching active Colab Web UI or orphan runtimes are automatically adopted on `colab start` or Persona Studio **Start**.
- **Persona Studio UI & Action-Required Recovery**: configure Google Colab directly in **New workspace → Model connection → Google Colab** or **Workspace settings → Model connection** with proactive `TERMS & CONDITIONS` acceptance banners for paid GPUs/TPUs/High-RAM, `ACTION NEEDED` status badges, inline recovery controls for locked keyrings (**Switch to ADC**), low Compute Units (`LOW COMPUTE UNITS`), gated `HF_TOKEN` models, and orphan VM adoption / session cleanup — plus live Compute Units (`COLAB CU`), GPU/TPU runtime cards, decode speed, and commercial API equivalents in the **LLM Tracker Observatory** (**Economics → Cloud & Credits**).

## Documentation

- [Desktop Guide](docs/desktop.md) — Stage UI, Living Mind Stream, visual deltas, and extensible file renderers
- [Direct Model Provider](docs/direct-provider.md#google-colab-cli-colab_cli) — Access modes, wire contracts, and Google Colab CLI (`colab_cli`) GPU/TPU bridge
- [Examples & Trials](docs/examples-and-trials.md) — Recorded multi-persona projects and downloadable artifacts
- [Runtime Reference](RUNTIME-REFERENCE.md) — CLI commands, state format, and provider setup
- [Contributing](CONTRIBUTING.md)

## License

[Apache-2.0](LICENSE)
