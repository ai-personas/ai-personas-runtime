# Direct model provider

Direct inference has no application duration, prompt/schema/request-byte,
response-byte, stream-byte, event-size, event-count or output-item quota.
Explicit cancellation and actual provider/network outcomes remain effective.
Current settings contain no application `limits` declaration. Anthropic requires
an explicit provider output-token maximum, supplied in its settings rather than
invented by the runtime. Previously saved `limits` values remain historical records. See the
[implemented unrestricted paths](execution-resources.md#implemented-unrestricted-paths)
for the scope of related runtime behavior.

Personas sends one HTTPS inference request per admitted step, using Responses or native Anthropic Messages. Its runtime owns prompt assembly, fragments and supporting assets, tools, decisions, collaboration, assessment, adoption, resource accounting and durable recovery. Codex CLI and app-server do not perform persona inference or orchestrate work. The optional Codex OAuth route uses app-server only for credential handoff; native OAuth and API-key routes do not require it. Engineering tools are separate.

Persona inputs contain the actual admitted capabilities, current work,
observational resource accounting and received results. The operator's `readiness` diagnostic is separate;
its descriptions of other transports and lower-level interfaces are not sent
as persona instructions. Ordinary OpenAI Platform calls offer optional
provider-hosted web research alongside the runtime's default host command access.
Other routes retain their native tool interfaces; no search capability is inferred
from wire compatibility alone.

The model chooses whether to use OpenAI's `web_search` tool. Search, page-open,
and find actions are read-only research, not native work mutations or accepted
Decision operations. Their public action reports and explicitly reported billable
request count are retained in `attempt.web_search`, including completed search
items observed before a later stream failure. Missing usage stays unknown; item
counts are not billable request counts. The complete provider output remains
private and can be selected through the existing continuation interface. Research
results remain untrusted evidence; search success does not verify a design.
Initialization and connection checks do not offer this tool. See the official
[web-search guide](https://developers.openai.com/api/docs/guides/tools-web-search)
and [streaming events](https://developers.openai.com/api/reference/resources/responses/streaming-events).

Explicit [image reads](image-input.md) add ordered `input_image` content parts
after the text prompt. Exact image parts are retained in `Prepared.images` and
separately audited; the full request hash covers both text and images. The
authentication transport profile remains the selected route's profile, while
the normalized image-part audit declares `responses-input-image-v1`. Anthropic
converts the same image bytes to native base64 image blocks; the full wire-body
hash binds that representation. Image input adds no
provider tool or model fallback. Provider support is established only by the
actual response, not by a successful host-file capture.

The ordinary response schema omits the unsupported top-level `deliver`
operation and offers `propose_need` only when an intake-delegation interface is
supplied. Exact shared-work delivery uses the selected `deliver_release` work
command. Schema exposure does not replace current permission, responsibility,
release or evidence checks.

## Explicit access modes

| Serialized mode | Transport profile | Route | Credential grant |
| --- | --- | --- | --- |
| `chatgpt_oauth` | `traditional_chatgpt_responses_v6` | `https://chatgpt.com/backend-api/codex/responses` | Traditional ChatGPT OAuth, with the authorized account header |
| `siwc_oauth` | `siwc_documented_public_responses_v6` | `https://api.openai.com/v1/responses` | SIWC token-sharing OAuth |
| `platform_api_key` | `platform_responses_v9` | `https://api.openai.com/v1/responses` | Explicit OpenAI Platform API-key access and billing; optional web research on ordinary calls |
| `open_router_api_key` | `openrouter_responses_v1` | `https://openrouter.ai/api/v1/responses` | Explicit OpenRouter API key |
| `anthropic_api_key` | `anthropic_messages_v1` | `https://api.anthropic.com/v1/messages` | Explicit Anthropic API key; native Messages |
| `open_code_api_key` | `opencode_responses_v1` | `https://opencode.ai/inference/openai/v1/responses` | Explicit OpenCode Console API key |
| `colab_cli` | `colab_cli_chat_v1` | `http://127.0.0.1:18081/v1/chat/completions` (loopback bridge to remote Colab VM) | Official `google-colab-cli` OAuth2 / ADC session + per-session loopback proxy bearer token (`PERSONAS_COLAB_CLI_API_KEY` / `PERSONAS_COLAB_CLI_BINDING`) |

These modes never substitute for one another. A missing credential, unsupported model/effort, or unsuccessful OAuth request cannot activate API-key billing. The SIWC profile follows the documented public Responses contract; it does not send OpenClaw's preview test header or claim access from that header's existence.

## Google Colab CLI (`colab_cli`)

`AccessMode::ColabCli` (`colab_cli` / `colab_cli_chat_v1`) runs open-weight persona models on remote Google Colab GPU, Cloud TPU, and CPU runtimes provisioned through the official `google-colab-cli` (`colab whoami`, `usage`, `sessions`, `new`, `exec`, `ssh`, `restart-kernel`, `stop`). It performs no undocumented authentication or OAuth token extraction: Google account sign-in (`oauth2` or `adc`) stays strictly inside the official `colab` CLI.

### Any-Model Open-Weights Support & Serving Engines

Google Colab is **not limited to curated presets** — it can serve **any compatible model** through an OpenAI-compatible Chat Completions server inside the Colab VM (`auto`, `llama_server`, `vllm`, `vllm_tpu`, or `ollama`) using schema-constrained JSON output (`colab_cli_chat_v1`, `system` reusable prefix role, and exact requested-model matching without silent substitution):

- **Any Hugging Face safetensors repository (`owner/repo`) via `vLLM` / `vLLM-TPU`**: runs natively on NVIDIA GPUs (`vllm`) and Google Cloud TPUs (`vllm_tpu`). During VM bootstrap, the server automatically inspects the repository's `config.json` to clamp `--max-model-len` within both the model architecture's native context limit and the VM's VRAM/HBM budget, and inspects `tokenizer_config.json` / `chat_template.jinja` for `enable_thinking` support (passing `--default-chat-template-kwargs '{"enable_thinking":false}'` only when both the model template and `vllm` CLI support it). Export `HF_TOKEN` (or `HUGGING_FACE_HUB_TOKEN`) for gated models after accepting their Hugging Face license.
- **Any Hugging Face GGUF repository (`owner/repo[:QUANT]` or `--hf-repo` + `--hf-file`) via `llama-server`**: serves single-file GGUF quants on CUDA GPUs or on host CPUs (`CPU` VMs and TPU host-CPU fallback).
- **Any Ollama model tag (`ollama:<tag>`, bare `<name>:<tag>`, or `--engine ollama --model <tag>`) via `ollama`**: pulls and serves any Ollama registry or Hugging Face Ollama tag, routed through `kernel_proxy` on loopback so per-session Bearer authentication (`PERSONAS_COLAB_CLI_API_KEY`) is always enforced.

### Supported Accelerator Tiers & Curated Presets

Google Colab and Google Gemini subscribers (Colab Free, Pay As You Go, Colab Pro / Google AI Pro, Colab Pro+ / Google AI Ultra, and Colab Enterprise) can target all Colab tiers:

| Accelerator | CLI Flags | VRAM / HBM | System RAM | Default Engine (`auto`) | Notes |
| --- | --- | --- | --- | --- | --- |
| **Cloud CPU (Standard)** | `--gpu cpu` | CPU only | 12.7 GB (2 vCPU) | `llama_server` | GGUF / Ollama fallback |
| **Cloud CPU (High-RAM)** | `--gpu cpu --high-mem` | CPU only | 51 GB (8 vCPU) | `llama_server` | Larger GGUF models in host RAM |
| **NVIDIA T4 (Standard)** | `--gpu t4` | 16 GB VRAM | 12.7 GB (2 vCPU) | `llama_server` / `vllm` | Turing GPU (BF16/FP16/GGUF; non-FP8) |
| **NVIDIA T4 (High-RAM)** | `--gpu t4 --high-mem` | 16 GB VRAM | 51 GB (8 vCPU) | `llama_server` / `vllm` | 16 GB VRAM + 51 GB host RAM |
| **NVIDIA L4** | `--gpu l4` | 24 GB VRAM | 53 GB (12 vCPU) | `llama_server` / `vllm` | Ada Lovelace (native FP8) |
| **NVIDIA G4 (RTX PRO 6000)** | `--gpu g4` | 96 GB GDDR7 | 96 GB (12 vCPU) | `llama_server` / `vllm` | Blackwell flagship (native FP8) |
| **NVIDIA A100 (40 GB)** | `--gpu a100` | 40 GB HBM2 | 83.5 GB (12 vCPU) | `llama_server` / `vllm` | Datacenter Ampere GPU |
| **NVIDIA A100 (80 GB High-RAM)** | `--gpu a100 --high-mem` | 80 GB HBM2e | 167 GB (12 vCPU) | `llama_server` / `vllm` | 80 GB HBM2e + 167 GB host RAM |
| **NVIDIA H100** | `--gpu h100` | 80 GB HBM3 | 167 GB (26 vCPU) | `llama_server` / `vllm` | Hopper flagship (native FP8) |
| **Cloud TPU v5e-1** | `--tpu v5e1` | 16 GB HBM | 48 GB (24 vCPU) | `vllm_tpu` | Native XLA BF16/FP8 (host-CPU GGUF fallback) |
| **Cloud TPU v6e-1 (Trillium)** | `--tpu v6e1` | 31.25 GB HBM | 172 GB (44 vCPU) | `vllm_tpu` | Native XLA BF16/FP8 (host-CPU GGUF fallback) |

In addition to arbitrary Hugging Face/Ollama models, `ai-personas colab models` lists hardware-filtered curated GPU/TPU presets spanning 16 GB through 96 GB tiers, including `Qwen/Qwen3-8B-FP8` (TPU `v5e1`/`v6e1` and FP8-capable GPUs `L4`/`A100`/`G4`/`H100` — automatically excluded from non-FP8 `T4`), `Qwen/Qwen3-4B-Instruct-2507` (BF16, fits `T4`, `v5e1`, and up), `google/gemma-3-4b-it` (`HF_TOKEN`), `Qwen/Qwen2.5-7B-Instruct`, `Qwen/Qwen3-8B`, `Qwen/Qwen3.5-9B`, `google/gemma-3-12b-it` (`HF_TOKEN`, `v6e1`/`A100`+), `Qwen/Qwen3-14B-FP8`, `Qwen/Qwen3-14B`, `Qwen/Qwen3-32B-FP8`, `Qwen/Qwen3.5-27B`, `Qwen/Qwen3-30B-A3B-Instruct-2507`, `Qwen/Qwen3-32B`, and `Qwen/Qwen3.5-35B-A3B`.

### Authentication (OAuth2 & Google Cloud ADC)

- **OAuth2 (default)**: run `ai-personas colab login` (delegates to `colab --auth oauth2 whoami`).
- **Google Cloud ADC (`--auth-mode adc`)**: useful on headless hosts or when the OS keyring is locked. Authenticate via `gcloud` with both the `colaboratory` and `userinfo.email` scopes:

```sh
gcloud auth application-default login \
  --scopes=openid,https://www.googleapis.com/auth/cloud-platform,https://www.googleapis.com/auth/userinfo.email,https://www.googleapis.com/auth/colaboratory
ai-personas colab auth --auth-mode adc
```

### Dual Loopback Bridge & Automatic Orphan Session Adoption

All model traffic between the Personas runtime and the remote Colab VM passes through a loopback-only local bridge (`http://127.0.0.1:18081/v1` by default, validated as loopback):

1. **Primary SSH Tunnel (`ssh_tunnel`)**: forwards the remote serving port over `colab ssh` using an auto-generated `0o600` ed25519 key in the application's `colab-cli` data directory.
2. **Jupyter Kernel Proxy (`kernel_proxy`)**: automatically used when OpenSSH/SSH tunneling is unavailable, and always used for `ollama` so the local loopback proxy (`kernel_proxy.py`) enforces `PERSONAS_COLAB_CLI_API_KEY` Bearer authentication end-to-end.

**Automatic Orphan / Colab Web UI Session Adoption**: if you already have an active Colab Web UI notebook runtime or untracked ("orphan") session matching your requested accelerator and memory shape (shown as `ORPHAN (adoptable)` in `ai-personas colab sessions`), `ai-personas colab start` and Persona Studio **Start** / **Retry** automatically adopt it into the managed session registry rather than allocating a duplicate VM or failing with HTTP 412.

Requests bind to `PERSONAS_COLAB_CLI_API_KEY` (a per-session local proxy token) and `PERSONAS_COLAB_CLI_BINDING` (`colab-cli:<sha256(endpoint_base)>`). No Google OAuth tokens ever enter workspace configuration, persona prompts, or attempt receipts. Each completed or failed dispatch records optional non-secret runtime provenance in `AttemptReceipt.colab_runtime` (`session_name`, `endpoint_id`, `accelerator`, `variant`, `high_mem`, `memory_gb`, `system_ram_gb`, `engine`, `bridge_kind`, `cu_rate_per_hour`, `cu_rate_is_live`, `cu_balance_snapshot`, `gpu_name`, `started_unix`, `uptime_secs`).

### CLI Commands

```sh
# Install / verify google-colab-cli and sign in (OAuth2 or ADC)
ai-personas colab install-cli
ai-personas colab login                        # OAuth2 (default); pass --auth-mode adc to verify ADC
ai-personas colab auth                         # or: ai-personas colab auth --auth-mode adc
ai-personas colab usage

# Inspect hardware tiers & ranked models (GGUF + curated GPU/TPU presets)
ai-personas colab hardware --gpu a100 --high-mem
ai-personas colab models --gpu t4 --runnable-only
ai-personas colab models --gpu l4 --runnable-only
ai-personas colab models --tpu v5e1 --runnable-only
ai-personas colab models --tpu v6e1 --runnable-only

# Start any model on GPU, Cloud TPU, or CPU (auto-adopts matching orphan/Web UI runtimes)
ai-personas colab start --gpu a100 --high-mem --engine auto --model Qwen/Qwen3.5-27B --port 18081
ai-personas colab start --tpu v5e1 --model Qwen/Qwen3-8B-FP8
ai-personas colab start --tpu v6e1 --model Qwen/Qwen3.5-9B
ai-personas colab start --gpu l4 --engine vllm --model <any-owner/any-hf-repo>
ai-personas colab start --gpu t4 --engine ollama --model ollama:qwen3:8b

# Inspect sessions, check bridge/auth status (inherits live bridge auth_mode/colab_bin), and stop
ai-personas colab sessions
ai-personas colab status --port 18081
ai-personas colab stop                         # add --keep-vm to keep the remote VM alive

# Initialize or reconnect a neural workspace to Google Colab GPU or Cloud TPU
ai-personas --state-root <DIR> neural init --seeds <SEEDS_JSON> --working-directory <DIR> --colab --colab-gpu a100 --colab-high-mem --colab-engine auto --colab-auto-setup
ai-personas --state-root <DIR> neural init --seeds <SEEDS_JSON> --working-directory <DIR> --colab --colab-tpu v5e1 --model Qwen/Qwen3-4B-Instruct-2507 --colab-auto-setup
ai-personas --state-root <DIR> neural connect-colab --tpu v5e1 --model Qwen/Qwen3-8B-FP8 --auto-start
ai-personas --state-root <DIR> neural connect-colab --gpu l4 --model <model-id> --auto-start
```

### Persona Studio & LLM Tracker Integration

- **Workspace Wizard & Connection Settings**: select **Google Colab** in **New workspace → Model connection** or **Workspace settings → Model connection** to sign in (`OAuth2` or `ADC`), choose any GPU/TPU/CPU tier and serving engine, enter or pick any Hugging Face / GGUF / Ollama model per persona, and launch or stop the Colab bridge directly from Studio (with optional clean teardown on exit).
- **Action-Required UI Indicators & Guided Recovery**:
  - **Proactive Terms of Service banner (`TERMS & CONDITIONS`)**: automatically displayed whenever a paid GPU (`L4`, `G4`, `A100`, `H100`), Cloud TPU (`v5e1`, `v6e1`), or `--high-mem` tier is selected while signed in without a live session, with an **Accept Terms in Colab ↗** shortcut (and reminder that connecting a matching notebook there auto-attaches on Start).
  - **`ACTION NEEDED` badges**: surfaced in the launch bar and connection panel whenever Colab CLI installation, sign-in, missing OAuth/ADC scopes, or a runtime error requires operator action.
  - **One-click recovery controls**: detects locked OS keyrings (**Switch to ADC**), low Compute Unit balances (`LOW COMPUTE UNITS` warning below `max(2.0 CU, 0.5 hr)` of the selected paid tier's burn rate, with **Add Compute Units ↗**, **Switch to T4 (16G)**, and **Switch to CPU**), gated Hugging Face models missing `HF_TOKEN` (**Open on Hugging Face ↗** / **Pick open model**), and orphan / HTTP 412 concurrent-session conflicts (automatic matching orphan VM adoption on **Start** / **Retry**, **Stop active sessions**, and **Manage sessions in Colab ↗**).
- **LLM Tracker Observatory**: Colab calls are classified under `BillingMode::ColabCompute` (`COLAB CU`) — kept strictly separate from local workstation specs/electricity and manual cloud GPU instances. When a scanned workspace uses Colab CLI, the tracker polls `colab whoami` and `colab usage` on a non-blocking 90-second TTL (with zero subprocess spawns when no Colab workspace exists) to power the live Compute Units quota strip, Colab top-bar pill, per-call hardware badges, and GPU/TPU runtime cards under **Economics → Cloud & Credits**.

## Configuration and evidence

[`DirectSettings`](../src/provider.rs) requires `mode`, `model`, `effort`,
`credentials` and `evidence`. It has no `limits` field, and onboarding no longer
invents historical limit estimates for new settings. There is no default model
or access mode. Credential references identify the selected secret source and
account; secret values do not belong in configuration, diagnostics or receipts.
OAuth provenance and expiry come from the actual access action. This provider
implements no login, client registration, refresh, credential-file import or
token extraction.

The first-release public input rejects the removed `limits` member. Continuing
launch records retain their exact original provider declaration; a private
execution projection excludes that historical member before reading current
settings. This does not rewrite a saved declaration or an earlier request,
response or configuration digest. New preparation hashes the actual current
settings and immutable transport profile. New setup uses the runtime's ordinary
accounting reservation estimate, without deriving it from a provider limit.

The `evidence` object binds the selected mode, immutable transport profile, model and fixed account fingerprint. Its `efforts` collection and catalog/structured-output digests are optional historical observations: omit them, use an empty collection or null digests when no evidence is retained. Preparation requires neither a catalogue entry, an evidenced effort nor a successful capability probe. A present digest still identifies an exact retained observation; it cannot authenticate that observation or promise future support. An environment variable name alone cannot establish account binding. The exact requested model, effort and response contract remain unchanged when evidence is absent, and actual provider rejection is retained without substitution.

Native settings inspection reports `capability_evidence_required: false` and separately states whether catalogue, structured-output and requested-effort observations are recorded. These fields describe saved metadata; inspection performs no inference or capability verification.

Transport and onboarding retain complete responses without accepting size or
timeout quota arguments in their serializer or stream collector. Each transport
read accepts the next chunk actually supplied by the HTTP client; no requested
chunk size acts as a per-read rejection threshold or total stream cap. The
collector still requires a complete, coherent provider response and EOF. A
partial stream remains partial. Exact model/account/request bindings,
duplicate-key rejection and whole-Decision structure remain checked. An actual
counter overflow is reported as an unrepresentable observation, not as an
application resource quota.

An `output_item.done` with status `incomplete` does not terminate collection.
The collector keeps reading for the provider's response-level terminal event,
retaining its reported status, available usage and incomplete reason. Known
reason labels are recorded directly; unknown labels are fingerprinted. This
follows the distinct item and response events in the
[Responses streaming contract](https://developers.openai.com/api/reference/resources/responses/streaming-events).
An incomplete item cannot become a complete carrier, including through a later
thin completion. A terminal report is distinct from a validated response, stream
EOF, confirmed remote cancellation or measured charges. Missing terminal events
remain unknown; partial text is never adopted or replayed.

For an exact response-only request, a bound `response.failed` or
`response.incomplete` report can retire the failed local invocation. The
foreground driver then uses an invitation or accepted continuation that was
already available, supplying the retained failure in the next fresh input.
It preserves the failed attempt, reported usage and unknown charges; it neither
adopts partial operations nor marks maintenance completed. No new route is
created after Stop, Pause or consumed explicit resumption.

Recovery observations preserve usage in the attached terminal receipt, including
reported counters from a complete response that failed local adoption. They do
not add a blanket unknown-usage label beside available counters. Missing fields
and unreported charges remain unknown; no counter is inferred from recovery.

An abandoned local worker can leave no terminal receipt at all. Under a newly
acquired execution owner, recovery may release that local lease after verifying
the complete admitted response-only request and the retained uncertainty record.
The commit rechecks the same invocation, empty terminal slot, unchanged accounting,
and absence of a retained decision, adoption archive or action intent. Its fresh
observation describes the missing response and unknown remote outcome; it is not
a synthetic transport terminal or reconciliation. The original invocation stays
Uncertain. Current continuation choices and controls remain unchanged, so only an
existing eligible route can receive a fresh admission. This also runs at a settled
foreground boundary after restart. Unknown effectful requests retain their holds.

This local retirement need not wait for unrelated provider calls to finish when
the foreground coordinator retains their exact futures. The same Store
transaction verifies their ownership and the failed call's terminal and action
history. An unretired failed or uncertain call holds its actor without blocking
other ready participants; unknown remote usage remains unknown.

When an actual runtime stop cancels a response-only call, the settled foreground
driver also releases its local invocation lease. It requires the exact retained
stop observation and bound cancellation receipt, with no adopted decision or
action intent. A complete response canceled before adoption follows the same
rule. Work and persona controls, authored continuations and current permissions
stay unchanged; cleanup does not resume work or replay the response. The
`runtime_stopped_response_lease_retired` event preserves the failure, terminal
evidence and unresolved remote outcome and charges. An unavailable control
monitor or a cancellation without a recorded runtime stop does not qualify.
A native foreground SIGINT or SIGTERM observation qualifies under the same
exact response-only checks. The interrupted session admits no further calls;
a later explicitly started session may retire the ended lease while preserving
the existing route and the unresolved remote outcome.

A transport may complete before the stop monitor sees a pause, then have its
response rejected during adoption because that pause changed the runtime. The
runtime can retire this ended local lease using the complete bound response,
recorded rejection and actual stop state/event. It records
`runtime_stopped_completed_rejection_lease_retired`, with no claim that the
transport was canceled. Paused controls and authored continuations remain
unchanged. `retire-stopped-invocations` provides the same exact cleanup for a
retained stopped call; Desktop uses it before taking provider-change heads.
Migration preview itself remains nonmutating. Incomplete or unbound terminal
evidence and adopted action history never qualify through this path.

A locally ended HTTP 200 stream can also retain that route after a network,
protocol or content-type failure, or an incomplete message item. The runtime
verifies the exact response-only request and the absence of any received
Decision, adoption or action intent. It retires the local invocation while
leaving the remote outcome and unknown charges unresolved. A fresh request can
therefore proceed independently of an unknown bill. Explicit cancellation,
refusal, model/account binding failures and missing local failure evidence do
not qualify for this recovery. An incomplete item in a live stream still waits
for response-level evidence; it does not itself trigger another call.

A network failure before response headers can retain the same route when its
bound local failure receipt records no HTTP status, stream bytes, events or
completed response. The request must still be exactly response-only, with no
received Decision or adoption. This uses `response_only_transport_failure` and
preserves the absent HTTP status and unknown remote outcome and usage. An
in-flight request, a missing terminal receipt or an observation timeout does
not qualify; no HTTP success or confirmed remote cancellation is inferred.

A completed HTTP 500, 502, 503 or 504 response also qualifies when the exact
response-only request yielded no received decision or action intent. The retained
HTTP receipt must establish that the error body finished; an active request or
missing failure receipt does not qualify. This preserves the existing invitation
or continuation through a temporary service failure. It records
`response_only_http_failure`, retains the original HTTP status and unknown usage,
and leaves the remote outcome unresolved. Authentication, configuration and
provider quota errors keep their own recovery paths.

An HTTP 200 stream whose structured `error` event reports `server_error` or
`server_is_overloaded` follows the same response-only distinction once the local
attempt has ended. The exact failed request must have produced no complete
Decision or adoption. Its recovery category is `response_only_service_error`;
the original error and unknown remote outcome and usage remain recorded. No EOF
or response-level terminal report is inferred from this locally ended stream.

The launcher's participant controls identify each retained failure category and
accept its exact native recovery receipt. Provider and transport failures are
shown separately from rejection before dispatch; inspecting them starts no call.

When the provider explicitly reports `context_length_exceeded`, a rejected input
containing complete pending host-command text or a supporting-file read can
recover through exact references. The runtime retains the full failed request
and original result, and labels the next ordinary input's reference projection with that
rejection. Execution status, text byte counts, hashes, exact field references and
required qualifications remain supplied. It does not claim the requested full
text was successfully considered, truncate the retained output, change selected
fragments/assets or repeat the command. The persona chooses useful reads, ranges,
next context, further work and maintenance through the ordinary interface.

The same recovery covers pending exact history reads of host-command results,
including another persona's result. The current reader's rejection binds the
pending history-read receipt and the original observation separately. The
historical projection keeps execution metadata, provenance and qualifications,
and supplies exact command, stdin and output-field references instead of those
text bodies. `body_supplied: false` and `provider_context_reference` identify this
delivery. It does not change the producer's pending result or the reader's
selected context. Ordinary historical reads remain complete; reference recovery
requires the actual failed input, and consuming the pending read ends it.
If another body is rejected before that consumption, both overrides retain their
own rejection provenance. A later recovery does not resupply earlier rejected
text or relabel it as rejected by a different call.

A complete HTTP 400 `invalid_request_error` can report the same input problem
as an overlong `input[n].content[m].text` field. The runtime also recognizes the
exact structured explanation giving the maximum and actual string lengths,
with actual length exceeding the reported maximum. The retained diagnostic and
failed request stay unchanged. This uses the same reference recovery only when
an eligible pending body or provider continuation can change projection. Other
request errors and unrecognized explanations retain their existing disposition;
the reported length does not become an application limit.

For a pending supporting-file read, the next input supplies `bytes_metadata`
for the same retained revision together with its current qualifications. The
original requested reference remains available. This supplies byte identity,
not the requested body, and does not turn a metadata view into evidence of
substantive inspection. A fresh decision can choose a useful text range, use
host tools on the original bytes, or retain an exact view appropriate to its
next work. Characteristic reads are not converted to byte metadata.

This uses an actual provider error, not an application size threshold. Only
complete pending host results and supporting-file reads present in that failed
input change projection;
new results retain their own authored delivery choice. The override ends when
the accepted decision consumes those observations. If no such result can change
projection, this recovery supplies no new route or smaller-context guarantee.

Runtime context assembly and corpus retention also have no application byte or
record quota. Provider account, rate and context outcomes are reported as observed;
removing local quotas does not change the external service.

The obsolete `transport-capacity-snapshot` and `extend-transport-capacity`
commands and their implementation have been removed. Earlier receipts and saved
declarations remain in retained history; they are not replayed or rewritten.
Reservations remain accounting estimates; actual known use and unknown provider
exposure stay distinct. Context metadata updates still require no prompt/output
allowance calculation or provider migration, and their snapshots report that
application quotas are disabled.

The shared unique-key JSON parser takes complete bytes without a quota object.
Provider events, carrier decoding, OAuth status and token responses, operator
input and file projections use that same parser. Invalid UTF-8, duplicate decoded
keys, unpaired surrogates and trailing data remain errors; a valid response is
not truncated or repaired to fit a historical allowance.

Use setup and `step --profile direct`. Saved `allow_direct_provider`, cohort-sharing and model-confirmation flags are historical declarations rather than access gates. Existing working-directory arguments remain compatibility metadata; the provider does not read that directory or transmit it.

## Migration and recovery

The recovery implementation's historical `response_only_*` names now include
the exact OpenAI Platform v9 request offering read-only web research. Retirement
still requires an ended local attempt, matching wire evidence, and absence of
received/adopted native actions. It never repeats the old request or its searches,
and it does not erase observed research or unknown remote usage. Provider shell,
MCP actions and other remote mutation tools are outside this contract. Earlier
wire profiles remain evidence of their original build; changing to v9 uses an
explicit provider migration with all active invocations settled.

An explicit `migrate-provider` request may set `preserve_persona_models: true`
to change credentials or access mode while keeping each persona's current model
and reasoning effort. This supports an operator-authorized switch from an
exhausted API-key route to an existing ChatGPT sign-in. The change removes old
per-persona provider overrides so subsequent calls use the selected route. It
does not replay a failed request, reset usage, or resume paused work. The receipt
records the previous and resulting bindings; provider entitlement remains a
provider outcome, not an inference from successful sign-in.

With `preserve_persona_models: true`, an explicit `persona_effort_override`
sets reasoning effort for every cohort persona while retaining each model ID.
Omitting it retains each existing effort. The request, preview and receipt bind
the override and exact before/after persona settings; retries cannot substitute
a different effort. Desktop Settings exposes this as “Reasoning effort for
retained models,” including when applying Codex sign-in. This configures future
calls; it does not establish improved work quality or provider support.

Provider migration also carries the launch fingerprint of current intake
episodes, retaining their source grant, admitted children, consumption and work
status. Otherwise a credential change would invalidate their own continuation
authority. Episodes already stale for another reason remain stale. To repair a
completed provider migration that omitted this carry, an explicit request may
name its receipt in `repair_episode_bindings_from`. Both current heads must still
be that receipt's exact targets, and each repaired episode must be unchanged
from its prior runtime and bound to its prior launch. Intervening work or changed
episode authority prevents this recovery; no historical records are rewritten.

New launch metadata uses format 2. Format-1 historical launch records and their opaque provider settings remain readable through `open`/`result`; those reads do not resolve credentials. Legacy CLI configuration and legacy execution profiles fail closed. Explicit provider/model migration is not implemented by silently changing settings: it preserves Store history, character and asset identities, recorded usage and historical allocations, stopped work, responsibilities and unresolved attempts. Existing exact persona model/effort bindings still apply. No automatic conversion, usage reset or historical receipt rewrite occurs. Missing historical terminal bodies stay missing.

Native admission retains execution ownership, exact prompt/response-contract binding, accounting reservations and durable dispatch before transmission. Transport completion precedes whole-Decision acceptance. An invalid complete Decision is held with its complete exact terminal body. Possible submission followed by cancellation or transport failure remains uncertain; neither replay nor remote cancellation is inferred. Historical source-policy lifetimes do not impose an application egress gate. Actual credential expiry and provider outcomes remain distinct.

A first complete provider response fills its retained terminal slot and records
the response digest before any metered invocation read for adoption or rejection.
The runtime checks the exact admitted request inside that same transaction.
Navigation use is recorded without an application allowance or exhaustion gate.
Later planning or adoption can still fail because of invalid output, changed
state or an actual host failure. The retained transport and adoption disposition
remain separate, with the original response bytes and attribution preserved.
A `Responded` transport is not substantive adoption or permission to replay. Earlier missing
responses remain missing. Releasing a proven response-only local lease does not
reconcile that attempt's remote outcome or unknown usage.

An adopted response now queues a `model_call_receipt` observation for the same
persona and work. It identifies the completed invocation and exact terminal
record, prompt and response hashes, execution profile, requested and reported
model/effort, transport observations and provider-reported usage. Synthetic
submissions remain explicitly synthetic; unavailable provider fields are null.
The receipt reaches the next eligible input through ordinary observations and
remains available through retained history. It neither resumes a stopped persona
nor requires another call just to inspect it.

This metadata comes from the already retained host transport receipt and commits
with the accepted candidate state. A failed plan leaves its original terminal
evidence without synthesizing an adoption observation. The named call's completed
response does not prove that a proposed tool effect ran, that inspected source
behavior executed, that its claims were correct or that a later call completed.
Provider identity and token counts remain attributed provider reports; unknown
charges stay unknown. Navigation observations describe navigation only. Older
records retain their original payloads, and no missing historical receipt is
backfilled. The projection does not include response bodies or credential data.

Failed streaming attempts also retain `stream_progress` when the local collector
was available. It records observed item kinds and completion flags, byte counts
for public message or decision text, and bytes still buffered in an unfinished
event. The Responses collector also retains the last parsed event's fixed label;
unknown labels become `unrecognized`. No text, item IDs, queries, reasoning
contents or encrypted state enter this projection. Successful streams omit it.

These observations distinguish a stream that had begun a decision from one
that had only reported other activity. Text deltas and final text snapshots can
describe the same bytes, so their counts must not be added. They are not token
usage, an executable partial decision, proof of remote completion or permission
to retry. A completed item can still precede a failed or unfinished response.
Existing failure, EOF, adoption, cancellation and unknown-usage rules remain in
force, and earlier failures retain the metadata they actually recorded.

When runtime authorization rejects a prepared request before dispatch, its actual
no-launch receipt, Failed invocation status and unknown-usage hold commit together
using prepaid records. Cleanup does not need navigation capacity to return the
full invocation. Normal execution-owner recovery also finishes older Prepared
records with that exact retained runtime-authorization receipt. It leaves missing
or different evidence untouched, preserves the receipt and all resource holds,
and does not resume the persona or send another request. Inspection-only opening
does not perform this recovery.

To inspect an existing invocation's exact transport receipt, use
`ai-personas --state-root /private/state --operator requester terminal-evidence CALL_ID`.
This host inspection charges the canonical returned evidence bytes to Closeout
navigation. It resolves retained references internally without returning the full
runtime state, prepared request or adoption archive. The command performs no
owner recovery or inference. Exact retained reference and receipt bindings still
apply. There is no application receipt-size or remaining-navigation gate;
missing or inconsistent evidence remains unavailable.

New completed persona transports also retain the provider's parsed output-item snapshots
in the private terminal's `provider_output_items`. The terminal `output` array
and observed `response.output_item.done` items remain separate, with their exact
JSON values, assistant phases and any opaque encrypted reasoning content.
Neither snapshot is reconstructed from the adopted Decision. A supported thin
terminal can have an empty output array while completed item events are retained.
Partial items alone do not create this record. A later stream failure or cancelled
adoption preserves the recorded completion without treating it as accepted work.

The attempt receipt's `output_items` and the development view expose only
counts, serialized bytes, a digest and the reported
reasoning-context mode when present. The two snapshot counts can cover the same
items and are not additive. The runtime does not insert their bodies into recovery
diagnostics, adoption archives or ordinary model-call receipts. Older terminals
have no such record; absence
does not establish that the provider returned no reasoning items. The ordinary
model-call receipt adds no unused provider-state catalogue to persona context.

[OpenAI's reasoning guide](https://developers.openai.com/api/docs/guides/reasoning)
describes retaining complete response output for stateless reasoning continuity.
The runtime offers `CONTROL.provider_continuation` on ordinary decisions. Its
`available_scopes` describes the current transport's continuation choices.
For Responses transports, a persona can retain this invocation's complete output
without repeating its original prompt, images or earlier separate history:

```json
{"kind":"replace","references":[],"provider_context":{"kind":"current_output","lifetime":"work"},"reason":"Keep my completed output; select the needed task context separately."}
```

`current_output` preserves every completed item in order, including opaque
reasoning, assistant phases and the complete Decision, plus the carrier
acknowledgment when needed. It does not summarize the output or select task facts
on behalf of the persona. Fresh character, current work, selected resources,
observations and required qualifications still come from native context. The
persona must select any needed facts or input images separately. The original
input and complete provenance remain in the audit. Metadata explicitly lists
`input_omitted_turns`; neither a retained input nor its images are claimed supplied.
Native Anthropic Messages does not offer this scope; its full-turn choices remain
available without a synthetic user message. An unknown transport offers no
output-only choice.

Omitting the original input does not discard qualifications on its conclusions.
The runtime derives required accompaniment from that turn's actual supplied
native inputs, including supplied result metadata and nested authored decisions,
and resolves current qualifications through the existing corpus. It supplies
these bodies separately as `current_required_qualifications`, with ordinary
file handles and exact accounting. Full source ancestry remains provenance;
lookup-only ancestors do not become supplied input. Missing input evidence or
unavailable required qualifications makes the selected output unavailable.
Consequently, a small replay payload can still require a large native input.

To keep the invocation's own complete actual input and output, choose:

```json
{"kind":"replace","references":[],"provider_context":{"kind":"current_turn","lifetime":"work"},"reason":"Keep this complete working turn for the next decision."}
```

`current_turn` retains the current prompt and images, every completed output item,
and the carrier acknowledgment when needed. It does not copy the separate earlier
provider-history input. Repeatedly choosing it moves the selection forward while
retaining one complete turn. Historical text already inside the current prompt
remains included; this is neither summarization nor a byte limit.

Choose `current` instead to retain this turn together with the earlier provider
history actually supplied to it. Earlier output-only choices keep their omitted
inputs omitted. All choices preserve complete output items,
assistant phases and the selected inputs in their original order. The chosen scope is
bound with the selection; older retained selections keep their original full-history
meaning. No source provenance is removed when earlier provider input is excluded.
Useful procedures and longer-lived conclusions can be retained separately in
persona-authored supporting files chosen through `next_assets`. The selected turn is
bound to its exact terminal, persona, work, model and transport profile. Private
`Prepared.input_history` retains the resulting provider input; normal context,
receipts and development views expose its reference, digest, counts and complete
serialized byte size. Serialized bytes are not an estimate of rendered tokens.
The exact wire hash covers the complete input, and provider usage stays attributed
to the provider's report. No previous-response ID or server-side storage is used.

Recorded requests are checked against their own exact schema and complete wire
hash. A later change to the current schema does not turn a previously recorded
grammar request into a different JSON-schema request. Selecting another provider
route makes incompatible history explicitly unavailable in the fresh context;
the authored selection and original record remain intact.

`lifetime` defaults to `work`; `next_call` expires after the next admission of the
same persona on this work. Intervening calls on other work do not consume it.
An admitted call consumes the lifetime even if its response is later rejected;
failed preparation does not.
`provider_context:{"kind":"preserve"}` in a replacement keeps the existing turn
without appending the current one or renewing its lifetime. Omission from a
replacement clears provider history. Whole-selection `preserve` retains surviving
text, images and provider history; `clear` clears them. Character adoption can
preserve or clear an old selection but cannot add the fenced turn. The current
character, latest contract, CONTROL and observed effects govern each new decision;
old assistant Decisions remain historical proposals, not new actions or receipts.

Selected custom-call history retains the exact `submit_decision` output and adds
a `custom_tool_call_output` acknowledgment that only confirms receipt. It does
not claim adoption, successful host execution or completion. The current CONTROL
and supplied observations establish those outcomes. This acknowledgment completes
the provider conversation; it neither executes nor replays a Decision.

Missing or thin output and model incompatibility produce explicit unavailable
metadata without inventing a complete history. Dispatch also checks the retained
transport profile. History reconstruction uses the same canonical request check
as dispatch and response-only recovery, without a separate profile-version list
that can reject the current carrier. An actual context-length or invalid-encrypted-content rejection
can make that exact selected history unavailable in a fresh input under an existing
continuation route. The selection and failed input remain unchanged; the persona
can preserve the unavailable reference, clear it or choose the fresh current turn.
HTTP explanations for requests containing private history are withheld to prevent
echoed opaque items from entering diagnostics; structured error fields and the
response digest remain. Neither selection nor successful item supply establishes
rendered reasoning reuse, task improvement or character maturation.

Owned native foreground sessions can keep independent personas' direct calls in
flight concurrently. Each call retains its own request, receipt and single-use
authority; adoption remains sequential. See [concurrent decisions](concurrent-decisions.md)
for freshness, accounting, compatibility and the paths that remain sequential.

## Wire and stream validation

New persona admissions request the complete Decision directly. OAuth ordinary work uses
one Responses custom tool, `submit_decision`, with a Lark grammar generated from
the applicable native schema. The tool's raw input is the complete Decision JSON;
it is a response carrier with no executable implementation at the provider.
Initial character authorship uses a strict text schema derived from its closed
operation subset. The prompt supplies `APPLICATION_DECISION_SCHEMA`;
the native parser validates the entire received object, including duplicate
keys, required fields, tagged variants and cross-field rules, before any
adoption. Provider formatting alone does not establish application-schema
validity. Direct JSON removes the extra escaping layer that a JSON-string
carrier imposed on scripts and other text.

The grammar enforces required envelope members, closed objects, tagged
alternatives and JSON syntax. Optional fields remain omittable; arbitrary JSON
capability inputs remain arbitrary JSON. Object keys use a deterministic transport
order without changing native parsing or field meaning. Array lengths and the
number of operations remain unrestricted by the carrier. Numerical, string,
reference and cross-field constraints still require native validation. This uses
the documented [custom-tool grammar interface](https://developers.openai.com/api/docs/guides/function-calling#context-free-grammars).
Actual provider acceptance establishes support for that request, not every model,
account or future schema.

API-key Responses routes instead supply the complete ordinary native schema as
non-strict `json_schema`. This preserves optional fields and arbitrary capability
inputs while avoiding the public OpenAI grammar compiler's observed
`regex construction fuel exhausted` rejection. Initialization retains its strict
schema. Native validation still checks every complete decision before adoption;
there is no retry or format fallback after a provider rejection. Anthropic uses
a native response-only tool with that same complete input schema.

The ordinary transport schema comes from the same applicable native contract as
the prompt. If a future schema contains a construct the grammar compiler cannot
represent, preparation retains the original non-strict `json_schema` format
instead of narrowing its values. A provider rejection does not silently switch
carrier, model or effort.
Descriptions, defaults and other presentation annotations are omitted only from
schema nodes in the transport copy; they remain in the complete prompt contract.
Authored property names and literal values are preserved. Need proposals appear
only when their intake interface is offered. The saved request and input-size
accounting use the actual selected schema, including during initialization;
these byte counts do not measure billed tokens or establish improved decisions.

The initial-character transport schema makes nullable fields and defaulted
collections explicit, retains closed objects, and converts disjoint fixed-tag
unions to `anyOf`. Integer-format annotations, string-length constraints and
collection uniqueness stay in the native contract instead of the provider
schema. Native parsing, exact references, maintenance accounting and the
character handover still apply. No initial voice, work judgment or continuation
is supplied by this conversion. A future schema construct that cannot be
converted uses the existing JSON-object transport; the complete native contract
is unchanged. `ai-personas schema` exposes the actual initialization transport
schema. This follows the provider's [structured-output contract](https://developers.openai.com/api/docs/guides/structured-outputs).

The prompt can present that generated schema as compact wire types. Its legend
defines required and optional fields, closed objects, literals, references,
arrays and schema alternatives; JSON notes retain every description, default
and additional constraint at its original scope. Exact string literals and
unions of string literals already imply the string type, so the presentation
omits that redundant type note. Other sibling type constraints remain explicit.
A variant's fixed `kind` tag appears before its payload fields, so a long input
shape does not precede the operation's type. This is display order, not a
required JSON member order.
The ordinary instructions distinguish the outer operation tag from a capability
identifier or a native command tag inside `inputs`. The rendering includes every
definition in the applicable schema. Unsupported constructs or a larger rendering fall
back to the complete JSON Schema. This changes the contract's presentation,
not the Decision format, canonical `schema` output, native validation or the
persona's context choices. `application_schema_contract_bytes` measures the
actual rendered contract. Fewer prompt bytes alone do not establish lower
billed cost or better task results.

Each prepared prompt supplies its exact `invocation_id` and `epoch` in CONTROL.
The application schema describes their wire types without repeating changing
values as `const`; the parser and admission checks still require the exact
current identity. A fresh decision receives its own current values; a mandate
revision is not the response epoch.

The host seals a UTF-8 boundary after its complete instructions and application
schema. The v6 transport sends that host-authored prefix in the `developer` role;
the remaining CONTROL and QUALIFIED_CONTEXT use the `user` role. This preserves
the distinction between application instructions and their current inputs in
[OpenAI's message-role contract](https://developers.openai.com/api/docs/guides/prompt-engineering#message-roles-and-instruction-following).
The prefix contains no persona fragments, task text, retrieved material or tool
results. Those keep their actual authorship and qualifications in current input.
The current messages' text concatenates to the complete recorded prompt without rewriting
or dropping bytes. Captured images follow the changing text. The admission and
provider audit record `reusable_prefix_bytes`; the versioned wire profile and
complete body hash bind both message roles and layout. Earlier v2 single-message
and v3 two-user-message receipts, and v4 developer-prefix receipts without selected
provider history, remain inspectable with their original roles. Explicitly selected
history precedes the current developer and user messages in v6.

Within the changing CONTROL object, the renderer presents persona character,
current work, amendments, the original request and accepted participation before
the detailed capability contracts. Current observations and attributed peer
accounts follow the work context. This changes only top-level member order:
every value, field, qualification and exact reference remains present, and
JSON-pointer text sharing still resolves within the complete object. It adds no
task summary, prescribed approach or completion criterion. The sealed prompt
and wire-body hashes bind the actual order sent to the model.

The adapter leaves caching to the provider's default behavior. It does not infer
support for explicit cache parameters from a model's name: route and model
capabilities can differ from the public Responses API. A stable prefix and message
boundary do not establish that the provider writes or reads a cache. Terminal
usage preserves reported cached input, cache writes, and the 30-minute/12-hour
write breakdown described in [OpenAI's caching contract](https://developers.openai.com/api/docs/guides/prompt-caching);
absent counters remain unknown. No cost or successful-outcome claim follows from
the layout alone. The runtime sends the complete selected context on every request.

Non-200 HTTP attempts read the error body and retain its byte count, digest and
completion status. Diagnostics recognize standard error types/codes and exact
unsupported-parameter messages for request fields. Structured provider
explanations retain their text with the actual request credentials redacted;
headers and non-JSON bodies are not copied. Interrupted reads remain partial; an HTTP rejection still
does not establish token usage, remote cancellation or permission to replay.

The application permits operation-specific inputs and maps whose keys are
authored at runtime. These are not closed objects suitable for a fixed strict
response schema; the grammar represents them as JSON values. Incomplete,
invalid or refused output remains a retained failure, with
no transport retry or JSON repair.

Within an authorized foreground session, a complete rejected ordinary decision
can release its failed local invocation when the persona already has an accepted
ordinary continuation. The runtime records the exact rejection and preserves that
continuation unchanged. Normal selection may admit a new decision with the actual
failure observations, recording usage without session, work or Store quotas.
This is a new invocation and response, not replay of the rejected request or its
proposed operations. It does not revive a stopped persona, repeat a consumed timed
opportunity, recover an incomplete transport, or continue a cancelled response.
New [native file write conflicts](native-file-conflicts.md), including occupied
paths and stale base revisions, can supply exact conflicting source metadata to
that fresh decision without adopting or rewriting the failed response.

Recovery guidance identifies old context-quota rejections as historical. Their
recorded measurements remain unchanged; they do not impose a quota or require
another allowance for the current decision. Newly generated correction
observations describe exact source-lineage checks separately from disabled
access-policy enforcement. They do not resume stopped work, replay a rejected
operation or establish completion. Existing observation bodies keep their
original text; actual provider and host failures remain distinct outcomes.

Ordinary native work, host-command, HTTP and computation inputs are parsed and
validated against the admitted input definition before checks of current state.
These checks use the authored response and exact admitted request, including
local save dependencies; they do not read current native asset bodies or the
host working directory. A complete rejection for an input-shape or local
dependency error therefore retains its request-bound diagnostic, which an
existing continuation can receive in a fresh decision. Semantic conversion and
availability of retained asset references remain staging checks, alongside
materialization. Current implementation bindings, work authority and Board
failures retain their separate checks and provenance.
Decisions proposing character adoption skip this preflight and establish the
character fence before any remaining tool inputs are validated. Complete
Decision structural validation and previously retained failures are unchanged.

Host-command, HTTP and computation input-shape errors report the structural
category and schema-owned field hints. Unknown field names, rejected values
and script bodies are not copied into failure metadata or recovery prompts.
For an unrecognized `kind` in a fully tagged union, the hint names the field
and lists its schema-declared tag values. A broad or opaque alternative prevents
that list; the runtime does not guess which operation the persona intended.
The complete rejected response remains retained for explicit inspection; the
diagnostic neither rewrites that response nor executes any of its operations.

When a missing tag prevents choosing a schema variant, response-shape hints
still identify absent members required by every alternative, such as an
operation's `kind`. They do not infer the intended variant or report its
variant-specific fields as required. The original response remains rejected.

The exact native prompt uses the sealed developer-prefix and user-input layout
described above. A request without a reusable-prefix boundary uses one user
input-text message. A fixed JSON-output instruction and the exact requested
reasoning effort are bound to the request. The OpenAI Platform ordinary profile
also offers read-only web search. No previous-response identifier, implicit
conversation, hidden agent history or remote output-token cap is added. The
immutable wire profile fixes method, endpoint, non-secret header policy, message
roles and instructions. Traditional routing uses truthful application identity
and its explicit beta header; mode-specific headers cannot leak into the public
routes.

The Responses stream accepts documented output-text citation annotations,
including annotations emitted after `output_text.done`. Their item, content and
annotation indices are reconciled with the completed content, item and response
snapshots. Conflicting or missing final citations reject the response instead of
silently replacing source metadata. Exact completed annotations remain in the
retained provider items; they are not native file references, executable actions
or verification of the cited material. Their character offsets are not converted
to native-file UTF-8 ranges. No partial text becomes a Decision through an
annotation event.

Web-search action metadata is optional, including on completed items. Either
the item event or the final response can supply it; an omitted field does not
contradict a supplied action, while differing supplied actions or statuses are
rejected. Receipts retain the observed action and the actual search status.
A failed or incomplete search can accompany a complete model answer; it is not
treated as a successful source read. An incomplete model response still cannot
be adopted. Invalid search items report the offending schema field without
copying rejected provider values into ordinary diagnostics. These shapes follow
the [Responses item reference](https://developers.openai.com/api/reference/resources/responses/methods/retrieve).

The saved `output_schema` is the generated native ordinary schema or the
generated strict initialization schema. Its audit digest identifies that response
contract; the serialized provider request binds the actual format.
`ai-personas schema` exposes both ordinary variants, their generated grammars and
the initialization schema. The request audit binds the selected schema or grammar,
tool list and complete body. Recovery verifies that exact body; it cannot
authorize recovery of a request offering remote write or execution tools.
Earlier direct JSON-object admissions retain `{"type":"object"}`; older
admissions and the isolated onboarding echo retain the strict
`{"decision_json":"..."}` carrier. Response decoding follows the exact admitted
format, never a guessed fallback. Direct responses retain their original UTF-8
bytes without reserialization; historical carriers are decoded once. Completion
receipts identify `direct_decision_json_v1` or `decision_json_string_v1`, and the
exact application bytes still receive the same complete parser.

Completion requires the requested carrier: one completed `submit_decision` call,
or one completed assistant output-text message for text-format requests. Custom
calls require stable name and call identity, agreement between input deltas and
complete snapshots, consistent response/model/item identity, a completed terminal
event and clean EOF. Other returned tools, multiple carriers, refusals, malformed
streams, conflicting terminals, trailing errors and incomplete output remain
failures. Commentary can accompany a carrier but never replaces it. Reasoning is
never adopted as a response. OAuth routes may omit the response Content-Type
header; conflicting media types, duplicate headers or encoded bodies remain
invalid under the same SSE validation.

An added, in-progress assistant message may contain either an empty content list
or one empty `output_text` part. Both carry no text; allocating the part early
does not establish completion or change later delta and terminal checks. The
[Responses message schema](https://developers.openai.com/api/reference/resources/responses)
defines the content parts separately from their text. A populated initial part
still fails this collector's incremental-text contract. Added-message shape
diagnostics identify a mismatched role, status or populated content field without
copying its text. An older fieldless diagnostic does not establish which of
those conditions failed.

`keepalive` events may carry only their type and optional sequence/response
identity. They supply no output, usage or completion. The application imposes no
event-count quota or transfer deadline. Sequence and identity checks still apply, and a heartbeat after terminal
completion remains invalid. Unknown event types and heartbeat payloads remain refused.

Cancellation stops local request/stream work; remote cancellation is unconfirmed. Byte counters concern local encoded payloads and delivered response bytes, not TLS overhead, operating-system or HTTP-client buffers, hidden provider context or hard remote token limits. Missing usage counters remain unknown, separately from zero, and charges remain unknown. Provider-reported model identity is evidence of a report, not independent proof of the served model.

Network failures retain an attempt-local `network_diagnostic` when the transport
provides one. It identifies whether the failure occurred while awaiting response
headers or reading the body, the HTTP client's error categories, and any observed
I/O kind and operating-system error number. Error-chain text is fingerprinted;
URLs, credentials and free-form error messages are not copied. Read-only attempt
inspection exposes the retained diagnostic without another model call. Concurrent attempts
use separate capture state. An unavailable diagnostic stays absent, and a category
does not establish the underlying remote cause, cancellation or usage. Dispatch,
launch guards and recovery eligibility are unchanged.

Stream failure diagnostics retain static recognized error types and codes,
including `slow_down` and `server_is_overloaded` described in the
[official rate-limit guidance](https://developers.openai.com/api/docs/guides/rate-limits).
Unknown string labels retain a SHA-256 fingerprint for correlation, alongside
`unrecognized`; their literal labels are not retained. These fingerprints identify
equal labels, not their meaning. A standalone Responses error also retains
`stream_error_diagnostic`: its event byte count/digest and structured explanation,
using the existing HTTP-error credential redaction. Requests containing private
continuation items withhold that explanation. Neither diagnostic authorizes
replay or settles missing usage.

A standalone `error` or `response.error` event can precede `response.created`.
The collector records its sanitized error type/code and fails the attempt with
`provider_error`, without inventing a response ID, completion, usage or output.
If a response is already bound, an explicit conflicting response ID still fails
validation. Frame, sequence, model and post-completion checks also remain in
force. This follows the separate error-event shape in the
[Responses streaming reference](https://developers.openai.com/api/reference/resources/responses/streaming-events).
The original failure that exposed this ordering defect retained only
`event_before_created`; its remote error code cannot be recovered retroactively.
