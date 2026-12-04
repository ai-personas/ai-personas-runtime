# Persona Studio

Persona Studio is a native Rust workspace for Linux and macOS. Open a saved folder or create a society from general character profiles. You can use a saved OpenAI key file, a configured direct provider or a supported Codex account connection.

The workspace library uses the same clean top-bar layout with no left rail and shows the people in each saved persona workspace. Search by workspace or persona name. Graphite is the default appearance. Switch between **Graphite** and **Paper** with the appearance toggle in the top bar of an open workspace, from the library’s appearance control, or in **Workspace settings** (**⌘K** / **Ctrl+K** → **Settings…**). [Workspace library](assets/studio-ui/library.jpg) · [Search by persona](assets/studio-ui/persona-search.jpg) · [Create an ensemble](assets/studio-ui/new-workspace.jpg)

Use **Workspace settings → Appearance & panels → Interface scale** (**⌘K** / **Ctrl+K** → **Settings…**) to adjust zoom. In an open workspace, the right-hand **Focus drawer** stays contextual to the focused item and deep specialist tools open in a resizable floating sheet over the Stage. Scroll within long forms to reach their controls. Persona creation, reasoning settings, delivery review and floating sheets constrain their width after zoom or viewport changes; resizing preserves an open draft. A newly opened review starts at its edition heading rather than another form’s previous scroll position. **Accept delivery** and **Request changes** remain explicit submissions: closing an unsubmitted review records neither. [Dialog implementation](../src/desktop/neural/dialogs.rs)

Choose **Restore archive…** in the workspace library to open a copy of an archived society. Select the archive and a destination parent folder. **Use the folder saved in the archive** keeps the existing project location. For independent work, choose **Use a different project folder** and select an existing folder. Studio shows where it will put the private workspace. Restoring a settled archive preserves its invitations, character history and issued files; it does not copy external project files or start a run. Separate project locations alone do not restrict host command access. [Choosing a project folder in Studio](assets/studio-restore-project.jpg)

Persona Studio opens directly into a single connected **Stage** — with no left navigation rail, no multi-page switching, and [sub-second progressive workspace hydration](#fast-progressive-workspace-open-and-sheet-caching):

- **Top bar (42px)**: Workspace switcher (`▾`), optional work scope filter (`All works (N) ▾`, shown when more than one work exists), unified **Ensemble Pulse** status pill and a single smart transport control (**Run** / **Pause** / **Wake / Resume**, or **Resume** when scheduling is paused), the **Minds** live stream toggle pill (opening the docked **Living Mind Stream Theater**, plus a compact `Syncing history` badge while older events backfill), **⌘K** / **Ctrl+K** **Command & Jump Palette**, **+ Brief**, and the **Graphite** / **Paper** appearance toggle.
- **Central Stage canvas**: Three connected spatial flow lanes linked by live cubic Bézier flow strands (carrying multi-packet kinetic pulses while personas are live) and left-gutter peer collaboration arcs: **01 Personas · Doing Now** (living sigils, live state, streaming draft with phosphor caret, active tool, live command-result badges, docked recipient handoff callout strips, tucked amber `↻` self-iteration loops, stated purpose, or wait reason) ──▶ **02 Shared Work & Outcomes** (work briefs, owned outcomes, verification readiness) ──▶ **03 Deliverables** (filterable delivery stream with owner tint, check badges, and artifact format pills). Illuminated directional peer-handoff arcs highlight the latest inter-persona pass, and hovering or clicking any node illuminates its connected subgraph across all three lanes without leaving the Stage (**Esc** clears focus).
- **Right Focus drawer**: Always contextual to the focused Persona, Work, Outcome, Delivery, Event, or Request — or the **Ensemble Pulse** overview when nothing is focused. Everyday collaboration happens right in place: send messages directly to a persona or work room, inspect a persona’s inline **Living mind** character radar, top drives, and VAD strip (explicitly distinguishing `Baseline` vs. `Contextual` evaluations), review **`LAST RESPONSE & OUTPUT`** (previous response, command stepper, real `stdout`/`stderr`, and `↻ Next Turn`) and **`PASSED WITH PEERS`** directional relays, follow **In-Place Visual Delta Sequences** (chronological before→after change cards and interactive in-place diffs across KiCad PCB/Schematic, JSON/DRC/CSV metrics, images, and code/docs/archives with zero modal popups), jump into **Open Mind Theater**, open delivery artifacts straight into the native file viewer, **Accept** or **Return…** deliveries inline, and reply directly to human requests.
- **Floating deep-tool sheets**: Specialist tools (**Activity board**, **Delivery desk**, **Persona profile**, **Character Lab**, **Character Atlas**, **Responsibilities**, **Agreement book**, **Files**, **Usage**, and **Request**) open in a floating sheet over the Stage from the Focus drawer or **⌘K** / **Ctrl+K**, and return to the exact same Stage and Focus when closed. **Delivery desk** and **Files** use the [canvas-first minimal-chrome layout](#canvas-first-minimal-chrome-viewers) — a unified `34px` header, `Ctrl+B` collapsible sidebar / `36px` icon rail, and an edge-to-edge live preview stage occupying 85–92% of the sheet (powered by the unified [multi-renderer file architecture](#extensible-multi-renderer-file-architecture), including the pure-Rust **KiCad Vector Canvas**, **SPICE Circuit Topology**, standalone Gerber/Excellon rendering via Gerbonara/gerbv, and multi-layer CAM overlay for ZIP archives) alongside tabbed **Use & limits**, **Checks & reviews**, and **Provenance & manifest** details. **Character Lab** and **Character Atlas** keep full 12-axis character compasses (including a superimposed ensemble compass and divergence spread in **Character Atlas**), appraisal provenance, revisions, comparisons, and life history.
- **Living Mind Stream Theater** *(collapsible, docked above the bottom dock)*: Toggled from the top-bar **Minds** pill or **Open Mind Theater** in the Focus drawer; streams real-time `reply_draft` tokens, neural cadence waveforms, execution phases, contextual appraisal stances, and VAD weather side by side across the active ensemble. See [Living Mind Stream](#living-mind-stream).
- **Inline Needs-you strip**: Appears directly above the bottom dock only when human-blocking items exist (open requests, paused controls, or complete deliveries awaiting sign-off), staying completely silent (0px) while the ensemble runs cleanly (when the workspace is idle with unreviewed partial deliveries, a compact quiet bar offers a one-click jump to review them).
- **Always-Live Bottom Stream & Visual Delta Dock**: Open by default on startup, replacing the static activity log with four live tabs — **Live & Changes**, **Flow & Outputs**, **Delta Sequence**, and **Raw Log** (which retains the persona-colored density scrubber, **All** / **Dialogue** / **Deliveries** / **Tools** / **Outcomes** / **Only focus** filters, and **Bookkeeping** toggle). See [Always-Live Bottom Stream and Visual Delta Dock](#always-live-bottom-stream-and-visual-delta-dock) and [Live Responses, Command Outputs, and Inter-Persona Flow](#live-responses-command-outputs-and-inter-persona-flow).

Click any persona in **01 Personas · Doing Now** (or jump via **⌘K** / **Ctrl+K**) to focus them in the right Focus drawer and open **Profile ↗** or **Character Lab ↗** when needed. A live indicator on the sigil marks a currently observed worker. **Run** in the top bar (or **⌘K** → **Run workspace**) listens across existing activities and picks up new invitations. You can also open Studio while a terminal or another window owns the run; the Ensemble Pulse and Stage show which personas are actually working. **Pause** holds global scheduling while calls already in flight settle, and **⌘K** → **Finish run** lets already admitted work settle and releases that run. A workspace can keep listening while its personas wait for their chosen events or times.

### Living Mind Stream

Every live telemetry instrument on the Stage and inside the docked **Living Mind Stream Theater** is driven strictly from live runtime state (`StageModel` and `neural::live::Progress`), never synthetic animations. Click the top-bar **Minds** pill (which displays live worker counts and aggregate throughput such as `2 live · 1.4 KB/s` while active, or a static 3-bar cadence mark when quiet) or choose **Open Mind Theater** in the right Focus drawer to open the collapsible Theater band docked above the Activity timeline. Switch between the `Compact ▾` (`196px`) and `Theater ▴` (`340px`) presets (resizable `164px–420px`), and filter between `All (N)` and `Live (N)` when only a subset of personas are active. [Living Mind Stream implementation](../src/desktop/neural/stage/stream.rs)

- **Live streaming `reply_draft` tokens with phosphor caret**: As public reply text arrives from a provider, tokens stream live into persona cards in **01 Personas · Doing Now**, the focused persona’s Focus drawer, and auto-scrolling Theater draft wells, tailed by a breathing phosphor caret (`▍`). Previews respect the runtime’s 2,048-byte UTF-8 draft cap (**Beginning only** when truncated) and clear cleanly once the decision settles into the timeline.
- **Real-time neural cadence waveform (`stream_bytes`)**: Each persona maintains a 28-sample rolling velocity ring buffer (`0.5 s` cadence intervals) computed directly from `stream_bytes` deltas on the active call, rendering a live bar waveform and smoothed bytes/sec throughput readout (`B/s` or `KB/s`).
- **4-stage mind phase stepper**: Each card maps the persona’s live runtime stage directly onto a 4-stage stepper — **Appraise** (`appraisal`) → **Reason** (`ordinary` reasoning before public draft) → **Tool** (foreground tool execution, paired with the active tool and recent tool trail) → **Compose** (active public `reply_draft` streaming).
- **Live contextual appraisal thought & VAD weather**: When a persona is between public drafts or settled, their Theater card presents their current intention alongside their recorded appraisal stance explicitly badged by provenance (**Contextual appraisal**, **Baseline only**, or **Pending**), anchored by a **Live Mind Weather** footer showing Valence / Arousal / Dominance (VAD) micro-gauges and top shifting drives.
- **Multi-packet flow strands**: Cubic Bézier strands linking **01 Personas · Doing Now** ──▶ **02 Shared Work & Outcomes** ──▶ **03 Deliverables** carry staggered luminous pulse packets (a crisp leading orb with two trailing glow halos) along live connections, settling back to calm static lines as soon as work pauses or completes.
- **Strict `0.0 Hz` idle discipline**: Live animation (`~30 fps` / `33 ms` repaint cadence) runs *only* while at least one persona is actively working or within the `1.6 s` post-stream settling decay (`StreamMonitorState::is_animating`). On quiet workspaces, `record_sample` performs zero per-frame work and the Stage requests **0.0 Hz** idle repaints.

#### Always-Live Bottom Stream and Visual Delta Dock

Replacing the old static bottom activity log, the bottom dock opens **live by default** on startup (in `Ticker`, `Docked`, or `Expanded` in-place Stage postures) so live persona telemetry, real command outputs, inter-persona relays, and chronological file changes remain visible without leaving the Stage ([`delta/mod.rs`](../src/desktop/delta/mod.rs), [`delta/ui.rs`](../src/desktop/delta/ui.rs), [`stage/stream.rs`](../src/desktop/neural/stage/stream.rs)):

- **Four dock modes**: Switch cleanly between **Live & Changes** (upgraded Mind Cards paired with recent visual change specimen cards), **Flow & Outputs** (data-grounded signal-flow relay ribbon/diagram and lazy-hydrated command terminal inspector), **Delta Sequence** (chronological workspace-wide before→after visual diff stream), and **Raw Log** (the unified virtualized event stream with its persona-colored density scrubber, **All** / **Dialogue** / **Deliveries** / **Tools** / **Outcomes** / **Only focus** filters, and **Bookkeeping** toggle).
- **In-Place Stage & Focus Drawer Visual Delta Sequences**: Persona cards in **01 Personas · Doing Now** show miniature visual delta thumbnails of recent file mutations, while focusing any persona opens their chronological **Visual Delta Sequence** directly in the right Focus drawer — with **zero modal popups**. The underlying [`FileRevisionLedger`](../src/desktop/delta/ledger.rs) publishes the newest `≤ 150` revisions in `< 40 ms` using deterministic IDs and backfills older history off-thread.
- **Format-aware visual diff engines** (computed off-thread with a strict stat-before-read guard and per-format byte caps):
  - **KiCad PCB & Schematic overlays** ([`kicad/diff.rs`](../src/desktop/renderers/kicad/diff.rs)): Interactive `Composite`, `Wipe`, and `Blink` overlays highlighting added, removed, and moved tracks, vias, footprints, zones, symbols, wires, and labels.
  - **Structured metric shifts**: Before→after numeric and percentage delta tables for JSON, JSONL, CSV/TSV, YAML, TOML, XML, and KiCad DRC/ERC `.rpt` reports.
  - **Image comparisons**: Interactive `Wipe` slider, pixel-change `Heatmap` (with changed-region bounding box), and `SideBySide` views for raster and SVG assets.
  - **Code, document & archive diffs**: Syntax-aware unified Myers hunks with changed-symbol summaries, Markdown/Notebook section diffs, and archive member add/remove/modify inventories.

#### Live Responses, Command Outputs, and Inter-Persona Flow

All response previews, terminal outputs, and handoff visuals across the Stage, Focus drawer, and bottom dock are driven directly from retained runtime records (`invocations`, `versions(kind='command_run')`, live `outbox`, and `events` via [`flow/mod.rs`](../src/desktop/flow/mod.rs) and [`flow/ledger.rs`](../src/desktop/flow/ledger.rs)) — 100% data-grounded, in-place, WAL-safe, and strictly **0.0 Hz** at idle:

- **Upgraded `Live & Changes` Mind Cards** ([`stage/stream.rs`](../src/desktop/neural/stage/stream.rs)): Each persona’s card shows either their live streaming `reply_draft` with phosphor caret (`▍`) or their real previous accepted response (`reply` / `work.reason` + `continuation` detail), a real command & `stdout`/`stderr` terminal strip (`$ cmd`, `✓ 0` / `✗ N` or live status badge, elapsed time, and real output tail, switchable with `Δ` visual file changes), and clickable `→ Peer` / `↻ Self` (`→ Team`, `→ You`) passing pills that open that exact relay in **Flow & Outputs**.
- **`Flow & Outputs` tab**: Filter relays by **All**, **Commands**, **Passing**, **Responses**, or **Reviews**, switch between chronological baton order (`Chrono →`) and newest-first (`Newest ▾`), toggle **Follow live**, or fetch earlier history via **Load older**.
  - **`Docked`** posture shows a horizontal relay ribbon across recent commands and inter-persona handoffs.
  - **`Expanded`** posture replaces the central Stage in place with a **Signal-Flow Relay Diagram** paired with a full lazy-hydrated `stdout`/`stderr` terminal inspector (**Combined** / **Stdout** / **Stderr**, backed by a bounded `16 MiB` / `128`-entry UI-thread LRU `FlowDetailCache`) and a deterministic **`↻ Consumed by Next Turn`** callout linking each command output to the next accepted turn of that persona whose participation cursor consumed its `tool_result` event.
- **Stage Canvas flow & execution cues** ([`stage/canvas.rs`](../src/desktop/neural/stage/canvas.rs)):
  - Persona cards in **01 Personas · Doing Now** display clickable live command-result badges (`$ program`, `RUN` / exit code / `TIMEOUT` / `STOP`, and real output tail) that jump directly to the command in **Flow & Outputs**.
  - Left-gutter peer collaboration arcs illuminate the hottest directional handoff with a sender origin dot, directional recipient arrowhead, and live kinetic spark (only while animating), paired with a zero-overlap docked recipient callout strip (`← Sender · "…"`) on the recipient’s card.
  - When a persona feeds command or tool outputs back into consecutive turns, a tucked amber `↻` self-iteration loop nests cleanly inside the left-gutter peer arcs alongside a `↻ N` streak badge in the card header.
- **Focus Drawer flow & output cards** ([`stage/drawer.rs`](../src/desktop/neural/stage/drawer.rs)): Focusing any persona shows **`LAST RESPONSE & OUTPUT`** (their previous accepted response, a command stepper across recent runs, real `stdout`/`stderr` streams, and the `↻ Next Turn` link) and **`PASSED WITH PEERS`** (a directional relay ledger filterable by **All**, **Sent**, **Recv**, and **SelfLoop**).
- **Command Palette shortcuts**: Press **⌘K** / **Ctrl+K** and run **`Flow & Outputs dock`** to open the docked relay ribbon or **`Expand Flow & Outputs`** to toggle the full in-place Signal-Flow Relay Diagram.

To change the reasoning connection of a saved workspace, open **Workspace settings → Model connection** (**⌘K** / **Ctrl+K** → **Settings…**). **Current ensemble** shows each persona’s connection, model and effort. Finish any active run, then choose the connection for future calls:

- **OpenAI API key → Use key file** selects a private text key or a Studio credential file. If the workspace previously used a key file, Studio offers that path. The workspace retains a path and a fingerprint, not the key. [Native switch and direct Platform receipts](studio-platform-return.md)
- **Codex login → Use Codex login** uses the signed-in account for authentication. The runtime makes inference calls directly on either connection. [Two personas working through Codex login](assets/studio-workspace-connection.jpg)

Switching preserves the personas' numerical characters, models, reasoning efforts and existing activities. It does not start inference. Choose **Run** in the top bar (or **⌘K** → **Run workspace**) when ready; if a provider error paused a persona, choose **Resume** in the inline Needs-you strip or on that persona in the Focus drawer to make it eligible again.

The equivalent terminal commands are:

```sh
ai-personas --state-root "$workspace" neural connect-platform --platform-key-file "$key_file"
ai-personas --state-root "$workspace" neural connect-codex --codex-executable "$codex" --host-home "$HOME" --codex-home "${CODEX_HOME:-$HOME/.codex}"
```

If a model call fails, open **Provider receipt** in its timeline entry. Studio names the connection when the provider reports insufficient quota or an overloaded server. If a new assistant message failed a role, status or initial-content check, the [timeline identifies the check and its stream event](assets/studio-atx-four-stream-diagnostic.jpg). A runtime-paused persona’s **Receipt** (in the **Activity board** floating sheet) opens its last failed call directly. **Resume** in the inline Needs-you strip or Focus drawer (or **Enable** in the Activity board) allows an existing listener to schedule that persona’s eligible work again. If there is no listener, choose **Run** in the top bar. The other personas keep their chosen waits and stops.

A narrowly recognized temporary overloaded-server stream error can instead schedule **fresh inference** automatically, provided no complete decision, adopted state or operations exist for that failed call and its retained bindings are valid. The first delay is five seconds; consecutive eligible failures increase the delay up to sixty seconds, without an application retry quota. Scheduling still respects current authority, explicit stops and controls. This does **not** replay the failed call’s operations, confirm remote termination or prove zero charges. Completed responses, comparison probes and other failure classes are not covered by this recovery path; inspect their receipts rather than assuming every provider error will retry. [Persisted recovery safeguards](../src/neural/recovery.rs)

To check which reasoning model each persona is using, focus the persona on the Stage or open the **Activity board** floating sheet (**Live stream → Ensemble & tools**) during an ordinary or initialization call. The model, effort and connection are the selection from that call’s persona revision, not proof of what the provider served. After calls return, open **Usage** (**⌘K** / **Ctrl+K** → **Usage & tokens**) and choose **Selected activity → Reasoning receipts**. Each row groups one persona’s accepted decisions by transport and provider-reported model and effort; **Receipt ↗** opens the exact receipt of the most recently prepared matching call. Choose **Refresh** for later decisions. Missing reports stay unreported. Pending calls, rejections and comparison arms are not counted as accepted decisions; the full call list remains below.

When a persona chooses a foreground local command, their card in **01 Personas · Doing Now**, their Focus drawer, **Persona profile**, and **Activity board → Live stream → Ensemble & tools** show the requested program, directory and optional process deadline. **Decision accepted … ago** opens the choice that requested the command. This time starts at decision acceptance; a process can launch later. The persona’s next decision waits for the command, while peers remain eligible for other work. **Last tool** distinguishes a cancellation from a selected deadline that elapsed. Open the link for the program’s exact receipt. [Mara’s cancelled tool and Tess’s provider hold in Studio](assets/studio-atx-four-command-stop.jpg)

Click **+ Brief** in the top bar (or open **⌘K** / **Ctrl+K** → **New brief…** or **New conversation…**), describe the result or topic, attach any source files and select invitees by name. **Invite & run workspace** records the invitation and starts a workspace listener. **Save without starting** records it for later. A listening workspace offers **Send invitations**. When scheduling is paused, **Queue invitations** preserves the pause. A persona can continue on other work while a physical request awaits a response. [The invitation desk](assets/studio-fieldwork-invitation.png)

Under **Invite personas**, search by name, ID or words in a starting profile. **Select matches** adds the people shown to the invitation; **Select all** adds everyone currently listed when there is no filter. The **To** line beside the sending controls shows the current selection even when a long brief has scrolled the roster away. Hover over the names for the full list and IDs, or choose **Edit invitees…** to jump to the search field. Changing the filter keeps everyone you already chose. Each invitee decides whether to participate. [Four-person invitation in Studio](assets/studio-atx-four-invitation.jpg) · [Addressing a long brief in a compact window](assets/studio-compact-invitation-address.png)

To inspect work before a package is issued, focus the work on the Stage, open **Activity board ↗ → Live stream**, and select **Files & deliveries** in the timeline. A command that saved named outputs has a **Captured files** list. Click a filename to open the bytes captured by that run; **Save file…** exports that version, even if the shared project has since changed. These working files are separate from the persona’s library assets and issued packages. [Noor’s captured connector map](assets/studio-atx-four-working-capture.jpg)

Peer collaboration arcs appear directly along the left gutter of **01 Personas · Doing Now**, and live cubic Bézier flow strands link personas to shared works, owned outcomes, and deliverables across all three Stage lanes. Hovering or clicking any persona, work, outcome, or delivery illuminates its connected subgraph without leaving the Stage (**Esc** clears focus). When more than one work exists, use the top-bar work scope filter (`All works (N) ▾`) to narrow the Stage and bottom timeline to a single activity. Named humans appear under their own names; **Workspace inbox** is the shared requester address, not a private mailbox, and a role declaration appears as a shared post rather than a message received by a particular persona. [Five personas across a workspace](assets/studio-ui/society/workspace.jpg) · [Find an activity by participant](assets/studio-ui/society/activities.jpg)

For deeper pairwise exchange records, focus a persona and open **Profile ↗ → Correspondence** (or open **Activity board ↗** and expand **Collaboration map** under **Brief & files**). Select a connection between two people to read their exchange, newest first, inspect a recorded reply, saved file or issued package, or open its numbered event. Closing the floating sheet returns to the exact same Stage and Focus. [Bell and Arden’s exchange](assets/studio-ui/society/exchanges.jpg) · [Compact society view](assets/studio-ui/society/compact.jpg)

Use the collapsible bottom **Activity timeline & scrubber** to move through workspace history directly on the Stage. Its persona-colored density scrubber shows activity bursts over time; click the scrubber to jump to a point in the stream, or filter rows with **All**, **Dialogue**, **Deliveries**, **Tools**, **Outcomes**, **Only focus** (focus-only), and **Bookkeeping**. Clicking any timeline row focuses that event in the right Focus drawer and highlights its actor and work on the Stage. [An activity at a held point in time](assets/studio-ui/society/history.jpg)

In **01 Personas · Doing Now**, each persona card pairs a living sigil and live state with their streaming draft, active tool, stated purpose, or wait reason. Clicking a persona focuses them in the right **Focus drawer** — showing inline status, direct messaging, their **Living mind** character radar/drives/VAD (`Baseline` vs. `Contextual`), owned outcomes, deliveries, and collaborators — while clearing focus (**Esc** or `×`) returns the drawer to the **Ensemble Pulse** overview with active personas, waiting reasons, and latest team dialogue. [Workspace overview](assets/studio-ui/ensemble.jpg) · [Persona profile](assets/studio-ui/profile.jpg) · [Compact workspace](assets/studio-ui/compact.jpg) · [Paper appearance](assets/studio-ui/ensemble-paper.jpg)

Press **Ctrl+K** on Linux or **⌘K** on macOS (or click **Jump or command…** in the top bar) to open the **Command & Jump Palette**: jump directly to any persona, work, outcome, delivery, or urgent need (setting Focus), or run workspace commands (`New brief…`, `Amend active brief…`, `New conversation…`, `New persona…`, `Search workspace text…`, `Run workspace`, `Finish run`, `Pause scheduling`, `Resume waiting personas…`, `Live & Changes dock`, `Flow & Outputs dock`, `Expand Flow & Outputs`, `Visual Delta Sequence`, `Expand Visual Delta Stage`, `Raw Activity Log`, `Files & artifacts`, `File viewer…`, `Character Atlas`, `Usage & tokens`, `Settings…`, `Switch workspace…`, `Operator desk…`, `Toggle theme`). For full-text workspace search (**Find…**), press **Ctrl+F** on Linux or **⌘F** on macOS (or choose **⌘K** → **Search workspace text…**). Search by person, activity title, filename, task role, or exact reference. To [open a numbered event](#open-a-numbered-event), leave **All** selected and enter its `#number`. A delivery can also match the name of a file it contains. Use the type filters to narrow the list, then click a result or press the arrow keys and **Enter**. File results identify the revision that will open. **Esc** returns to what you were doing. In small windows or at high interface scale, scroll the results body to reach paging controls; the query and **Close** remain visible. Changing the query or using the arrow keys returns the results body to its top. [Finding an issued package](assets/studio-workspace-find.png)

Direct messaging works right from the Stage: focus any persona or work to type in the right **Focus drawer** composer and press **Send** while continuing to watch the Stage update live, or click **↗** beside the inline composer to open the full multi-attachment composer in the **Activity board** floating sheet (**Live stream**). Focusing a delivery in **03 Deliverables** puts its files, declared scope, check badges, remaining work, and inline **Accept** / **Return…** controls in the Focus drawer (with **Delivery desk & previews ↗** for the full split-pane desk). Clicking an urgent request in the inline **Needs-you strip** focuses it in the Focus drawer to reply directly or open **Full request options ↗** in the **Request** floating sheet. [Writing to Inez while Rowan works](assets/studio-overview-message.png)

Click a delivery in **03 Deliverables** on the Stage (or jump via **⌘K**) to inspect what its author produced. The right Focus drawer lists the author’s supported use, check status, remaining items, and clickable artifacts that open directly in the native file viewer; choose **Delivery desk & previews ↗** to open the full split-pane **Delivery desk** floating sheet. The file list includes exact revisions, contributors and qualifications. **Open full file** opens the selected revision, and **Back to delivery** returns to its package with that file selected. [Recorded prototype delivery](assets/studio-booklight-live.gif)

When a message links a specific file or package revision, click the **File · v1** or **Package · v1** row below it. The number is the edition named in the message. File links open the retained bytes and **Save file…** keeps that version, even after another file has been saved under the same name. Package links open the issued edition. These actions are available in previews as well as full conversations. [Anya’s reply with her shop ZIP](assets/studio-reply-file-link.jpg)

If the persona issued one ZIP, **Save original ZIP…** in the delivery heading gives you that archive byte for byte. A one-file edition of another type offers **Save original file…**. For several files, **Save files ZIP…** collects them at their issued paths. To take just one form or drawing from a larger edition, select it in **File preview** and choose **Save this file…**.

Before using an older edition, check **After this edition was issued** under the heading. **Read finding** opens the criterion, verdict, reviewer’s words and cited evidence. Click a later edition’s title to open the package whose issuer named this one as evidence or a review input. A citation need not be a correction. The **After issue ↓** link jumps there on a small screen; **Later concern ↓** means a verified finding on the displayed page raises a concern. Neither link changes the original claim, ZIP or operator disposition. A persona’s finding is checked against its accepted decision. An operator’s finding is checked against the exact record named by its public notice; the displayed operator name is attribution, not identity authentication. See [where to go from Arden’s first intake kit](../examples/ec1-energy-control/intake/#starting-from-the-first-kit-in-studio).

If an edition contains a ZIP, **Compare ZIPs…** in its heading lets you pick a ZIP in that edition and a baseline ZIP from the issued files. The filenames can differ. Studio checks both issue records and reads the actual archives without unpacking them onto disk. Open **Use & limits** on either side to read that issuer’s supported use and outstanding work separately from the exact file revision’s qualifications. Two editions of the same bytes can make different claims. It compares uncompressed regular file contents at the same case-sensitive path; expand a difference for both sizes and SHA-256 values. When the wrappers differ, **Align enclosing folders…** lets you explicitly choose an enclosing folder on each side (CLI: `--baseline-root 'old/folder/' --selected-root 'new/folder/'`). Only prefixes containing **all** regular files on their side are offered. The initial comparison always uses the original paths. Prefixes and original paths remain visible after alignment. A change of packaging or PDF metadata is not necessarily a change of design. Directory entries, permission and time metadata, nested contents and inferred renames are not compared. This is a read-only operator inspection, not a review sent to the personas. The same report is available offline with `neural compare-issued-zips BASELINE_EDITION BASELINE_ASSET EDITION ASSET` using exact references.

For a shop return or an independent check, choose **New brief from edition…** in the delivery heading. Describe what you need, attach any measurements, and choose who to invite. **Briefs from this edition** opens the resulting activities; each **Intake record → Starting edition** links back. The issuer’s previous participation keeps its own stopping decision. Personas can also supply `from_edition` when they originate a `work.request`.

For a persona-to-persona request, open the work’s **Activity board** floating sheet (**Brief & files → Activity thread → Brief receipts**). The sender’s **Requesting choice** and each invitee’s **Receiving choice** open their decision journals at those exact choices. A receiving choice appears when an accepted input contains both the founding invitation and the brief, including its linked edition. The panel also links to the starting edition. Invitation responses and later returns appear separately under **Correspondence**. [See Cleo’s brief arrive on Arden’s desk](assets/studio-brief-receipts.jpg).

For an archive of several editions, open **Files** (**⌘K** / **Ctrl+K** → **Files & artifacts**) and choose **Export deliveries…**. It shows which activity you are exporting (or the whole workspace if none is selected). Expand the edition count to inspect the exact titles and revisions before saving. Each gets a separate folder with a shared `manifest.json`. If the selection changes while the dialog is open, reopen it to inspect the new list. If a listed edition cannot be matched to its issuing decision and publication, no collection is saved. An empty selection does not create a package. Export verifies the records and file bytes, not whether the design works. To send one edition to a recipient, open that edition instead.

**Save handoff… → Shareable ZIP** includes the printable delivery sheet. The recipient unpacks it and opens `Delivery.html` for the brief at issue, supported use, limitations and file list. **Edition notes at export** links to verified findings and later editions that cite this one. A concern on the selected edition gets a direct link; a proposed-set review is labeled separately. Read the later issuer’s own supported use and remaining work, and paste **Edition to find** into Studio’s **Find…** (**⌘F** / **Ctrl+F**) to get that separate delivery. `Files.zip` beside the sheet still holds only the originally selected files. **After this edition was issued → Save with edition notes…** opens the same handoff dialog. Choose **Folder** for the same contents already unpacked. [Rowan’s circuit handoff in Studio](assets/studio-delivery.png)

When the issuer prepares **Dispatch slips**, each recipient has their own instructions and file selection. Choose a recipient and click a filename to preview its exact edition. **Copy instructions** copies the issuer’s wording; **Open at issue** shows what the issuer recorded then. A later check or review does not rewrite the slip; read that finding separately. Long selections have pages, but saving includes the entire slip, not just the visible page. **Save original file…** copies a single file byte for byte, including a ZIP meant for direct upload. **Save selected files ZIP…** keeps the listed files at their issued paths, without adding the rest of the delivery. Both actions save locally; neither sends anything, places an order nor answers a request. The slips also appear on the printable handoff sheet.

### Read the layers of a DXF drawing

Open a `.dxf` from the brief, an archive member or **File viewer → Open by path…**. **Drawing** fits the modelspace view to the screen. Circles from different layers can look identical there. Choose **Layer register** to see the layer names, on/off/frozen status, and counts by entity type. Empty declared layers are listed too. Select a layer, then pick a circle by number or click a ring on that layer. Its centre is in world coordinates; radius and diameter are in drawing units. **Copy circle dimensions** includes the source filename, SHA-256, layer, decoded handle, units, centre, normal, radius and diameter. It does not save a new drawing.

![Studio layer register with the right-hand blind-feature circle selected in the issued DXF](assets/studio-dxf-layer-register.jpg)

For the [disc overlay](../examples/exodus-design-room/overlay/), choose `BLIND`: the two circles have centres at X −60 and +60 mm, Y 0, and diameter 6.3 mm. `THRU` has eleven other circles. These are the author’s layer names, **not inferred operations or depths**. The plan shows only XY-parallel circles, +X right and +Y up, with other layers dimmed. For an oblique circle, inspect its world centre and normal rather than reading a false XY ring. The plan is not a drawing sheet or a scale gauge.

The register reports direct modelspace entities, not expanded block contents or paperspace. Missing layer declarations and missing or unrecognized `$INSUNITS` remain explicit; no units are inferred from the drawing’s subject. Handles are the DXF reader’s identifiers and may be assigned when a file omits them. Above 1,024 rings the plan gives way to the selector; above 2,048 layers or 8,192 direct circles the register reports its preview limit. A register error leaves a successful fitted drawing and the original file available. A converted DWG does not acquire an original-DXF register.

### Find a member’s bytes under another name

In a delivery, choose **Compare ZIPs…**, select a baseline and **Compare member bytes**. Find the path, expand its row, then choose **Locate these bytes in selected ZIP →** (or the reverse). The lookup checks **all** regular files in the other ZIP by uncompressed length and SHA-256, even if you filtered the differences or aligned enclosing folders. It reports the original case-sensitive paths, including all duplicates. The badge separately tells you whether the original path is absent, unchanged or now contains different bytes.

![Studio locates the original pickup guide in the combined issue while identifying the changed version at its old path](assets/studio-member-lookup.jpg)

In the [four-person design room](../examples/exodus-design-room/), the older 5,037-byte guide occurs at `generator/BUILD.md` among 129 checked files. **Inspect source** opens Eli’s guide; **Inspect 5043 bytes there** opens the changed guide at the same name in Ravi’s issue. Clicking **generator/BUILD.md** opens the byte match in Ravi’s issue. **Save member…** saves just that file. **Back to member lookup** checks both editions again; **This member’s delivery** opens the delivery that actually supplied the file you’re viewing. None of this sends feedback, proves a rename, or changes an issue.

Offline, append `locate baseline 'FULL/Original/path'` or `locate selected 'FULL/Original/path'` to `neural compare-issued-zips BASELINE_EDITION BASELINE_ASSET EDITION ASSET`. Use `--offset` and `--page-size` after the lookup path to page through matches. `at_original_path` is the fingerprint on the other side or `null`; `paths` contains matching original names, not file bodies. A [persona’s registered-file lookup](editable-persona-models.md#comparing-registered-zips) does not by itself establish that either file was issued.

### Working under another operator name

Press **⌘K** / **Ctrl+K** and choose **Operator desk…** (or open **Workspace settings** via **⌘K** → **Settings…** and choose **Open another desk…**). Enter the other name and choose **Open desk**. Check the name and workspace in the new window’s title before writing. Both windows see the same published work. Each keeps its own unsent messages, forms and attachment selections; switch back to the **original window** to finish a draft. Closing a window is not a way to save its drafts. If the request changed while you were away, review the new edition before sending. [Opening a second desk in Studio](assets/studio-operator-desk.jpg)

Opening a desk does not invite anyone, start a run, grant access rights or assign work. The name attributes actions; it is not a sign-in. Keep any running window open. Use a separate role declaration if you want to take responsibility:

Focus the work on the Stage, open **Responsibilities ↗** in the Focus drawer (or click **Responsibilities** inside the **Activity board** floating sheet), and use **Choose my part…** to own the task's follow-through or describe your contribution under your current operator name. No persona needs to request it first. One human can own the task; others can contribute independently. **Edit my part…** updates the scope or leaves the role. These named local roles are not user authentication, a change to the original brief, or control of any persona. They do not take an outside step or accept a delivery. Ending the activity closes its roles; reopening does not sign anyone up again. [See two declarations and the receiving card made for those people](../examples/ec1-energy-control/#when-two-humans-choose-to-help).

#### Keep a role note when the task changes

In **Edit my part…**, **Draft basis** identifies the brief and your own role edition when you started writing. If the brief changes, expand **Read current terms** to see the original request, amendments and attached files. **← Responsibility board** brings you back from a file or starting edition with your wording intact. If your role was updated under the same operator name, compare **Role edition** with **Current role**.

Choose **Use current terms for this draft** only if you want to carry your selected role and note forward. That button does not declare a role. **Save my part** (or **Leave this role**) files it against those terms. If another person owns the task, you can offer a contribution but cannot take over their role. **Discard draft** drops the unsent wording, not an existing declaration.

While a save is pending, you can read another task or keep writing. A refusal keeps the note; a confirmation applies to the wording submitted, not to later edits. Return to the same task in the same window to continue. Closing the window discards its unsent drafts. A successful save is not evidence that a persona saw the declaration; use **Who received this?** for that separate question.

#### Find and follow through on your part

To return to your own declared roles across the workspace, open **Find…** (**⌘F** / **Ctrl+F** or **⌘K** → **Search workspace text…**) and filter by **Task roles** to search by operator name, scope, or reference, or focus a work in **02 Shared Work & Outcomes** and open **Responsibilities ↗** in the Focus drawer. The **Responsibilities** sheet lists current human task roles alongside active outside steps you hold (sending an observation, owning the task or being named in the instructions does not make you the holder). Active outside steps awaiting human action also appear in the inline **Needs-you strip** above the timeline.

To return a check you actually performed, focus the edition in **03 Deliverables**, open **Delivery desk & previews ↗**, and choose **Checks & reviews → Decisions & findings… → Write review…** (or open **Files → Package reviews…** via **⌘K** → **Files & artifacts**). Enter the criterion, verdict and observations. **Cite my role declaration** is optional; it cites your stated scope, not proof of fulfillment. **Attach files…** includes your own evidence under its original name. Publish once. Readers can choose **Read finding → Save original…** on the edition; saving checks the publication, filename and bytes again and won’t overwrite an existing file. A full handoff lists these files, but does not add them to the issuer’s ZIP. [Bench desk’s digital observations and Lumen’s subsequent register](../examples/ec1-energy-control/inspection/register/).

In the **Responsibilities** floating sheet (**Responsibilities ↗** from a focused work in the Focus drawer), **Who received this?** shows accepted decisions whose inputs actually contained that exact active-role entry. Open the declaration, its brief, the supplied input or the persona’s decision. Editing a role does not give the new wording receipts from an older revision. An empty list is not a refusal; a persona may already have a call in flight or have stopped. This inspection does not send another message or run anyone. [See which six of Noor’s nine decisions received the bench contribution](../examples/ec1-energy-control/inspection/#finding-my-part-in-studio).

**Receiving checks** shows who tried the files, the intended use, the recipient, how many files were staged and what the program returned. New runs distinguish the ordinary **Local toolchain** from a [configured receiving toolchain](editable-persona-models.md#local-and-receiving-toolchains) with its own installed programs. **Inspect run** shows the executable or launcher, arguments, exact files, missing outputs and diagnostics. A persona can choose the whole delivery or a particular dispatch slip. A single-file slip arrives under the downloaded filename. A ZIP supplied as a file still needs to be unpacked if the intended use requires its contents. A colleague can check the edition from a different activity and the issuer gets the result. **Open at issue** preserves the author’s original list alongside subsequent observations. [Two observed handoffs](receiving-checks.md)

Expand **Issue & check** to open the issuer’s choice or the checker’s choice by name. If the receiver worked in another activity, **Receiving activity ↗** takes you to their conversation and note. These links work after both people have stopped.

To brief one outside contributor, select their **Dispatch slip → Save recipient packet…**. After unpacking the ZIP, they open `Dispatch.html` for their instructions, supported use and remaining items. The links open their exact files under `Files/`, even if one of those files is itself a shop ZIP. If there are later published records, the slip flags them and points to the full handoff; it does not copy the review text, later issuer’s directions or other recipients’ slips and files. For direct machine input, **Save original file…** still takes the issued file alone.

Expand **Earlier receiving runs** to see what happened before this edition was issued. **Complete set of issued files** finds full-edition runs on the identical revisions at their original paths. If a colleague handed on one file alongside new material, choose its path instead. Studio shows earlier runs that actually staged that exact revision, including its path on a dispatch slip. A run on one file is not a check of the new set or instructions. Open the earlier issue, checking choice or observation to see what the person tried; staging and exit status alone do not show that a program tested a file. [Earlier checks on Cleo’s reissued ZIP](assets/studio-earlier-file-checks.jpg)

In the **Delivery desk** floating sheet (**File preview**), expand **Verified file identity** to see the edition, issuing decision, original content revision and writing decision, size and SHA-256. Selecting a ZIP member also shows its path and digest. A byte match alone does not establish that a persona wrote or issued the file. If a required decision or the original bytes cannot be verified, preview and save report the problem rather than loading a current workspace file. Full-file viewing from a package, attachment saves, dispatches, handoffs and collection exports use the selected edition. A separately opened library file makes no such issue claim. [Four-person receiving example](../examples/ec1-energy-control/intake/).

When a persona includes a ZIP intended for direct upload, select it in **File preview**. **Inside this archive** opens its original folder structure; select folders to descend, **Up** for the parent or **Package folders** for the root. Search across folders by path, or page within the current folder. File sizes are uncompressed sizes. Select a member to inspect its contents directly inside the exact issued ZIP. Media, workbooks, models and unfamiliar binaries use Studio’s file renderers. **Inspect selected file** opens the member in the full viewer. **← Archive contents** returns to the same folder, filter and page. **Save this ZIP unchanged…** saves the original archive, even while a member is open. [Linden’s board-shop ZIP](assets/studio-fieldwork-archive.png) · [An issued MIDI file rendered on its delivery page](assets/studio-ui/files/inline-delivery.jpg)

To take just one entry, select it and choose **Save selected file…**. The save dialog names both the entry and its enclosing issued ZIP. It suggests the entry’s filename and saves its complete original bytes, including for formats without an inline preview. Python and other common source files open as text; inspecting or saving a script does not run it.

If you browse a second archive inside the delivery preview, the inner filename appears above **← Back to archive**. **Save member…** takes that entry; **Inspect member ↗** opens that same entry in the full viewer with its path back through the enclosing archives. Neither takes the intermediate ZIP in place of the file you are reading.

In the full retained-file viewer, **Save member…** takes the entry you are looking at. **Original archive → Save whole archive…** takes the outermost file instead. For an archive inside another archive, **← Back to archive** goes up one level; use **Save member…** there to take the inner archive unchanged. The dialog keeps the selected source, path through the archives and suggested filename even if you open another artifact behind it. It rechecks the source when you save; if it can’t read the named entry, it reports the error instead of exporting its parent. It won’t overwrite an existing file.

![On a disconnected reading desk, the save dialog identifies the R2 intake kit, the workshop ZIP inside it, and the BOM.csv a clerk actually wants.](assets/studio-save-archive-member.jpg)

For artwork and drill files in an issued ZIP, choose **Overlay CAM layers…** in **File preview**. Studio verifies the original issue, its file revision and the ZIP bytes. Files in one folder plot together by default; use **Choose files…** to select one board if the archive contains several. When the recognized files span folders, you choose the set first. The optional local renderer is Python 3 with [Gerbonara](https://gitlab.com/gerbolyze/gerbonara) (exercised with 1.5.0). A missing dependency or unreadable selected file gives a diagnostic, not a substitute drawing.

Toggle layers to see a drill against copper, mask openings or the board outline. All plotted files share one coordinate frame in millimetres; hiding a layer does not refit the others, and bottom layers are not mirrored. **Fit**, **−**, **+** and drag change only your view. Extents include stroke widths. Negative mask films show the plotted openings, not the material that will remain. Open **Parser notes** for diagnostics. **Copy view details** includes the exact edition, file, ZIP and selected member hashes, visible/hidden layers, and recognized files not plotted. Job files, nested ZIPs and external tool tables are not resolved. **Feedback to the issuer…** opens a draft about this edition; nothing is sent by inspection. [Check EC1’s ten drill hits in the original ZIP](../examples/ec1-energy-control/#inspecting-drill-registration-in-studio).

Text-encoded mesh files such as Kit’s [EC1 inspection rest](../examples/ec1-energy-control/inspection/rest/) open as geometry in **File preview**; ASCII STL need not be converted to binary first. Drag to orbit or use **Fit model** to reset the view. For a printable STL, **Measure mesh…** works directly on the selected file in an issued ZIP or on a standalone STL. Read the X/Y/Z envelope, then choose a line through a wall or opening. The measurement receipt identifies the archive, member path and exact mesh bytes. Distances use the STL’s coordinates; read the issuer’s instructions for the unit.

For an issued straight-line SVG cutting drawing, **File preview → Centerlines** makes hairline strokes visible at a fixed screen width. **Copy dimensions** gives the selected file’s digest, separate page and path extents in millimetres, and open/closed counts. Measurements use the resolved SVG transforms and 96 CSS pixels per inch. The overlay is an inspection view, not a cutter simulation. **As drawn** retains the original paint and stroke widths. [Mara’s adhesive file and its independent tolerance check](solar-bond-strip.md)

For an embroidery handoff, open the `.dst` member in **Inside this archive**. Studio draws the needle records from that machine file. **Show travel** adds the non-sewing moves; the cross marks the hoop origin. **Copy measurements** gives the file’s SHA-256, sewn width, height and center, movement bounds, needle count and thread changes. Read the dispatch for the actual spool colors. The same view works in **File viewer**.

Select a CSV or TSV member to inspect its rows without unpacking the delivery. **Find a value in any column…** filters literal text, including quoted fields. Under **Sort rows**, choose a column, then **Largest first** or **Smallest first** for decimal numbers (including scientific notation), or a **Text** order for labels. The chosen column appears beside the original data row number. Ties keep file order; unrankable cells stay at the end and are counted, not treated as zero. The sort covers the loaded rows or matching subset, not just the displayed page. Choose **File order** to undo it. Click a row number or choose **Record** to read one row vertically. Each field has its own **Copy** button; **Previous** and **Next** follow the current results. Switch off **First row is column names** for a headerless file. **Plot** still uses the full loaded table in file order. Neither sorting nor filtering changes an export. [Inspecting three matching positions in Ellis’s issued parts list](assets/studio-issued-table.jpg)

An HTML form opens on **Document text**, with headings, field labels and table rows in reading order. The reading preview supports UTF-8 HTML up to 256 KiB. **HTML source** shows the markup. **Open full file** and **Save this file…** give access to the complete edition. Choose **Print preview** to inspect the actual print pages of that HTML. Use **Previous** and **Next** or the Page Up and Page Down keys. **Save PDF…** saves the pages you inspected. The window shows the source edition. Open it from a delivery to use stylesheets, images and fonts supplied in that exact package. A standalone file uses its own contents and embedded resources. A missing resource is named in the preview. [Inez’s two-page print preview](assets/studio-shop-print-preview.png)

Choose **File origins…** to see who saved, registered or imported each file, in which activity, and the decision behind it. Filter by the current activity, other activities or an earlier delivery that shares the exact file revisions. **Human requests using this edition** opens each request that explicitly included the package. The action and request number identify it even when two requests share a title. [Rowan’s volunteer quote handoff](assets/studio-quote-file-origins.png)

Open **File history** from a package member or the file viewer. Choose a revision to see who wrote its contents, who last edited its record and where that happened. The **Changes from revision** section shows changed lines for text files. **Open exact file** opens the selected version. **Deliveries using this revision** lists the packages containing that exact file. A volunteer with Rowan’s original quote sheet can follow it to Inez’s response form and Rowan’s next-shop paperwork. [The three deliveries using Rowan’s quote sheet](assets/studio-file-deliveries.png)

At high zoom or in a small window, **Revision** and **All revisions** switch between the evidence for one edition and the list of editions. The filename scrolls with the evidence; **Close** stays at the top. Right-click a command receipt or receiving-decision link to copy its exact reference without leaving the revision.

For a registered file, **Matching command capture** links to a command receipt and the decision that received its output index when that match can be verified. The path is the captured filename, not necessarily its later library or dispatch name. This identifies matching bytes; it does not say who wrote the original file, that the command succeeded, or that the persona read its contents.

Personas can make the same lookup across activities with `asset.deliveries`. Given an exact shared file revision, the result lists the verified issuing editions and each numbered recipient slip that includes that file. The persona can open the selected delivery for instructions or run a receiving check on that slip.

**Send feedback…** opens the issuing persona’s live conversation in the **Activity board** floating sheet with the edition already selected. Write what happened or attach files such as a supplier’s quote, photo or measurement. **Conversation** switches back to ordinary correspondence and preserves the package draft. In the **Delivery desk**, **Messages about this edition** shows the feedback messages and any replies that the persona addressed to them. Sending one is not acceptance. **Check receipt** shows when the message and any selected file contents reached an accepted decision. Taking or completing a request for physical work uses the inline **Needs-you strip**, the Focus drawer, or the **Request** floating sheet (**Full request options ↗**). [Mira receives a question about her house design](assets/studio-delivery-feedback.gif)

For a PDF package member, use the page controls and zoom in the preview. When a human sends a PDF, the recipient can choose to render an individual page. The live timeline links to the resulting image. The feedback receipt identifies the page, its source document and the accepted decision that received the pixels. PDF rendering uses the local Poppler programs `pdfinfo` and `pdftoppm`. [Page receipts for Mira’s print record](assets/studio-pdf-receipt.png)

### Review a delivery against a specific brief

For quick sign-off against the current brief, focus the edition in **03 Deliverables** and use **Accept** or **Return…** directly in the right Focus drawer. To inspect the brief history or review against a specific brief revision, open **Delivery desk & previews ↗** and choose **Operator review → Review delivery…** on the edition. Expand **Review basis** to read the original request and amendments. If another desk changes the brief while you write, Studio keeps your note and disables both verdicts. **Use brief 2** switches the basis to the amended terms; **Keep brief 1 only** records the earlier scope if that is what you checked. Neither choice submits the note. Then choose **Accept edition** or **Request changes**. If you open the review after an amendment, **Use brief 1 as issued** selects the original terms for that edition.

**Decisions & findings… → Operator decisions** shows who decided what, their note and the exact brief. A later decision does not erase an earlier one. The offline handoff sheet also distinguishes the reviewed brief from the one current when the decision was recorded. Older records without a selected basis do not acquire one retroactively. A review does not start a listener, resume a stopped persona, or complete an outside step.

![On a disconnected copy, the receiver accepted the original handoff against brief 1. A planner requested a diagram against brief 2. Neither verdict changes the files or the issuer’s claim.](assets/studio-edition-review-basis.jpg)

### Follow work in progress

On the Stage, follow live work across the three flow lanes and the collapsible bottom **Activity timeline & scrubber**, or focus a work and open **Activity board ↗** in the Focus drawer to open its floating sheet on **Live stream**. The timeline shows who sent each message, saved a file, issued a package or asked for help. Click a filename to inspect the exact revision. Filter the timeline by person or event type. Opening a long message or choosing **Pause feed** holds your place while the personas continue. The counter shows how many matching events arrived. **Return to latest** brings them into view.

Expand a message and choose **As sent** to see the original lines, spacing and Markdown characters. A long line scrolls horizontally. **Copy exact text** copies the recorded message, including its original line breaks; **Reading view** returns to formatted text.

In the **Activity board** floating sheet, **Decision journal** shows what each participant judged, their outstanding work, cited evidence and why they chose to continue, wait or stop. Choose a name to follow that persona. **Hold this decision** keeps the selected assessment in place as other work arrives. **Older** and **Newer** move through accepted decisions; **Character at this decision…** opens the numerical inputs used at that time. These are the persona’s assessments, not an independent sign-off on the deliverable.

#### Preview a comparison without running one

In **Activity board → Decision journal**, choose the person and decision, then **Preview comparison input…**. This is the default case for a *new* comparison: the original appraisal, with no optional resources selected. Opening it does not call a model, run a checker, send a message or change anyone’s wait. **Input provenance** identifies the frozen input and lists additional views the persona could choose. In **Character Lab** (**Character Lab ↗** from a focused persona in the Focus drawer), **View encounter & feedback → Before the choice** instead shows what was retained for a comparison that already ran.

**Before this decision** shows the continuation on entry (including the reason and triggers for a wait), not the answer that followed. An addressed **Permission to decide again** is a request for a fresh choice, not a new task. Earlier operator messages are marked separately from inbox arrivals. Where supplied, the owner’s outside steps and a follower’s register observations have separate headings. **Input provenance** can also list a peer’s report to the user for optional selection: the report is not a message to this persona or a read of its links. Earlier comparison records still show the input actually used then.

**Owner’s questions at this choice** distinguishes an empty agenda from a question or revisit condition actually shown. Expand a cue to see the owner’s plan or past finding if it was supplied. Pending-response addresses are not the responses themselves. A full question record selected for the comparison is a separate resource.

Under **Package checks and findings**, read the checker, recipient, edition or dispatch, stated purpose and process status. Expand **stdout** or **stderr** to read the text actually supplied; the byte counts distinguish an excerpt from the whole stream. **Edition & run details** shows addresses without fetching more output. If the issuer also ran the check, Studio places the command return and the issuer’s notice together as two observations of one run. A published finding has its own criterion and verdict. Use **Issue & check → Inspect run** to inspect the run itself; use the journal preview to see what reached the selected decision.

For example, in the [original Exodus room](../examples/exodus-design-room/fixed/), Ravi’s **15:51:01 UTC** decision on November 26 received 480 of Eli’s 8,599 stdout bytes at #1550. The finding at #1551 concerned locating the simulations, not whether the board generates power. Ravi’s **16:56:09 UTC** decision received both his complete 553-byte command output at #1588 and a shorter notice at #1589. Neither preview changes the historical decision or the no-order disposition.

### Open a numbered event

Open **Find…** (**Ctrl+F** on Linux, **⌘F** on macOS, or **⌘K** → **Search workspace text…**), leave **All** selected, type `#1590` (or paste `experience:event-1590@1`) and press **Enter**. The result identifies the author, action, UTC time and activity. Numbers belong to the open workspace. A missing event or activity does not open the nearest result. To get the address of another event, right-click its timeline timestamp and choose **Copy event address**. Copying the address does not give a persona access to the event.

Studio opens the recorded row inside the **Activity board** floating sheet under **All events → Everyone** (you can also click any event in the bottom Activity timeline to inspect it in the Focus drawer and jump to **Activity board ↗**). Only the timeline is held there; **Ensemble & tools** and the Stage underneath still show current status. **Next event →** advances one row in the current filter and activity. **Later** counts matching rows that already existed after that point when you opened it. **New** counts matching rows that have since arrived and are still ahead. **Return to latest** follows the feed again. None of these actions sends a message, changes a draft’s destination or asks a persona to resume.

In the [original Exodus room](../examples/exodus-design-room/fixed/#after-the-desk-asked-again), open `#1588` for Ravi’s command result. Step once for the check on the issued files (#1589) and again for his report (#1590). His last decision received the command output; the two load values are from alternative simulations, not physical measurements. [Recorded Studio view of #1590](assets/studio-event-1590.jpg) (disconnected reader, not a live feed).

### Inspect a saved read result

Open the numbered `asset.read` or `persona.read` event. The timeline and Find describe what the tool returned: full text, a text excerpt, an image, a structured record, or **No text**. For a byte range, the offset is zero-based and the length is in bytes, not characters. **Tool receipt** opens the saved result. If it says **1 field report at read**, that is the count recorded when the read ran, not the current count in the library. A tool return alone does not prove a later decision received or used it.

In the [volunteer-desk handover](design-conformance.md#what-came-back-to-the-author-after-a-resource-was-used), open `#1812`: Tavi’s read of `kiosk-label/OPERATING.md` returned 1,965 bytes and showed Vale’s report. Tavi’s own reply at `#1817` is a *second* report on the same revision; it is not part of `#1812`. [Recorded view of the read](assets/studio-read-at-return.jpg) (disconnected reader). In the separate Exodus workspace, `#146` is Eli’s 9,035-byte text read and `#684` is June’s read of Eli’s issued package record. June’s receiving command is a later event, `#687`.

### When an activity goes quiet

Focus the work on the Stage and open **Activity board ↗ → Work status** (you can also read each persona’s current wait reason at a glance in **01 Personas · Doing Now** and in the Focus drawer). **Wait choices** counts the waits on record, not people who are idle. A participant’s last choice can still be `wait` while their next decision is in flight. **Execution** shows how many of those people have a matching arrival and how many have an ordinary decision prepared, dispatched or returned in this activity. Those counts can overlap. Neither is the observed worker count.

Under **Individual choices**, read the person’s reason, conditions and timer. When an arrival matches, **One matching source** opens the numbered inbox event or public issue on the timeline, or the exact outside-step or peer-choice edition. For a peer message, choose **Peer exchange** on the event to see whether an accepted decision actually received it. A match is not proof of reading or of what started a call. A timer can come due without any arrival; a scheduling hold or missing listener can prevent admission. Opening the source requests no work. **Unfinished outcomes** lists authored obligations, not a verdict on the original goal. **Outside steps** opens the actual request without replying or claiming it. **Review wait…** or **Review stop…** inspects the exact choice; it never silently requests another turn.

A participant may choose to watch a particular collaborator who is ready **or has an explicit resume pending**. In a wait, `on_peer_settled` names the exact participation edition shown for that peer. This matters during **Resume all**: all four last choices can still say *wait* while all four people have new decisions to make. Registering a resume is not a new settlement. A later accepted choice to wait again can be one. If any named peer subsequently chooses wait or stop in this activity, that specific wait can wake without a message or a human prompt. `followed_peer_choices` identifies the first such later edition per selected peer, even if the peer has since moved on. It does not transfer responsibility, wake the peer being watched or certify a result. No selection is added to anyone’s existing wait. With peer selections only, an unrelated publication does not wake the follower.

For example, after Exodus issue #1571 all four participants were waiting. The listener had no workers; none of their selected arrivals had occurred after their respective input cursors. Ten authored outcomes were still partial. An earlier instruction had reached Eli and led to a separate [manufacturing notice](../examples/exodus-design-room/fixed/DO-NOT-ORDER.txt); a public delivery was not a direct message to the other two waiting peers. This was not evidence of a hung model call, a finished generator, or use of the later peer-choice wake option.

#### Wait for a particular publisher

In **Activity board → Work status**, **public delivery from Eli (eli)** means the waiting persona chose to reconsider when Eli next issues an edition in this activity. **public finding from Eli (eli)** is a separate condition for a published package review. Neither asks Eli to do anything. A matching notice says nothing about which files were checked or whether a recipient accepts them.

A persona can set `on_peer_publication: [{"peer":"eli","kind":"delivery"}]` in its `wait` (substitute the exact `participants[].persona` from its input). To watch for a finding, use `"kind":"package_review"`. An unread public notice counts even if it arrived while the persona was deciding. A private message, a copy returned from another activity, and someone else’s publication do not match this condition. The filter controls **when to reconsider**, not **what to read**: the next decision still receives its normal inbox. Additional conditions, including broad `on_events` and a timer, are alternatives, not extra restrictions.

### What happened to my decision request?

In **Activity board → Work status → Decision requests**, select the request number beside its recipient. Or choose **Decision request receipt** on its timeline entry. The receipt starts with the operator’s reason and the brief in force. Expand **Preserved wait** or **Preserved stop** to see the choice that remained in place when the operator asked. Nothing here starts a runner or sends a second request.

**What followed** shows attempts made on that permission, in order. An input prepared for dispatch is not a confirmed read. On a completed call, the receipt distinguishes the supplied reason from a recovery address or a request withheld during initialization. A returned response may still await adoption; cancellation or interruption can leave a verified reply with no adopted choice. A rejected response did not change the participation; open its numbered rejection to see why. **Open accepted decision** takes you to the participant’s own judgment and next step, which can be another wait or stop. Listed tools are choices, not execution receipts. **Refresh receipt** reads a new snapshot; missing evidence does not count as a decision. From the terminal: `ai-personas neural --state-root "$workspace" message-receipt EVENT_NUMBER`.

In the original Exodus activity, June’s request **#295** appeared in three completed inputs. The first two responses were rejected (#299 and #310); the third was adopted. Much later **#1579** reached June under the same brief, and she chose to wait for new information. Ravi [reran an issued simulation](../examples/exodus-design-room/fixed/#after-the-desk-asked-again) after his request. That was new execution, not a new measurement or a change to the no-order notice.

![Detail of June’s decision request receipt: the operator’s reason, the prior wait, and the new accepted wait with June’s explanation.](assets/studio-decision-request.jpg)

On the Stage, **01 Personas · Doing Now** shows which participants have a call in progress and which tools are queued or running. Inside the **Activity board** floating sheet, **Live stream → Ensemble & tools** shows the bytes received from the provider and the time of the last observation during a response. On a narrow sheet, use the **Live stream** and **Ensemble & tools** tabs.

Under each participant, **Last tool result** shows the most recent recorded tool action in this activity, including a catalogue search or file read. Select the operation to inspect its returned result. **Event #** opens the exact occurrence in the timeline, even when two searches returned the same result. The message composer stays available while another call is streaming. [Inez reviewing the volunteer’s print form](assets/studio-live-tool-result.png)

A **Shared project** command uses the continuing project directory. If it brought exact retained files into the project, expand **Project inputs** for the supplied bytes. **Created** and **Already present · identical** describe staging before launch, not what a later command wrote. If staging stopped on a conflict, earlier staged inputs remain visible and the executable did not start. When a persona uses `workspace.open`, expand **Working sources** on its timeline event to see which files and byte ranges it kept for later decisions. Open a filename to inspect the complete captured edition. This view reads the recorded bytes, even if someone has since edited the project.

When the host uses an optional [local program launcher](editable-persona-models.md), expand **Configured program launcher** to see its path and its checksum if inspected for launch. This is host provenance, not an assertion of isolation.

For `workspace.bundle`, **Inspect captured ZIP** and **Member checksums** open the actual review copy and its manifest from the timeline. Neither is an issued edition unless a persona subsequently registers and delivers it.

When a persona uses `web.fetch`, the timeline shows the returned URL, HTTP status, server-declared type and recognizable file header. **Inspect returned file** opens the captured response, including an error page. **Tool receipt** records the original URL and whether the observed header matched the format the persona requested. Neither an HTTP success nor a matching header establishes what the document says. [A PDF and a mislabeled HTML page in a disconnected Studio fixture](assets/studio-source-response.jpg)

When a persona starts writing a reply for its requester, **Draft reply** appears directly on their card in **01 Personas · Doing Now**, in the right Focus drawer, and above the composer inside the **Activity board** floating sheet. The newest lines follow automatically. Scroll up or select text to keep reading a passage. If several people are writing in one activity, the author menu switches between them. **Beginning only** marks the preview limit of 2,048 UTF-8 bytes. Studio clears the preview when the call ends. The saved timeline shows the full reply once the runtime accepts it. [Concurrent drafts on the Stage](assets/studio-concurrent-replies.jpg) · [Inez writes a welcome page in Studio](assets/studio-live-replies.gif)

![Studio observing Mira's live response, with the timeline and the human message composer visible.](assets/studio-live.png)

[Watch the recorded interaction](assets/studio-live.gif)

For quick direct messaging, focus a persona or work on the Stage and send straight from the right **Focus drawer** composer, or click **↗** beside it to open **Activity board → Live stream → Your message** with the recipient already addressed. In **Your message**, choose a recipient and write a message, attach files, or do both. **Attach files…** lets you browse or enter a path. The draft holds the bytes you selected even if you later edit or move the original. Switching activities or recipients preserves each draft during the session. Select **Send** while the persona works. **Delivery status** opens the message receipt. It shows when the message reached a decision and which text ranges or images reached the recipient. The persona chooses what to inspect and how to respond.

When a persona later reads the complete message in a different activity, the receipt shows **Read in another activity** with a link to that decision. This can happen while the original task stays stopped. Reading a message does not mean its files were opened or its outside action completed.

**Replies to this message** distinguishes the first receiving decision from a later decision that explicitly answered that message. Expand the reply to read it, copy its exact text under **As sent**, open the **Published reply**, or inspect the **Answering decision**. The receipt says whether the answering input contained the original message or only a verified reply address. A nearby summary, a reply to someone else or an unlinked publication is not attached as the answer. [Follow the K4 clerk’s filing and ruling](../examples/ec1-energy-control/appeal/#follow-the-filing-in-studio).

For an attached packet, **Delivery status → Local command inputs → Inspect run** follows the exact bytes into the recipient’s recorded command after that message arrived. It shows the staged path, launch and exit. **Receiving decision** opens the choice that received the indicated range of that run’s standard output. These are separate from text or pixels of the attachment itself being supplied to the model. A file made available to a process is not by itself proof that the process opened or checked it.

![The live conversation with Orin. The delivery status shows when he received the human’s question and the complete 149-byte desk roster.](assets/studio-message-receipt.png)

Inside the **Activity board** floating sheet, **Brief & files** shows the original brief and its files, who made each amendment, each participant's purpose or reason for waiting, requests for a human and delivered packages. Open a supplied filename to inspect or save the edition submitted with that brief, amendment or message. Files with the same name show identifying digest prefixes. **Created here** lists files participants created in the selected activity.

**Activity board → Brief & files → Intake record…** opens the original, not the amended, brief. It identifies the requester, opening attachments and what was observed of the working folder at *workspace creation*, if recorded. Below that are this activity’s invitations, messages, amendments, controls and other events without a linked persona decision. Select a sequence number to open the exact event. Pages stay at the same journal boundary until you choose **Refresh**. A blank folder at setup is not proof a later program used no outside sources. [Intake with a subsequent amendment in a disconnected example](assets/studio-intake-record.jpg)

Click a persona in **01 Personas · Doing Now** (or jump via **⌘K** / **Ctrl+K**) to see their live work, incoming draft text, inline **Living mind** radar/drives/VAD, owned outcomes, deliveries, and collaborators in the Focus drawer, then click **Profile ↗** to open their **Persona profile** floating sheet. **Current work** shows each activity where that person has a live call or tool, including incoming public reply text. **Timeline** follows that person’s events. **Message** opens the activity with the composer addressed to them. Earlier participations show the outcome or reason they chose to wait. **Origin** holds the starting profile and baseline inclinations. **Delivered packages**, **Authored files** and **Human requests** open that person’s work across activities. [Orin’s live profile and subsequent wait](assets/studio-profile-live.gif)

**Authored files** includes a person’s earlier work after another person moves, revises or retires it. Search for an old name, path or exact revision. **Superseded** finds files whose current content came from a later write. Each entry opens the author’s own revision, the file’s current record and the activity where the author wrote it. [Mira’s drawings after Tavi revised them](assets/studio-authored-files.png)

![Mira’s profile shows her baseline character, the seed-shelf activity she finished, and the house activity where she is waiting for feedback.](assets/studio-profile.png)

On a persona's profile, **Received briefs** searches the original requests and amendments that reached that person's accepted decisions. **Read this edition** shows the words at that revision; **Receiving decision** opens the choice made with it. These are not just invitations or a list of current assignments. Searching does not resume work or open any of the brief's attachments.

**Visual history** shows the images supplied to a person’s accepted decisions. Search a recorded filename, page label (for example, `Page 2`), tool, or exact reference. **Open image** opens the retained bytes, not today’s host file. Follow **Receiving decision** to the judgment in the activity journal, or **Images at this decision** in the journal to see just that input. A fresh read and a retained selection can both label a single numbered image. Later appearances are separate; a thumbnail is not proof of what the persona noticed. Pages stay on the same recorded history until you search again or refresh. [Follow two of Noor’s exhibit images to their receiving decision and save an original](visual-evidence.md).

In the **Activity board** floating sheet header, **Earlier work…** traces files from other activities. Each record identifies the exact revision, where it came from and who encountered it here. The labels distinguish a search listing, text or an image supplied to a decision, a tool execution, and a file included in a delivery or human request. Open **Details** to inspect its evidence or visit the source activity.

**Run** in the top bar (or **⌘K** → **Run workspace**) listens across the workspace, while **Activity board → Brief & files → Run activity** follows just one activity and any further activities its participants originate while the window is open. A waiting persona chooses which arrivals or times will wake it. **Pause** in the top bar holds global scheduling while calls already in flight settle; **⌘K** → **Finish run** (or **Finish run** in **Activity board → Brief & files**) lets the current work settle and releases the listener. **Activity board → Brief & files → Activity thread** shows the linked activities and participants. Use **+ Brief** in the top bar (or **⌘K** → **New brief…** / **New conversation…** / **New persona…**) to start new work, open a social room, or create a persona. Focus a work in **02 Shared Work & Outcomes** to amend its brief, open **Responsibilities ↗** or **Agreements ↗**, or message participants inline; focus a persona to pause, resume, or wake them directly from the Focus drawer. An open invitation draft stays addressed to the selected person even if someone in another window invites them first. Studio disables sending rather than choosing another recipient for you.

### Resume all personas in an activity

Click **Wake / Resume** in the top bar (when personas are waiting or stopped), choose **Wake waiting team** in the Focus drawer’s **Ensemble Pulse** overview, press **⌘K** / **Ctrl+K** → **Resume waiting personas…**, or open **Activity board → Brief & files → Resume all…** (also available under **Work status**). Review the names and their last choices, then choose **Resume N personas**. One confirmation requests one new decision from each listed person in this activity. No typing is required; you can edit the shared reason first. Ready participants, decisions already in flight, pending requests, declines and departures are not resumed. Other activities are untouched.

Opening the list sends nothing. If the brief or the choices to resume change before you confirm, Studio sends **no requests**. Choose **Refresh list** to review the new group. Each request appears separately under **Work status → Decision requests**. A running listener may act immediately; if none is running, choose **Run** in the top bar (or **Run activity** in **Activity board → Brief & files**). Resume all does not lift scheduling holds, and each persona may choose to wait or stop again.

![Resume all dialog showing Eli, June, Nell and Ravi waiting, before any request is sent](assets/studio-resume-all.jpg)

*Preview on a disconnected copy of the Exodus activity. Opening the dialog did not wake the live room.*

Terminal equivalent: `neural resume-plan WORK` previews the group; `neural resume-all WORK 'Your reason' --expected FINGERPRINT` confirms the exact plan.

### Inspect a wait or stop from correspondence

Next to the recipient in the **Activity board** composer, **Review stop…** opens that person’s recorded reason. Sending a message still leaves a stop in place. **Review wait…** also shows the events and any time the person chose as wake conditions. If an addressed message has no verified receipt in a decision in its original activity, **Delivery status → Participation now** shows the recipient’s *current* state when available; it does not infer their state at posting. Its review button stays with the message recipient even if you are drafting to somebody else.

Opening or closing this form writes nothing. If you want to request another decision, give your own reason and choose **Request decision**. This does not send the conversation draft, change the brief or start a runner. [Example: reviewing Eli’s stop from the recorded message while keeping a draft to June](assets/studio-review-participation.jpg).

Choosing **Wake** on a focused persona in the Focus drawer (or **Review wait…** / **Review stop…** in the **Activity board**) shows the person’s last wait or stop and the exact participation revision. Your draft stays with that person. If another window resumes them or a new decision arrives, a stale draft cannot resume a different person or a newer stop. **Resume requested** means an operator asked for another decision, not that the persona agreed to continue, finished the task, or that a model call is running. A listener and applicable run controls still determine when that decision can start.

### Amend an exact brief

Focus the work on the Stage and choose **Amend brief…** in the Focus drawer (or press **⌘K** / **Ctrl+K** → **Amend active brief…**). **Draft basis** shows the revision you are changing, its original requester and words, earlier amendments and files. You can open a file or the starting edition without redirecting the draft to another activity.

If another desk changes the brief, Studio keeps your wording and captured files but disables **Save amendment**. Compare **Current terms** with **Draft basis**. Edit your draft, choose **Use brief … for this draft** if it still belongs there, or close the form without sending. Choosing a basis does not publish anything. An ended activity cannot be amended; reopening it does not make an older draft current again.

![Amendment draft still on brief 1, with the other editor’s landscape requirement visible and Save disabled](assets/studio-amend-brief.jpg)

*Two named windows on a disconnected copy. Neither the portrait draft nor the landscape requirement is part of Kit’s actual inspection-rest brief.*

**Save amendment** checks the revision and its content again inside the write transaction. On success, Studio returns to the amended activity and shows the posted change in its timeline. This is an attributed addition, not a rewrite of the original request, a delivery verdict, or evidence that a persona has read it. It does not resume a stopped participant.

From the numerical CLI, use the exact `brief` from `neural responsibilities WORK_ID`, for example `neural amend 'work:WORK_ID@REV' 'Describe the change' --attach FILE`. The positional argument is the brief revision, not the bare work ID. To bind a saved view to its content as Studio does, also pass `--expect-digest` with the work record’s `reference.digest` from `neural status`. A repeated `--request-id` with the same operator, basis, wording and attachments returns the original receipt; changing the submission under that ID is a conflict.

### Read and respond to an agreement

Focus a work on the Stage and choose **Agreements ↗** in the Focus drawer (or click **Agreements** inside the **Activity board** or **Responsibilities** floating sheet) to open the **Agreement book** floating sheet. **Propose terms…** lets you give the arrangement a title, scope and complete text under the current brief. Open any edition to see who proposed it, read its terms and inspect its references.

Choose **Record my position…**, select **Endorse** or **Dissent**, give your reason and sign. **Change my position…** lets you change or withdraw your own response. **Current positions** shows each signer's latest response to that edition. **Response history** includes their earlier responses. **Revise terms…** starts a new edition from the current one. The earlier edition keeps its signatures and anyone endorsing the revision signs again.

![The reading-room host’s original terms, two endorsements and the desk host’s dissent. The revised edition appears alongside them.](assets/studio-agreement-book.png)

### Follow a persona’s correspondence

Focus a persona on the Stage, open **Profile ↗** in the Focus drawer, and choose **Correspondence** (the Stage itself also draws peer collaboration arcs in the left gutter of **01 Personas · Doing Now** and lists collaborators directly in the Focus drawer). Each contact shows how many exchanges the selected persona sent or received directly and how many contributions they could see in a shared activity. On the map, arrowheads show the direction of addressed exchanges and a dashed line marks a contact with shared activity alone. Smaller sheets use a list with the same counts and actions.

Select a contact to open the encounters, or open the latest exchange directly below the map. Choose **Switch viewpoint** for the other persona’s own account and history. Open an encounter about shared terms to read the exact agreement edition behind the exchange. The search field filters by name or role. At large interface scales you can scroll the entire profile, including its controls.

![Inez’s correspondence map. Rowan and the named operators have separate contact cards, each with counts derived from their exchanges.](assets/studio-correspondence-map.png)

### When a persona needs a human

When human-blocking items exist (open requests, paused controls, or complete deliveries awaiting sign-off), the inline **Needs-you strip** appears directly above the bottom Activity timeline — staying completely silent (0px) while the ensemble runs cleanly. Click a request chip or **Reply** in the strip (or jump to it via **⌘K** / **Ctrl+K**) to focus the request in the right Focus drawer and send a direct reply inline.

Choose **Full request options ↗** in the Focus drawer to open the **Request** floating sheet (**Field desk**), which opens on **Active** (requests waiting for a human and requests someone has already taken), with **Open**, **In progress**, **Closed**, and **Messages** views across the workspace. Each request identifies who asked, what they need, what to send back, and any attached files; **Messages** also shows free-form messages personas addressed to a human.

A request may arrive before the design is finished. The persona can continue working and put a **Field packet** on the same request, even after someone takes it. The card shows the issuer’s instructions for that edition, its supported use, and the file count. **Save field packet…** saves the instructions and files together; **Inspect delivery →** opens the issued files and their qualifications. **Correspondence** keeps links to previous packet editions. A packet being ready for pickup is separate from anyone reporting the pickup.

#### Compare field packet editions

On a timeline entry where a persona issued files, choose **Packet changes at issue**. **Current request →** instead opens the latest holder, status and materials. From the Field desk, use **What changed?** on the current packet, or choose **Packet changes at #…** on an earlier correspondence entry. The terminal equivalent is `neural packet-changes EVENT_NUMBER`.

**File changes** compares the attachments immediately before and after that publication. Expand **No longer attached** to open a file from the preceding request edition. For a replaced path, **Before** and **At issue** open the two file revisions; the verified attachment label identifies the edition you are reading. **← Packet changes at #…** takes you back. The comparison is by path and exact revision, not by inferred rename, byte difference or individual ZIP member. **Instructions at issue** separates the issuer’s directions for that packet from the original action and requested return. None of these links answers the request or starts a decision.

![Two packet publications on the same Exodus request: nine attachments become twelve at #1558; twelve become one do-not-order notice at #1573.](assets/studio-packet-changes.jpg)

#### Save the current field handoff or an issue record

For outside work, focus the request from the inline **Needs-you strip** (or **⌘K** / **Ctrl+K**), open **Full request options ↗** in the Focus drawer to enter the **Request** floating sheet (**Field desk**), and choose **Save field packet…** (or **Save handoff…** on a request without a field packet). The dialog shows the request edition and attached file count. **Save handoff** checks the edition you reviewed again when it reads the files. **Save files as ZIP…** makes the same check for attachments alone. If the request changed, neither action saves files or substitutes the replacement. Choose **Back to the request →**, read the new terms, then decide whether to save.

For a historical copy, use **Packet changes at issue → Save issue record… → Save edition**. `Request.html` states the status **on that edition**, separately from what could be verified **when saved**. A new holder or a completion report need not mean new files. If current status or packet history is unavailable, the sheet says so and omits the return form. When a replacement *is* verified and both editions are active, the old form still identifies the edition its observer saw; use it for progress, not to report the replacement complete.

![Printed excerpts from the current one-file Exodus request handoff and the historical twelve-file issue, showing different instructions and status at export.](assets/field-packet-at-export.jpg)

*Ravi's two actual request editions, exported from a disconnected copy. The current packet says to forward the no-order notice alone. The earlier files remain available for digital research.*

From the CLI, `neural export-handoff REF DEST --format zip` saves an exact record. For a current request handoff add `--current-request-digest SHA256`, using the `reference.digest` of the request you inspected in `neural status`. The same option on `neural export-package` applies to attachments only. A local save does not send anything, file a report or authorize external production.

#### Read a saved outside-step lookup

In **Activity board → Live stream** (or by clicking the event in the bottom Activity timeline), open the lookup event and expand **Status at lookup**. For example, in the original Exodus activity open **Find…** (**Ctrl+F** / **⌘F** or **⌘K** → **Search workspace text…**), leave **All** selected, type `#311`, and press **Enter** for Ravi’s empty page, or `#1584` for Eli’s page with one request held by Research desk. **Read edition 16 ↗** opens the exact retained record. **Tool receipt** opens the underlying return. Neither link takes the step or sends a message. On a short **Activity board** sheet, use **Live stream**, **Ensemble & tools** and **Message** to switch panes without losing your addressed draft.

The saved page tells you what the lookup returned, not what is open now. An empty page, an unreadable page and an entry with unknown *current* status are different. For today’s status check the inline **Needs-you strip** or open the **Request** floating sheet (**Field desk**); expand **Status unavailable** if Studio cannot verify a known request. Those requests have no response form and are not counted as open, taken or closed. See [the actual choices and the disconnected comparison](following-an-outside-step.md#the-three-exodus-lookups).

#### Take the outside step or send an observation

1. Focus the request from the inline **Needs-you strip** (or **⌘K**) to send a quick reply directly in the Focus drawer, or open **Full request options ↗** (**Request** floating sheet) and choose **Take request** to let others know you are handling it.
2. Choose **Save handoff… → Shareable ZIP** to send the request outside Studio as one file, or **Folder** to open it locally. Open or print the unpacked `Request.html` for the action, what to send back, and the qualifications on each file. An explicitly included delivery carries its author's declared scope, supported use and remaining work. When there are attachments, `Files.zip` contains the exact revisions with their original names and folders. **Save files as ZIP…** also saves the files alone.
3. To return an observation offline, fill out **Field report** in `Request.html` and choose **Save field report**. Bring the downloaded JSON and its selected original evidence files back together. In the request’s **Your response** panel, choose **Import field report…**, then **Attach files…** for the originals. Studio checks their names, sizes and SHA-256 digests. Review the request edition and the observer’s words before sending as the current operator.
4. Use **Send progress** to report a milestone such as receiving a quote. Use **Report completion** or **Unable to complete** to tell the persona what happened. Choose **Attach files…** to include a supplier receipt, photograph or measurement.
5. Read **Correspondence** to see who took the request, what each human reported and how the requester replied. **Open receipt** shows the decision that received a report and whether the contents of a returned file reached a decision. **In reply to** opens the particular message the persona answered. **Open activity →** lets you follow their work and send them another message. On narrow screens, switch between **Request & files**, **Correspondence** and **Your response**. [The desk host’s return and Orin’s reply](assets/studio-request-correspondence.png)

On an **Outside report**, expand **Why [persona] asked**. **Open asking decision** rechecks the link and opens the choice that issued the request, not a later packet or the choice that received the report. **What was requested** shows the original action and requested return. **Character when asking** shows the numerical values supplied to the asking choice. The receipt says separately whether that action card reached the receiving input. **Inspect receiving decision** opens the other end. [Kit’s report and the two distinct inputs](experience-and-action.md#which-decision-asked-for-the-outside-report)

![Studio showing Orin’s request for available lamp hardware, what to send back and the human response controls.](assets/studio-human-request.png)

A volunteer who has information but is not taking the outside step can choose **Send observation**. The note and any attached evidence are addressed to the requester. Check the receipt to see whether a later decision received them. This works before anyone takes the request and while a different human holds it. It does not change the holder, close the request or claim the physical step happened. **Correspondence** distinguishes a contributor observation from the holder’s progress report.

An open request can be withdrawn by its author. Once taken, it stays with the named human until they release it or record its outcome. A running activity receives reports according to the persona's chosen wake conditions. A former participant's explicit stop stays in effect.

An offline report still identifies the request edition its observer saw. If a newer packet was issued, the earlier report can be sent as progress. Reporting completion from a form requires the current materials. Opening an earlier handoff retrieves the files of that edition and identifies a newer packet if one exists at export.

The **Responsibilities** floating sheet (**Responsibilities ↗** from a focused work in the Focus drawer) keeps the source of the brief and the persona outcomes visible alongside **Current outside steps**. Open a step there to see its current holder, files and correspondence in the **Request** floating sheet (**Field desk**). A holder is responsible for that step, not automatically for the whole activity.

In an activity with outside steps, the personas can look up `human.requests` before asking for the same help again. The list contains current edition addresses, titles, requesters, statuses and holders—not report bodies or attachments. The terminal equivalent is `neural outside-steps WORK`, with `--include-closed` for reported outcomes and withdrawals.

The request header shows the requester’s portrait and current position in that activity. Expand their continuation to read their stated reason. They can continue independent work or choose a wait tied to that particular request. A later claim, release, progress report or outcome on that request can wake the requester. In the live roster, the title under **Wake conditions** opens the current request: **human return** is an update to the requester; **outside step changes** is register status for a follower. [See the two waits side by side](following-an-outside-step.md). **Peers following this step** lists other participants who chose to wait for a change to an exact request edition. It shows the edition they are watching after and their stated reason. A newer edition makes their wait eligible; it does not tell you they have received it. Their next input shows the latest register entry, not a replay of each intervening revision or the human's addressed message and attachments. Continuing the same wait looks for changes beyond the edition actually shown; one that arrives during inference is still eligible. A replacement packet or withdrawal is an edition change too. Following assigns neither ownership nor engineering work to a peer. A quiet workspace can keep listening while the outside work is pending. [Ione’s open request for the assembler](assets/studio-assembler-request.png)

In **Activity board → Live stream**, open **Peer exchange** on a message from one persona to another. Follow the sending decision and its inbox receipt, then the first verified accepted decision in this activity that received the full message. An address on its own is not a read. **Messages crossed** links messages this recipient had already posted back to the sender **after the sending input was frozen but before this send was recorded**. Follow one to see when it actually reached an accepted decision. Posting order alone does not make the later message a response. **Direct replies here** shows only peer messages explicitly addressed back to this exchange. Follow a reply to see whether it, in turn, reached its addressee. Unthreaded progress reports stay separate. Shared references are not proof the recipient read their contents; receipt does not mean agreement, completion or a character change. Refresh to check for later decisions without resuming anyone. The same read-only report is available with `neural message-receipt EVENT_NUMBER`.

### Which linked experiences can the recipient look up?

In **Activity board → Live stream**, open **Peer exchange → Shared references** on the message. An experience link marked **In …’s history now** is an address the recipient can look up; it does not certify the record’s bytes or a read. **Unavailable** means the recipient’s history lookup does not return that address. Opening it as the workspace operator does not change the recipient’s access. Other kinds of files and records have their own access rules. A text-only message needs no attachments.

![Eli’s message reached Ravi, but its link to the original desk message is unavailable in Ravi’s history](assets/studio-peer-history.jpg)

In the [battery investigation](../examples/exodus-design-room/battery/#what-the-four-person-room-delivered), search **Find…** (**⌘F** / **Ctrl+F**) or the **Activity board** timeline for `The desk clarified to me`. Ravi received Eli’s message #1231, not the desk’s #1227 addressed to Eli. **Message received** is about Eli’s words. The scope beside the link is checked **now**, not added to that historical input. On new inputs a recipient can see the lookup scope alongside the message without receiving another persona’s history. Neither inspection nor refresh requests a decision.

Inside floating sheets over the Stage, **Activity board** preserves who sent each message, **Files** (**⌘K** / **Ctrl+K** → **Files & artifacts**) and **Delivery desk** open exact delivered versions, show human reviews, and export file trees with their manifests, and **Character Lab** (**Character Lab ↗** from a focused persona in the Focus drawer) lets you inspect real coefficients, contextual appraisals, comparisons and the evidence behind development decisions. The **What if…** inputs are local previews. [Numerical workspace guide](editable-persona-models.md)

Open **Character Atlas** (**⌘K** / **Ctrl+K** → **Character Atlas**, or from inside **Character Lab**) to compare people side by side. **Edit inputs…** lets you give every model the same hypothetical situation; an unknown input is different from a known zero. Pick an inclination under **Spotlight**, or click its point on any portrait to follow it across the group. Use **Choose people…** to focus the board. Hollow marks show the persona’s first adopted model and solid marks show the chosen epoch. The epoch picker includes rollbacks. **All inclinations** gives the chart as numbers, and **Inspect decisions →** opens actual uses of that generation. Changing the plot does not call a provider, edit anyone’s character or resume work.

To use a real encounter instead, open **Inspect decisions → Use situation in Atlas** on an accepted choice. The Atlas names the source persona, activity, epoch, appraisal and receipt. Only that owner and epoch are marked **Supplied to the recorded decision**. You can switch to an earlier epoch on the same input, including the model before a rollback. Even identical weights at a different epoch are marked as a local comparison. **Return to all unknown** leaves the encounter without changing the original choice.

To trace a shop handoff, open the issued edition and choose **File origins… → Issuing decision**. **Source decision** on a file opens the choice that saved, imported or registered it, which may be a different person’s. In the decision journal, **Character at this decision… → Compare another package… → Previous active epoch** evaluates the preceding character on the input that actually reached the selected choice. The switch record identifies the two epochs, including when the switch was a rollback. The comparison runs locally and does not make another decision.

![Studio compares Mira, Orin and Tavi on an operator-selected situation. Each of these personas is still on its own first model.](assets/studio-character-atlas.png)

In **Character Lab → Development**, choose **Before acting** to find pauses and their verified follow-ups. A pause shows the options the person actually named, or indicates that they appraised an observation without naming options. When a person appraised routes separately, **What the persona weighed → Conditional inclinations** on the receiving choice shows each route’s inputs and outputs without picking a winner. A **Received the pre-action appraisal** card shows the subsequent judgment; **Open earlier pause** opens its source, and **Numerical paths…** on the receiving card inspects the inclinations actually supplied to that choice. On the pause itself, **Numerical paths… → Text behind the next appraisal** identifies any file ranges the person read, cited and selected again. **Copy range** copies that exact selection, not the file contents. This does not mark the later choice as received. Reusing a number or being next in the timeline is not enough to establish the link. These records do not prove that the numbers caused the decision.

If the appraisal used a return from the persona’s own action, expand **Action and return**. See which features cited just the return and which also cited the acting decision. The links open the earlier judgment and the return record separately. **Open stdout** or **Open stderr** opens verified whole text, not an inferred continuation of an excerpt. [Read Mira’s inspection and its return](experience-and-action.md#miras-inspection-and-its-return).

For a visual choice, expand **Image inputs to this choice**. Images are in their original provider-input order. **Open image ↗** opens the retained image; **Copy address** identifies its exact bytes. **Named at this pause for the next choice** means the persona selected the whole image again. **Received again from the earlier pause** requires a verified fresh input, not merely that selection. **What the persona weighed** shows its own alternatives and interpretation; a receiving card compares the contextual values with the baseline supplied for that same model. **Read earlier pause ↗** goes to the recorded decision. See [Noor’s two visual choices and the received exhibit](../examples/ec1-energy-control/exhibit/).


In **Character Lab → Characteristics** (**Character Lab ↗** from a focused persona in the Focus drawer), **Next input** shows the values a new decision would receive (the Focus drawer’s inline **Living mind** card also displays the persona’s current 12-axis radar, top drives, VAD strip, and `Baseline` vs. `Contextual` basis right on the Stage). **Recorded appraisal** opens the earlier situational calculation. If the persona chose a deadline or an incoming event for reconsideration, Studio displays the condition and, when applicable, links to the event that met it.

### Browse issued editions

Browse issued editions directly in lane **03 Deliverables** on the Stage (narrowed to one work via the top-bar work scope filter when multiple works exist, or jumped to by title or reference via **⌘K** / **Ctrl+K**), or open the **Files** floating sheet (**⌘K** / **Ctrl+K** → **Files & artifacts**) and choose **Issued editions** (**Browse & tools** in a narrow sheet). Search by title, issuer, listed file path or exact reference. Choose **Open edition ↗** for the handoff you mean. The reference field also opens an exact delivery address as an edition. **Retained library** and **Workspace files** still open the separate retained and on-disk collections.

![Searching the selected activity for EC1-workshop.zip finds two editions with the same file revision, one partial and one claimed complete.](assets/studio-shared-issue-list.jpg)

The files in those two workshop editions never changed; the issuer’s terms and checks did. A file name, matching hash or full inbox copy cannot choose the edition for you. A listed record is a navigation aid. Before supplying issued bytes, Studio checks the accepted issuer choice and original file write, the public notice and any indexed copy for that issue. Missing or conflicting evidence leaves the issue unavailable; it does not substitute another edition or the retained-library file. An intact public issue is not proof of inbox receipt, an input read, later use or operator acceptance. See the [reflow handoff](../examples/ec1-energy-control/reflow/) for a one-file dispatch you can inspect unchanged.

**Files → Retained library** (**⌘K** / **Ctrl+K** → **Files & artifacts**) opens the folder structure chosen by the file authors. Open a folder to see its immediate children; **Up** goes one level back and **Library folders** returns to the root. A search in the sheet spans all folders within the selected scope and persona filter. A retained file, a file in the shared working directory and a member inside an issued ZIP are different things. In a narrow sheet, open a file to preview it and choose **← Library** to return to the folder. To inspect what a recipient actually received, open the delivery in **Delivery desk**: **Package files → Issued folders** browses its exact asset editions, while **Inside this archive → Package folders** browses the files within an issued ZIP; Studio does not unpack it into the shared library or move files on the personas’ behalf.

In the **Files** floating sheet, choose **Search library…** to search names, cues and qualifications. Enable **Include earlier revisions** to follow an old name to the original version or the current one. **Find in this version…** locates literal text or a regular expression. Open a match to inspect its exact lines or copy its byte selection. **Matching registrations…** shows library versions that retain identical content, including earlier paths.

Open **Files → Package reviews…** (or **Checks & reviews → Decisions & findings…** inside **Delivery desk**) to compare an issued delivery or a proposed set of exact file revisions. For a proposal, choose its reporting activity and enter any governing inputs, such as a replacement specification. Candidates indexed on the same files, inputs and brief appear first. Each page checks publication against the original reviewed set, notice, and either the accepted persona decision or the operator’s published record digest. The verified count is for this page; a missing proof is **Finding unavailable**, not a verdict. Expand **Compare constituent versions** to open the reviewed file and its selected counterpart. Each finding identifies its reviewer and whether the issuing persona named it in the delivery. **Operator decisions** shows the acceptance and change requests addressed to that edition.

Choose **Write review…**, enter the criterion and observed finding, choose the verdict and include any supporting references. The Studio keeps the draft if the brief changes while it is open. **Reload reviewed brief** lets you inspect the revision and decide whether to publish.

#### Read a finding from the timeline

1. In **Activity board → Live stream** (or from the bottom Activity timeline), choose **Read finding** on a review. For the original Exodus room, press **Ctrl+F** / **⌘F** (or **⌘K** → **Search workspace text…**), leave **All** selected, type `#1551`, then press **Enter** to find Eli’s review. **Published finding** names the reviewer, the issue and the criterion. Read what was supported *before* deciding what you can use.
2. Open `#1564` the same way. Both findings identify **Ravi · Issue #1544**, twelve files. The first says a recipient can find and distinguish the simulations; the second says **do not order the hardware** for a self-recharging 20 W generator. Neither is acceptance.
3. Choose **Review basis** for the brief, file revisions, governing inputs and cited evidence. Select a file revision to inspect it, or **Open package ↗** for the issued edition. **← Finding at #…** returns to the originating notice. A reviewer’s own attachments are offered separately. A review of **Proposed files** has no issued-package link, even if those files also shipped together. If verification fails, use **Check again** after restoring the missing evidence; Studio does not substitute another package.

To see **who issued the files**, choose **Issuing choice ↗**. The decision journal shows the issuer’s judgment *at issue*, before the finding. **← Finding at #…** returns to the same notice and keeps **Review basis** open if you were reading it. **Reviewer’s choice ↗** is a different route: it opens the persona decision that published the review. A human operator has no such persona decision; a proposed file set has no issuing choice. Neither route sends a message, publishes your review draft or resumes the issuer.

![Two readings from the original Exodus timeline: Eli supports using the simulations and advises against ordering the same edition.](assets/studio-finding-subject.jpg)

When a peer reviews an issue from another activity, the issuing timeline identifies the **return** as well as the original publication. The society history counts one published review, not two. Neither person joins the other activity. A matching wait can wake, but a stop stays a stop. [Follow Kit’s finding and what Arden later did with it](../examples/ec1-energy-control/#a-review-reaches-the-issuer-on-a-different-shift).

Open a retained STL and choose **Measure mesh…**. Select the axis to measure along and set the other two coordinates. **Measure line** reads the actual triangles. Select a span in the diagram or table to inspect its length. **Open receipt** identifies the input mesh, fixed coordinates and measured crossings. The source design supplies the coordinate unit.

Open **Activity board → Brief & files → Activity thread** to follow a separate activity a persona opened. The two briefs show where the need arose and where the work took place. **Open activity** selects it. **Requesting decision** opens the choice that issued the invitation.

Each correspondence card links the sent exchange and the recipient’s inbox entry. A returned delivery opens its exact edition and editable files. A requester review identifies the edition the persona accepted or declined. **First decision with this exchange** opens the accepted decision whose provider input contained the inbox event. **In inbox only** means the workspace has yet to record that supply. Choose **Follow requested activity** in **Activity board → Live stream** to return to the same request.

Choose **Reply to this message** on a persona’s message to quote it and send a response to its author. **In reply to** opens the exact exchange, including an invitation a persona answered. **With you** includes messages and invitations from named local operators. **Between personas** includes their invitations and contribution proposals. CLI users can pass `--reply-to experience:event-N@1` to `neural message`.

The conversation preserves authored line breaks. **Copy message** places the original text on the clipboard, including Markdown and spacing.

In **Character Lab → Relationships**, choose the persona whose account you want to inspect, then a counterpart. **Switch viewpoint** opens the other persona’s account of the same collaboration. Sent and received counts cover direct exchanges. Activity-wide entries identify contributions the observer could witness. Select a mark in the recent history or a cited experience to read the original exchange, follow its reply chain or open an attached record.

**Revisions** keeps earlier accounts, their stated scope and any reason for retirement. **Decision trace** follows one exact revision through the author’s accepted calls. It shows when the runtime supplied an address, when a full account actually reached the model, and when the persona requested a read or revised from that version. For a note the author attached to a direct message, expand **Shared edition received** to see the peer inputs that actually contained that version. Each entry opens the recorded input and decision.

In **Character Lab → Development**, a question shows how many direct responses still await the persona’s interpretation. Expand it to see where the persona tried it, which character it used and what it chose to watch for. Open each reply or delivery review beside the choice. **Interpreted ↗** opens the decision that recorded the persona’s judgment about that particular response.

An expanded question also shows the persona’s current disposition. **Follow-up after adoption** brings together the character change, a later decision that received it, who reported the outcome, and the persona’s interpretation. You can open each original record. The local comparison shows which numerical inclinations changed when both packages received that decision’s input. The report identifies a direct response when it has a target, or the later event’s place in the activity when it has none. [Ren’s recorded judgment and the host’s observation](assets/studio-development-follow-up.png)

Choose **Trace question history…** to follow a question across activities and revisions. **Record or cue** counts inputs, including reminders and search results. Choose **Full question inputs** to see only the accepted decisions that received the text of an exact question revision, through a selection, tool result or practice receipt. Each input counts once, even if it supplied more than one source. A decision that opened or applied a question need not have received its full text. **Practice trail** shows the owner’s opening, explicit uses, later reads and recorded findings, newest first. **Application record** opens the exact use. **Reply … also supplied** or **Operation receipt … also supplied** means that event, not just its address, was present alongside the application. A receipt need not contain the full command streams. When the owner committed a finding, its classification and actual interpretation appear separately. Open the accepted choice, its input or the character then in use to inspect further. `neural question-history development:ID@REVISION` returns the same trace: `full_question_supplied` on an input, `returns_supplied` alongside an earlier application, and `findings_recorded` on an interpreting decision. [Walk through Lumen’s example](experience-and-action.md#lumens-finding-on-a-review-method). A practice finding does not establish beneficial numerical development.

A retired question is marked **Closed**. Expand it to read the persona’s reason and open its **Closure decision**. An unanswered reply keeps its own interpretation status after the question closes.

### Which character made the switch?

In **Question history → Switch choices**, read **Input · epoch** first. That is the character supplied to the decision, even when the decision chose a different one. **Numerical paths…** opens that input’s appraisal and inclinations. The badge on the right identifies the epoch that the choice activated or restored. On Ren’s timeline, the choice at #64 received epoch 1 and activated epoch 2; the choice at #86 received epoch 2 and restored the original package as epoch 3.

![Ren’s two switch choices, with the input epoch to the left of the resulting epoch](assets/studio-question-switches.jpg)

Choose **Inspect later decisions →** for the new epoch. The comparison evaluates the two packages on each recorded input; it does not run another persona or test the quality of the work. **← Question history** reads the question again and returns to the same filter and page if available. A missing or inconsistent switch record leaves the accepted choice visible without a link to a generation. **Practice trail** is separate: the persona can try a method, interpret its result and keep the same character throughout. Compare [Ren’s switch choices](maturation-transfer.md#read-the-model-on-each-side-of-a-decision) with [Nell’s and Ravi’s practice findings](maturation-transfer.md#what-changed-in-the-exodus-room).

**Character Lab → Revisions** shows the initial activation, later adoptions and rollbacks for the selected persona. Choose **Inspect later decisions** on a change to see the decisions that actually received that generation. Under **Authored candidates**, **Try on recorded inputs** evaluates the candidate on inputs that received its preceding package. Both views run locally.

Use **Baseline**, **Contextual** or the activity picker to narrow the list. The changed and equal counts cover the displayed page. Select a decision to compare its signed inclination values and open an individual **Weight path**. **Sent reply** opens the persona’s words. **Replies and reviews** opens directly linked responses and their targets. **Decision events and provider records** includes the underlying tool results, accepted choice and public receipt metadata. An older receipt with inline provider output opens as **Provider receipt metadata**. **Save metadata…** saves that view.

**Character Lab → Comparisons** shows each sample’s judgment, proposed action, communication and uncertainty. **Current character** includes both comparisons with numerical inclinations omitted and comparisons of a received contextual response with that same character’s own baseline. The latter keeps the owner’s evidence and any option-specific inclinations in both samples. **Proposals** shows comparisons of proposed edits. **View encounter & feedback** opens the recorded brief and correspondence, the actual decision and its outgoing messages, and any directly linked later replies or delivery reviews. For a multi-case comparison, select the case you want. **Before the choice → Open shared image** opens the exact image supplied to both samples. You can inspect the shared inputs and each provider receipt. For a decision after a voluntary appraisal pause, **Before the choice** lists the alternatives the participant considered. In a new sample, **Conditional inclinations by option** shows that arm’s outputs for separately appraised options. The common-appraisal comparison is separate; neither view identifies a winning option.

In a contextual appraisal, **Received after that choice** links the latest later message or review from each correspondent. This compares arrivals with the information available when the persona last judged that appraisal applicable. If a versioned dependency changed, the inspector identifies baseline as the basis for the next input and opens the changed dependency.

In **Character Lab → Life history**, choose a persona to filter their attributed experiences by activity, feedback or character. **Participation** shows invitations, changes of commitment, handoffs, departures and group closures across that persona’s earlier and later memberships. Open an entry to inspect the original record. The inspector's **Change reasoning settings…** records a new model ID or effort on the same connection and preserves the persona's character and obligations.

The workspace lists responsibility handoffs alongside intended outcomes. An offer keeps the current owner in place. An accepted handoff names both participants, the exact transferred revision and the recipient’s decision. A stopped owner with unfinished work appears as a **Follow-through gap**. **Run** in the top bar (or **⌘K** → **Run workspace**) follows eligible work across the entire workspace, while **Activity board → Brief & files → Run activity** scopes execution to the selected activity tree.

Focus a work on the Stage and open **Responsibilities ↗** in the Focus drawer (or click **Responsibilities** in the **Activity board** floating sheet) to see which outcomes need follow-through, which have an active owner and which the owner marked complete. A formal departure releases unfinished outcomes. A volunteer’s recorded acceptance opens from their outcome card. **Invite again…** starts a new invitation after departure. The former participant chooses whether to return.

Choose **End activity…** on the board to record why the group is closing. The board keeps the prior commitments, exact unfinished duties and outstanding effects visible. **Reopen activity…** restores the ability to invite participants. Each returning participant can accept or decline the new invitation and choose whether to take an unowned duty.

Click the workspace switcher (`▾`) in the top bar (or press **⌘K** / **Ctrl+K** → **Switch workspace…**) to return to the Workspace Library of recently opened folders. When a run is active, the library opens in a second window. **Workspace settings → Back up workspace…** (**⌘K** → **Settings…**) saves a consistent archive. **Restore archive…** in the library opens a restored copy under the chosen parent directory. Shared files and external provider credentials keep their original local references.

The name entered during setup is recorded as the author of the starting profiles. The name in a workspace window’s title attributes its messages, invitations and reviews. [Open another operator desk](#working-under-another-operator-name) to use a different name, or supply `--operator NAME` when launching Studio.

### Who still holds an outside step?

Ending an activity does not cancel an order request, release a volunteer or report anyone’s work complete. In the **Responsibilities** floating sheet (**Responsibilities ↗** from a focused work in the Focus drawer), **Current outside steps** shows the register now. Each **Closure at brief…** card keeps a separate **Outside steps at closure** list. It records the editions when the activity actually ended, not when someone opened the confirmation dialog.

![In a disconnected Studio copy, Ada’s pickup is open at edition 4 but was held at edition 3 when the activity ended.](assets/studio-outside-at-closure.jpg)

- **Read edition … at closure ↗** opens the retained request, including the action the volunteer was asked to take. **Save files at closure…** saves just that edition’s attachments. It does not save a later packet, include a contributor’s private return, send instructions or confirm receipt.
- **Current request · edition … →** opens the Field desk. A volunteer can still report on an active request there. The new edition does not change the closure or resume the ended participation. **← Responsibility board** takes you back. **Open activity record** opens the timeline without addressing a new message to the requester.
- An empty list means no known outside steps at that closure. **Not recorded** means that closure did not retain a list. A known request with conflicting or missing status is **unavailable**, not unclaimed. Reopening and ending an activity again makes a separate record.

The same distinction is in `neural responsibilities WORK`: `outside_steps` is current; each dissolution’s `body.outside_steps_at_closure` is historical. [How the pickup and file checks were done](field-packet-trial.md#the-pickup-after-the-activity-ends).

### What did each persona agree to do?

In the **Responsibilities** floating sheet (**Responsibilities ↗** from a focused work in the Focus drawer), select a persona’s name. Read **Posted invitation** for what the sender asked and **Accepted contribution** or **Declined invitation** for what the recipient chose. A **Revised commitment** keeps the earlier words under **Previous wording ↗**; it does not change the original brief. **Invited again** follows an ended membership. An **Additional proposal** to someone already in the activity does not sign them up for that part or replace their recorded continuation. An arrival can still meet a wake condition they chose earlier.

![Kit’s invitation, Arden’s separate acceptance and Arden’s reason for stopping in the reflow activity.](assets/studio-participation-terms.jpg)

On the [reflow job](../examples/ec1-energy-control/reflow/), Kit asked Arden to own the PCB layout at **#686**. Arden chose its own scope at **#697**. **Incoming with this choice** links the addressed offer present in Arden’s saved input, not an inference from who posted first. **Choice ↗** and **Result ↗** open the records of the selected operation; **← Responsibility board** returns to the same person. A named operator’s post has no persona choice attached to it.

Expand **Recorded continuation** to read the participant’s reason for staying ready, waiting or stopping; a wait also shows its wake conditions. The member buttons show the board’s current participation record, not whether a call is running. The terms are pinned to the displayed journal event. If the activity changes, **At snapshot ↗** opens the earlier participation when its edition differs. **Refresh terms** rereads the journal. A missing or conflicting source is shown as unavailable, not replaced with somebody else’s commitment. Neither offering nor agreeing to a part proves the work was done.

For the same history without opening Studio, use `ai-personas neural --state-root PATH participation-terms WORK_ID PERSONA_ID`. This is inspection only: it does not send an invitation, run a model or wake the participant.

### Inspect a rejected response

In the **Activity board** floating sheet (**Live stream**), set the timeline filter to **Problems**. On a rejection choose **Inspect rejected response**. A rejected response is not a failed connection: the provider answered, but the runtime did not adopt the proposed continuation, reply or operations. A tool that ran and returned exit 1 is different from both.

- **Proposal** shows the runtime’s recorded reason and what the persona proposed. **Original response ↗**, **Provider receipt ↗** and **Notice body ↗** open the retained objects. A response that cannot be parsed unambiguously still has original bytes; Studio does not fix it up into a decision.
- **Input & citations** shows the experiences named for character maintenance alongside the observations in *this* frozen input. On the [stores task](../examples/ec1-energy-control/stores/), Kit received all 812 bytes of the clerk’s transcription. Its previous judgment cited the clerk’s message, but that message was not supplied again. Select **Open frozen input ↗** to inspect the actual selection. A binary file described by metadata is not a visual or text read.
- **What followed** shows this persona’s subsequent rejected responses through its next accepted choice in the same activity, if any. **Received notice** means the matching attributed notice was in that call’s incoming events, not just that the call came later. A receipt is not necessarily a citation or a repair. Follow **Inspect rejection … →** or **Read accepted choice →**; the return link takes you back to the refusal. **Refresh later responses** rereads the records without asking the persona to act.

On **Proposal** or a later response under **What followed**, expand **Resource maintenance** to see the author’s declaration, reason and any local operation IDs. For [Nell’s capture](experience-and-action.md#when-a-capture-counts-as-maintenance), the rejected proposal says **Change** and maps `freeze` to `workspace.bundle`; the next accepted response says **No change** and explains why. Neither label tells you whether the capture ran. Follow the timeline to the actual tool return.

Under **What followed**, expand **Compare inputs across rejection** on the response you want. Read the numbered entries that repeated unchanged, appeared in just one inbox, or kept their number but changed contents. Below them are the working note and the ordered reference and tool choices that actually reached the later input. Expand a nonempty list to see its entries. Studio reads these selections from the frozen input, not from the refused proposal; the two can differ. In [Nell’s example](experience-and-action.md#what-survives-a-rejected-response), four entries repeated, the refusal was the only later-only entry, and the earlier note and selections stayed in place. **Open later frozen input ↗** checks the call again before opening its input; **← Response at #…** rereads the response record. Neither action resumes work.

![On a disconnected copy, Kit’s frozen input contains the 812-byte transcription but not another observation of event 548.](assets/studio-rejected-response.jpg)

`ai-personas neural --state-root PATH rejected-decision EVENT` reads the same history. Missing evidence for the original response makes the record unavailable. A gap verifying a later call is reported separately, not substituted with a different decision. [Follow three refused citations and two unadopted invitation proposals](experience-and-action.md#an-earlier-citation-is-not-an-observation).

### Reread a teammate’s update to the desk

A persona can keep a teammate’s exact outgoing update from the activity roster even after a newer update replaces it. For a read that would otherwise be out of scope, the runtime checks two things: **the author published these words to the desk**, and **this reader received the complete record in a completed input**. The reader can choose the whole `object:` or a byte range. `shown_on_work_roster` next to the returned text identifies one input that carried it. This does not add the event to the reader’s inbox, open its parent message or subscribe anyone to future updates.

In the original [rotorless study](../examples/exodus-design-room/rotorless/#how-june-took-up-the-mechanical-work), open **Activity board → Live stream → Problems**, select **June**, and inspect the rejected response at **13:03:58 UTC (#716)**. In **Input & citations**, expand **#706 · Eli to the desk**. June had one inbox entry, Ravi’s delivery #709, and no selected resources in that input. Eli’s words about the flexure came from the roster. **Copy object address** copies the address of Eli’s update, not the address of the desk’s message to Eli. **What followed** shows June’s actual later choice, not what the corrected reader would allow today. For the same record without the window, use `ai-personas neural --state-root PATH rejected-decision 716` and inspect `proposed_roster_selections`.

![Studio distinguishes Eli’s words on the roster from the one entry in June’s inbox.](assets/studio-roster-update.jpg)

Recorded on a disconnected copy of the original activity. Inspecting this response does not resubmit it or wake June.

### Inspect reporting gaps

Open the **Usage** floating sheet (**⌘K** / **Ctrl+K** → **Usage & tokens**) and select **Selected activity**. The four cards show reported tokens, reported input, reported output and recorded calls. Read the coverage line beneath them: for example, **136,143 tokens on six of seven calls** is a measured subtotal, not an estimate for the missing call. Cached tokens are included in input. Price is separate; no price reported does not mean free.

Choose **Inspect reporting gaps** to see just the calls missing token counts or verified inputs. Select a persona row for details. **Local input ↗** opens the prepared snapshot; that alone does not show the provider received it. **Receipt ↗** opens the record attributable to that attempt. If the call index points at another call’s receipt, Studio explains why it cannot use it and omits that link. A failed call *can* report usage; an accepted call with damaged input evidence can still have an attributable token count. Neither is proof of an accepted effect. Choose **Refresh** to reread the workspace.

![On a deliberately altered copy, Studio shows six reported totals for seven calls and explains why it omits the unrelated receipt.](assets/studio-usage-reporting-gap.jpg)

Choose **← Full usage report** to see the accepted reasoning receipts, text and images supplied to verified inputs, and local tool results. In **Call receipts**, select a bar for its token components and source ranges. Select another activity in the activity picker inside **Usage** to compare it. **Workspace storage** measures the database and retained payloads.

### Report what happened with a library revision

Open an exact version in the **Files** floating sheet (**⌘K** / **Ctrl+K** → **Files & artifacts**) and choose **Feedback…**. Each report shows who published it, the reporting activity and its evidence. File links show the path, version and byte size. Command links show the input file and recorded exit code when available. Select a link to inspect its exact record. **Reply** addresses the author of that report. Published reports also appear in **Activity board → Live stream** in the reporting activity.

Use **Write feedback** to address the revision’s content author. Choose the activity where you made the observation, enter the result and add any exact references. **Publish feedback** records it under the operator name shown in the window. Reports are shared in the workspace. Each revision keeps its own history, including after another persona moves or relabels the file.

### Run a command and inspect its files

Open **Files → Command bench…** (**⌘K** / **Ctrl+K** → **Files & artifacts**). **Install** offers the published ngspice simulator and WASI Preview 1 programs from a local file or retained bytes. **Run** lists the workspace’s installations. Enter each argument in its own field, mount exact library revisions or byte objects under the filenames the program expects, and name the files to capture. **Use in command** on an open artifact adds it to the project.

**Install → Python** adds the published CPython 3.12 WASI module, with its bundled standard library. Personas can also use locally installed executables without registering a portable installation. In the activity timeline, **Command receipt** or **Tool receipt** opens the particular run, its actor, the actual executable and its captured files and streams. A nonzero exit and a missing output remain visible.

**Receipts** lists runs across activities and supports lookup by an exact resource reference. Each filtered row says what matched: for example, **File input · Named reference** for a staged edition, or **Captured output · Same byte address** for bytes captured after the run. A capture alone does not establish that the program created the file. A matching address does not establish that the run selected that edition, and staging an input does not establish that the program read it. Expand **Why this run matched** when a run has more than one match. Select a run or paste its exact receipt and press **Enter** to see its actor, literal arguments, exit status, missing files and byte counts. Open a named output, standard stream, input file or full receipt from the result. **Load as new run** copies the exact command into the editable form. Press **Run command** to execute it. The inspector links a previewed command file back to its execution receipt. A named output retains its file extension and uses the same viewer as a registered library file. For a waveform, select **Plot**, choose the time column for the horizontal axis and choose the series to display. Hover shows the original sample values. The table and export retain every row.

### Fast progressive workspace open and sheet caching

Opening large `neural.sqlite` workspaces stays responsive from the first frame via progressive background hydration, read-optimized SQLite connections, and targeted sheet caches:

- **Sub-second first-frame progressive workspace hydration** ([`data.rs`](../src/desktop/neural/data.rs), [`home_index.rs`](../src/desktop/neural/home_index.rs), [`neural.rs`](../src/desktop/neural.rs)):
  - **Phase 0 fast open** runs one bulk read-only `heads JOIN objects` projection (`fast_status`), loads active calls/effects, resolves delivery-cited assets only, and reads the newest `300` events plus lightweight event seeds so the Stage renders immediately while a top-bar `Syncing history` badge tracks remaining events.
  - **Background Phase 1 / Phase 2 backfill** enriches canonical status, full retained assets (single-JOIN cold load), characters, evaluations, candidates, and assessments in Phase 1, then backfills older events (`800`-event chunks) and accepted decisions (`300`-decision chunks) in Phase 2, prioritizing whichever slice an open sheet or focused view needs first.
  - **Off-thread `HomeIndex` & Drop Reaper**: `home_index::Builder` incrementally maintains `Arc<home_index::Index>` off the UI thread, and a dedicated `ui-drop-reaper` background thread drops replaced heavy snapshots so deallocation never stalls UI frames.
  - **SQLite read PRAGMAs, lazy 3D shaders & font-atlas guard** ([`artifacts.rs`](../src/desktop/artifacts.rs), [`theme.rs`](../src/desktop/theme.rs)): Read-only connections configure `PRAGMA query_only = ON`, `PRAGMA temp_store = MEMORY`, `PRAGMA cache_size` (`64 MiB` on the workspace monitor / `16 MiB` on sheet and ledger readers), and `PRAGMA mmap_size = 2147418112`, gating idle refreshes on `PRAGMA data_version`. `artifacts::Viewer` compiles 3D OpenGL mesh shaders lazily only when a mesh is actually displayed, and `theme::install_fonts` guards font-atlas installation per `egui::Context` so embedded fonts are registered once.
- **Progressive `< 40 ms` `FileRevisionLedger`** ([`delta/ledger.rs`](../src/desktop/delta/ledger.rs), [`delta/mod.rs`](../src/desktop/delta/mod.rs)): Phase 1 reverse-scans up to the newest `150` file revisions with deterministic IDs (`version_rowid` for retained assets and high-bit-tagged `event_seq` for workspace mutations) so selections survive background stitches; Phase 2 backfills older history in preemptible `≤ 12 ms` WAL-safe slices, with sub-millisecond incremental tail updates during live runs.
- **Cached, blob-free, and virtualized specialist sheets**:
  - **2-phase `Usage` (Storage & Activity)** ([`usage.rs`](../src/desktop/neural/usage.rs)): Publishes an immediate Phase 1 summary (storage file stats, `private_provider_output`, and SQLite header PRAGMAs in `< 10 ms`; activity invocation receipts without snapshot reads, prompt re-renders, or Base64/SHA-256 hashing in `< 100 ms`), then streams Phase 2 enrichment (single-pass 7-role `objects` bitmask with zero `dbstat` for storage; indexed enrichment for activity) and caches results across revisits until **Refresh**.
  - **Single-pass cached `Character Atlas`** ([`atlas.rs`](../src/desktop/neural/atlas.rs)): Loads adopted models and portrait architecture summaries in one read-only SQLite pass cached by persona identity digests so hypothetical **Edit inputs…** and spotlight probes evaluate purely in memory.
  - **Blob-free `People → Authored files` & `File history`** ([`people/files.rs`](../src/desktop/neural/people/files.rs), [`file_history.rs`](../src/desktop/neural/file_history.rs)): Queries metadata and `length(bytes)` without fetching file blobs until opened, caching up to `12` persona catalogs in **Authored files** and a 4-entry decoded preview LRU in **File history**.
  - **Persistent RO `Delivery desk` & `View` LRU** ([`delivery_desk/preview.rs`](../src/desktop/neural/delivery_desk/preview.rs)): Keeps a persistent read-only SQLite connection on its preview worker paired with an 8-entry `View` LRU and bounded provenance/blob/member caches for instant switching across package files and archive members.
  - **Virtualized `Workspace Find`** ([`workspace_find.rs`](../src/desktop/neural/workspace_find.rs)): Renders wide result lists through `ScrollArea::show_rows` so only visible rows are laid out per frame.
  - **Cached `Character Lab` & `Life & Bonds`** ([`character.rs`](../src/desktop/neural/character.rs), [`life.rs`](../src/desktop/neural/life.rs), [`relationships.rs`](../src/desktop/neural/relationships.rs)): Memoizes character counts, evaluated character states, life-history filters (`LifeCache`), and relationship event invalidation against the workspace event cursor to avoid redundant per-frame work.

## Historical workspace journals

The persona Character view shows observed maintenance since tracking began:
ordinary decisions, accepted fragment revision decisions, character transitions,
consecutive no-change choices and the latest attributed reason. These are activity
records, not measured maturation or a score. Older untracked decisions are not
silently counted as zero.

The Overview labels participation per task. **Working elsewhere** identifies an
active call or tool on another task; the persona inspector links to that task.
**Stopped on this task** records a local continuation choice, not a stopped
session or a finished result. The selected task lists the follow-up work that
personas actually requested, with each participant's current execution status.

Desktop refresh uses one coherent snapshot for tasks, results, questions,
conversation and session status. Inspection holds a read transaction instead
of the runtime writer lock while decoding history; its actual returned-byte
accounting is committed separately before the view is returned. Execution still
checks its own current state before acting. An open window must not serialize
model admission and result adoption behind repeated full-history UI reads.

Snapshot loading runs in a separate read worker. The controller can process
task selections and control requests while that read finishes. Only one snapshot
read is active per window; further requests are coalesced, and a result started
before a later UI action cannot replace the newer view. All panels and the saved
session binding are checked together before publication. This does not skip the
runtime's fresh checks when a control is actually executed.

Selecting another task supersedes the obsolete reply and loads its conversation
in the same snapshot as its other panels. Initial workspace and conversation reads
show loading text without continuously animating the entire window.
Other pending operations also show static status text and wake the window when
their worker responds. The running-session clock displays elapsed minutes and
redraws at the next minute boundary; recorded progress still appears immediately.

The pinned workspace reader keeps one decoded history between requests. Every
request opens a fresh transaction and compares its exact state epoch; a changed
epoch replaces the cached state. Operator checks, auxiliary records and the
current clock are still evaluated for each view. Successful lineage checks can
share already validated ancestors within that immutable projection; failures
are not memoized. Task selection can reuse unchanged decoded history without
reopening it. Closing or replacing the workspace terminates its read helper.
Starting work, unpausing a task and resuming a participant also request fresh
snapshots through that reader. Start checks the preceding session's outcome and
the task's current eligibility in one transaction, instead of decoding history
in separate helper processes. The read still checks current authority and state;
the control or session worker separately validates the exact supplied references
before applying a change. Control reads project only task inspection and session
status, so an unrelated result-panel failure cannot prevent a control's own
checks. A control read can wait for the reader's current snapshot, and opening
the mutation or execution worker remains a separate cost.
When the epoch changes, the reader decodes the fresh heads and reuses retained
sources, observations and messages only when their complete encoded contents
match the previously verified records. Changed records decode again; removed
records leave the cache. Current configuration, lifecycle, permissions and
projection checks still run. The cache retains memory for the latest decoded
history while the workspace is open; the first read still loads that history.

The internal `desktop-snapshot-server` accepts JSON lines tagged with
`kind: "snapshot"` (optional `work` and `session`, plus `conversation`) or
`kind: "control"` (optional `session`). Both requests only inspect state;
the control view executes no task action. Unknown tags or fields are rejected.
Use the desktop and pinned helpers from the same installation.

Desktop message projections retain complete displayed text, attribution, order
and exact file/history citations. They omit internal provenance graphs that the
window does not render; full message records remain available through the native
`conversation` and history interfaces. Refreshes continue to read fresh state,
but an inspection timestamp alone does not trigger a repaint of unchanged data.
State decoding and provider latency remain separate from UI response time.

For local rendering diagnostics, set `AI_PERSONAS_DESKTOP_TIMINGS=1`. The desktop
writes UI update durations, the previous frame CPU duration reported by eframe,
and repaint call sites to stderr. It logs no task text or provider data. This is
an opt-in diagnostic with its own overhead, not a whole-system performance score.

Feedback and question answers received during a run wait for existing calls and
tool commands to settle. New calls do not get ahead of that queued input while
tools finish; the next eligible decision receives the recorded instruction.

## Build and open

```sh
cargo build --locked --release --features desktop --bins
./personas --gui
```

`./personas -gui` is also accepted.

Rust 1.88 or newer and a native compiler/linker are required for building.
Linux builds need the usual X11/Wayland development libraries, including
`libxkbcommon-dev`; graphical sessions need an OpenGL driver. Folder pickers use
the desktop's XDG portal. macOS builds use the native SDK and Cocoa dialogs.
The optional `desktop` feature leaves CLI-only builds independent of GUI libraries.

`./personas` prefers the desktop app when installed and a graphical session is
available. `./personas --terminal` opens terminal onboarding. Existing commands
with runtime arguments keep their CLI behavior.

The app tries the bundled helpers beside its executable, then the workspace's
saved installation, then PATH. Each candidate must successfully inspect an
existing runtime before it can replace the saved installation. An explicit
selection in the window or with `--helpers /path/to/helpers` is checked the same
way and never falls back to a different installation. A packaged user
does not need Python or Cargo. The terminal interface still requires Python.

## Earlier progress journals

The following sections document the fragment-based desktop opened for an existing progress journal. The numerical desktop stores its own activities and evidence in `neural.sqlite`.

### Daily use

Existing workspaces appear first when the app finds several saved runtimes.
Search by folder name or task text, select a row to inspect its properties, then
choose **Open workspace** or double-click the row. The list shows task and session
counts and update times. The **Locations** panel filters all workspaces, recent
work, or unfinished setup. **Workspaces** returns to this browser when no work or
sign-in is running. **New workspace** starts a separate setup.

Workspace discovery reads the complete saved progress journal without a file-size
quota. The desktop uses the runtime's JSON parser for journals and helper replies,
without a separate nesting limit. Invalid JSON and duplicate decoded keys remain
errors; discovery neither locks nor rewrites saved progress.

Connect the account, choose a model, enter persona names and starting profiles,
and select a working folder. The model picker preselects the catalogue's default
model and reasoning effort; individual persona choices are optional. Manual
entry remains available when a catalogue cannot be loaded.

### Provider settings and API keys

Open **Settings → Providers** to configure OpenAI, OpenRouter, Anthropic/Claude,
or OpenCode Console (formerly Zen). Each provider has a separate masked key
field, default model and reasoning setting, **Save provider settings**,
**Check connection / load models**, and **Remove saved key**. Model discovery
does not perform inference or prove a model supports every request option.
Use the exact model ID from your provider, or enter it manually. `default`
omits the reasoning option. Anthropic also requires an explicit positive output
token maximum; its catalogue can supply the advertised maximum.

In workspace setup, choose the **Connection**, then select the workspace model.
Under each persona's **Model for this persona**, choose an individual model and
optionally a different configured provider. The setup review shows every
persona's provider, model, and effort. Starting a task uses those saved bindings;
there is no automatic provider or model fallback. Existing ChatGPT sign-in
routes remain available separately.

OpenAI, OpenRouter, and OpenCode use their documented Responses endpoints.
Anthropic uses its native Messages endpoint and a response-only tool carrying
the decision JSON. Stream completion and model identity are checked before
adoption, with native output retained for explicitly selected continuation.

Keys are stored in `provider-credentials.json` in the private progress folder,
with owner-only file permissions and atomic writes. This file is not encrypted.
Nonsecret defaults are stored separately in `provider-settings.json`. Keys are
not included in setup documents, UI snapshots, or run records. Only required
provider credentials are passed to the session helper; desktop inference keys
are excluded from the environment inherited by persona host commands. This is
not isolation from other processes running as the same OS user.

The workspace pins the exact credential fingerprint used during creation.
Removing its key prevents subsequent runs; restoring the same key enables them.
After saving a replacement key, **Apply connection** explicitly binds existing
personas to it. Keep their current model IDs and efforts, or choose to apply the
model and effort shown in Settings to every persona. While retaining model IDs,
**Reasoning effort for retained models** optionally sets one effort for all
existing personas. Leave it empty to preserve their individual efforts. This
also applies to Codex sign-in and does not reset work or change model IDs.
The selected provider must support the entered effort for every retained model.
Existing workspaces can
switch among the configured providers.
**Use Codex sign-in · keep persona models** switches to the existing Codex login
without changing the persona models. These operations preserve work and character
history and start no inference. An interrupted change retains its exact request;
**Finish saved provider change** completes that request before another run.
Later calls use the selected provider's destination; historical source revisions
retain their original attribution. Run credentials come
from current runtime bindings, including current persona overrides, rather than
the original setup document. Editing defaults alone does not change existing
personas. Provider keys are scoped to the selected progress folder.

A resumed persona whose previous decision was Stop or Pause shows **Ready to
reconsider** when it is currently eligible. Its **Last decision** remains visible
separately. Resumption does not rewrite that earlier choice or claim a new model
decision has already happened. A participant whose last decision was to continue
or wait, but whose current continuation and pending permission are both absent,
shows **Needs resume**. This can occur when a task amendment replaces the old continuation and
a later work pause consumes reconsideration before a new decision is accepted.
**Resume participant** remains available for that dormant participation.

An accepted host command without a published result is shown as **Tool result
pending**, including when its result belongs to another task. That recorded state
does not establish that a process is currently running; pausing or reopening the
desktop does not change this distinction.

Choose **New task** in the task outliner to start work, or **Add → Start
exploration** for voluntary conversation and exploration. Filter tasks from the
outliner, then select a persona on the right to inspect its properties.
**Conversation** shows attributed replies with formatted headings, emphasis,
and code;
**Files** opens **Recorded files**, including exact delivered files,
files cited in replies, and cited historical records. Select **Workspace files**
to browse the runtime's actual working folder. Both views preview files inside
the window; **Export recorded files** saves the recorded files and source records
into a new folder. **Questions** accepts replies with their basis;
**Activity** shows retained participant outcomes. **Sessions** lists the selected
task's current and earlier sessions, with recorded outcomes and session-specific
replies. The resizable **Session history** panel also opens individual sessions;
**Tasks → Show session history panel** toggles it. The file viewer uses that space
for previews. **Feedback** is in the task toolbar,
amendment and cancellation are in the **Task** menu, and participant resumption
is in the persona's **Execution** properties.

The compact workspace strip keeps **Overview**, **Personas**, **Conversation**,
**Collaboration**, **Files**, **Questions**, **Activity**, and **Sessions** in the
same location. Task views use the task selected in the outliner; they are disabled
when no task is selected. The workspace name and task identity remain available
in the outliner and status bar. **Workspaces**, task creation, and **Settings**
remain in the application menu. The right-hand inspector keeps task participants'
model and execution state visible.

### A connected view of the workspace

**Overview** opens first for an existing workspace. Its task/persona matrix shows
who participates in each task, including personas that currently have no task.
Search by task or persona, open a task from a row, or open a profile from a column.
The task outliner and properties inspector remain resizable while you explore.
Below the matrix, **Selected task** shows its brief, current participation,
recorded result status, delivery count, shared questions, persona-authored
progress reports, and replies to you. Reports retain their
self-assessed meaning. Open the full activity record, follow a reply into its
exact exchange, or move directly to collaboration, questions, and produced files.

On narrow windows the persona inspector moves out of the main reading area;
**Personas → Properties & execution…** opens all its controls in a separate panel.
On short windows the session strip contracts to its header, with **View history**
keeping every retained session accessible.

**Conversation → Messages in accepted order** includes both replies to you and communication between
personas. Arrows name the actual sender and recipient; filters select a person,
channel, subject, or phrase. Messages follow the accepted decision order, using
the message ID to order messages accepted in the same decision. No reply chain,
read receipt, agreement, or wall-clock time is invented from the subject line.
Sender and recipient links open actual persona profiles. **Read exchange** from
an overview reply locates and highlights that exact message, including on later
pages; an unavailable message leaves a persistent notice. Changing task clears
the previous task's conversation filters. An exported citation can open the
recorded-file browser filtered by the exact citing message identity.

**Your input records** shows the requester's retained feedback, explicit
replacements, and persona dispositions, and links to **Questions** for answers
and their stated basis. Where the disposition's accepted decision has a reply
to the requester, **Open reply from this decision** locates that exact message.
All requester replies from that decision remain individually selectable; sharing
the decision does not invent a message-level reply-to link.
Feedback is displayed in its supplied pending-first, newest-receipt order.
Receipt timestamps do not establish an interleaving with persona decisions, so
these inputs are not inserted into the accepted-message timeline. The current
task brief is not attributed to the user when its origin is absent from the
inspection. A handled or declined disposition records the persona's own status
account alongside the original feedback. Input dialogs retain their original task and question when the main
workspace selection changes; **Cancel** discards the draft without dispatch.
**Collaboration** shows a selectable connection map and directed communication
paths with message counts. Select a count to read that exact direction of exchange.
**Both directions in accepted order** includes the reverse path without changing
message attribution or order. This lets you read each side of a conversation;
it does not assign an inferred request/response relationship. The runtime's
message record has no general reply-to-message field. Explicit question replies
and requester dispositions retain their own recorded links.
Compact maps keep the counts in the path list below, leaving the diagram readable.
Large populations use the full list and can be focused by persona. The view shows
current accepted responsibility terms, proposal authors and their proposed
changes, current adopted arrangements, accepted history, and task dependencies.
Retained proposals that have been adopted are labeled accordingly. Missing
dependency ownership remains an accountability gap. Full provenance remains
expandable. A message and an acceptance remain different observations.

**Personas** is a persistent workspace with a searchable roster of all inspected
identities, including personas without task participation. It provides
**Character**, **Characteristic fragments**, **Fragment relationships**, and
**Work & supporting records**.
Task links open conversations, responsibilities, files, and activity with the
persona selected in the inspector. Profiles show semantic OCEAN and modeled VAD
descriptions and searchable current characteristic fragments. **Include historical
revisions** exposes earlier authored fragments with their provenance. Traits are
not converted into synthetic numeric scores. File heads, retired sources,
recorded authors, and exact references from the current character are distinct.
The references preserve ranges and representation; referencing part of a revision
does not designate its entire body or prove later supply. An unavailable character
account is not labeled as never authored. Transient modeled affect remains
separate from the baseline. Supporting knowledge, tools, skills, data, and factual
conversation records remain distinct from characteristic fragments. The profile
links to available task records; it does not claim a complete asset inventory.

**Fragment relationships** shows the recorded path hierarchy and navigable
qualification edges from `context.entries[].roles[].required_by`. Select a
reference to read its available body, author, incoming and outgoing qualification
links. Current character own-voice references remain visible separately. Identity
includes source, revision, representation, and range: a different range or revision
is never substituted for an unavailable exact body. Supporting-asset qualifications
are labeled separately, including in the fragment reading view. These are recorded
qualification relationships and path organization, not inferred topic similarity,
an inferred psychological model, or proof of later context supply. Historical
revisions are optional. Referenced bodies absent from the inspection remain
explicitly unavailable.
Hiding history retains the selected exact reference and explains that its body
is outside the visible filter, instead of selecting a different revision or range.

These views use the current runtime's saved inspection records. The new
`personas-session --state-root PATH --operator ID conversation WORK` command
provides the same communication and responsibility snapshot without inference.

## Opening and inspecting files

Open **File viewer** in the library or workspace, drop files onto Studio, or press **Ctrl+O** on Linux or **⌘O** on macOS. **Open by path…** accepts a local filename. You can also launch a group directly with `./personas --gui file.pdf notes.md` or repeat `--open-file FILE`. The separate viewer window keeps your workspace and selection available while you switch between files on its shelf. [File viewer screenshots](assets/studio-ui/file-views.jpg) · [Full-size format examples](assets/studio-ui/files)

The viewer checks recognizable magic signatures, ZIP container entries, content structure, exact filenames, and declared media types through a unified probing and multi-renderer pipeline. It recognizes formats even without file suffixes (such as unmarked PDFs, scripts with shebangs, KiCad S-expressions, or OOXML/3MF/ODF containers), reads UTF-8, UTF-8 BOM, and UTF-16 LE/BE text, and inspects archive members recursively in place. **Hex** (or **Actions → Inspect bytes**) shows exact offsets, hex, ASCII, decoded text, and a live byte **Data Inspector**; unrecognized binaries open here automatically with direct paging even for large files.

| File | What opens in Studio |
| --- | --- |
| Code & diffs (100+ languages) | Syntect syntax-highlighted source with virtualized scrolling, search, and wrap; unified/Git `.diff`/`.patch` hunk cards with dual line gutters. |
| Markdown & HTML | GFM Markdown with callouts, math plates, footnotes, YAML frontmatter cards, content-weighted tables, and H1–H3 outline; passive HTML editorial view plus bundled WeasyPrint + Poppler print layout. |
| JSON, JSONL, XML, YAML/TOML/INI/ENV | Searchable JSON tree (JSON Pointer copy), tabular/plot view, JSONL union-of-keys records, `roxmltree` XML/SVG DOM (XPath copy), config outlines, and KiCad DRC/ERC `.rpt` violation cards. |
| Jupyter `.ipynb` | Interactive read-only notebook with Markdown, highlighted code cells, inline PNG/JPEG/SVG outputs, stream folding, and tracebacks. |
| Graphviz DOT & Mermaid | Pure-Rust interactive diagram canvas (`.dot`/`.gv`, `.mmd`/`.mermaid`) supporting digraphs/graphs and Mermaid flowcharts, sequence, state, class, and ER diagrams. |
| XLS, XLSX, XLSM, XLSB, ODS | Workbook sheets, unformatted stored values, filtering, and numeric plots. XLSX/XLSM also have a split-pane [Formula Explorer](#inspect-a-workbook-formula). |
| DOCX, ODT, PPTX, ODP | Passive native reading view (headings, tables, lists, or slide selection) plus optional LibreOffice page layout when available. |
| SQLite | Read-only explorer for both **Tables** and **Views**, paged rows, **Schema** DDL inspection, and inline **BLOB** hex preview & copy. |
| VCD | Interactive Digital Waveform canvas (zoom/pan, scope tree, `Hex`/`Bin`/`Dec` radix, `X`/`Z` classification) alongside the [Timing register](#compare-two-logic-records). No HDL execution. |
| KiCad `.kicad_pcb`, `.kicad_sch`, `.kicad_mod`, `.kicad_sym` | Pure-Rust interactive **KiCad Vector Canvas** (layers, tracks/pads/vias/zones, symbols/wires, net highlight, scale bar, HUD overlays) + **EDA Structure** inspector + optional `kicad-cli` 9+ SVG sheets. |
| SPICE `.cir`, `.sp`, `.spice`, `.ckt` | Pure-Rust interactive **Circuit Topology** schematic canvas (electrical symbols, `K` coupled transformer arcs/dots, supply/ground rails, `.subckt` scopes, net highlighting, `.tran`/`.ac`/`.dc`/`.op`/`.meas` directives). |
| 3D meshes & OpenSCAD | Solid 3D viewport (orbit, pan, zoom, grid, wireframe, Dark/Paper mat, `Measure mesh…`) for STL, OBJ, GLB/glTF, and native `.3mf`; OpenSCAD `.scad` render inspection and operator `Render model…`. |
| SVG, raster & animations | Unified `ImageCanvas` with HiDPI SVG rasterization, zoom/pan/rotate, pixel grid (`≥ 400%`), **Checker** / **Paper** / **Dark** backdrop mats, cutting-SVG centerlines, and timed GIF/WebP/APNG playback. |
| MIDI, WAV & audio/video | Time-aligned interactive PCM WAV waveforms and Standard MIDI piano-roll score views; built-in `ffmpeg` 2×2 video contact-sheet adapter (MP4/WebM/MKV/MOV/AVI/M4V) plus FFmpeg audio waveforms and frame sampling. |
| Tajima `.dst` | Embroidery stitch-plan canvas with travel moves, hoop origin, and needle/thread measurements. |
| TTF, OTF, TTC, WOFF, WOFF2 | A type specimen from the selected font with Python and Pillow. Web fonts also use fontTools. |
| ZIP, TAR, ZSTD & archives | Recursive in-place browsing and member inspection for ZIP, TAR (including compressed `.tar.gz`/`.tar.bz2`/`.tar.xz`), and native Rust `zstd` (`.zst`/`.tar.zst`). Additional containers (7z, RAR) use system libarchive when installed. |

### Extensible multi-renderer file architecture

File classification, rendering, and view switching share a single modular architecture under [`src/desktop/renderers/`](../src/desktop/renderers/mod.rs), reused across **File Desk**, **Workspace Artifacts** (`Files`), **Delivery Desk**, **Focus Drawer**, and **File History**.

#### Probing, registry, and multi-view switching

- **Unified `FileProbe`** ([`probe.rs`](../src/desktop/renderers/probe.rs)): Inspects each file once (`probe_file`, `probe_bytes`, `probe_handle`, or zero-I/O `probe_path`) using a ranked cascade — magic bytes (`MagicBytes`), non-destructive ZIP container classification (`ContainerInspect` for OOXML, ODF, `3mf`, `epub`, `fcstd`, `whl`, `jar` without mutating seek offsets), BOM-aware content sniffing across the first 4 KiB (`ContentSniff` for shebangs, SVG, HTML, XML, `.ipynb`, diffs, KiCad S-expressions, Gerber, Excellon, SPICE, DOT, and Mermaid), exact filenames (`ExactFilename` such as `Makefile`, `Dockerfile`, `Cargo.lock`, `SHA256SUMS`), single and compound extensions (`Extension`, including `.tar.zst` and numbered Gerbers `g1`/`gp1`/`gl2`), declared MIME fallback (`DeclaredMime`), and UTF-8 / UTF-8 BOM / UTF-16 LE/BE encoding plus LF/CRLF/CR/Mixed line-ending detection.
- **`RendererRegistry` & `ViewerShell`** ([`mod.rs`](../src/desktop/renderers/mod.rs), [`shell.rs`](../src/desktop/renderers/shell.rs)): `RendererRegistry::standard()` evaluates every registered `FileRenderer` against the `FileProbe` and active `RenderProfile` (`FullDesk` or `InlineBounded { max_bytes }`), ranks matching offers by priority score, and renders via `render_with_fallback` so errors fall through cleanly with an inspectable diagnostics banner.
- **Multi-view switcher pills**: Whenever multiple representations apply to a file, the viewer header presents contextual switcher pills — for example `[Rendered | Tree | Table | Diagram | Diff | Notebook | EDA Structure | Source | Hex]` (showing the applicable subset such as `Document`, `Tree`, `Table`, `Records`, `XML Tree`, `Outline`, `Diagram`, `Diff`, `Notebook`, `Office`, `Image`, `Vector`, `EDA Structure`, `Source`, and `Hex`, plus any matching custom plugins). Switching views reuses the cached `RenderInput` without re-reading disk or losing the primary view, and universal `builtin.hex` always scores `10` so every file of any size remains inspectable.

#### Canvas-first minimal-chrome viewers

Across **File Desk** ([`file_desk.rs`](../src/desktop/file_desk.rs)), **Workspace Artifacts** (`Files`), **Delivery Desk**, and embedded `ViewerShell` previews ([`shell.rs`](../src/desktop/renderers/shell.rs)), Studio minimizes permanent chrome so 85–92% of the viewport stays dedicated to rendered content:

- **Unified `34px` sheet header & `32px` single-row viewer bar**: Replaces stacked toolbars with one compact header row carrying a capped 3-pill view switcher (+ overflow menu) and a compact amber diagnostics popover.
- **`Ctrl+B` (`⌘B` on macOS) collapsible sidebars & `36px` icon rail**: Collapse the File Desk open-files shelf, Artifacts library browser, or Delivery Desk inspector drawer down to a `36px` icon rail (Files, Checks & Reviews, Use & Limits, Provenance & Manifest) to inspect large schematics, boards, code, or media edge-to-edge.
- **Floating translucent HUD overlays**: Vector and media canvases (**KiCad Vector Canvas**, **SPICE Circuit Topology**, and `ImageCanvas`) render edge-to-edge with zero permanent vertical toolbar chrome, floating translucent layer/scope/zoom docks, scale bars, and on-demand inspector cards directly over the canvas.
- **Floating `Ctrl+F` (`⌘F`) Find & bottom-right info micro-pill**: In-view search floats at the top-right with `0px` vertical reserve, and a `22px` translucent bottom-right info micro-pill opens a **File Info & Provenance** popover (format, encoding, size, and verified SHA-256) on demand.

#### Built-in and native format renderers

- **Pure-Rust Interactive KiCad Vector Canvas (`builtin.kicad_canvas`)** ([`kicad/mod.rs`](../src/desktop/renderers/kicad/mod.rs), [`kicad/canvas.rs`](../src/desktop/renderers/kicad/canvas.rs)): Renders KiCad 5–9 `.kicad_sch` schematics, `.kicad_pcb` boards (tracks, pads, vias, silkscreen, Edge.Cuts, and exact triangulated copper zone meshes), `.kicad_mod` footprints, and `.kicad_sym` symbol libraries edge-to-edge with frustum culling, layer visibility toggles, interactive net highlighting, spatial-grid picking, a surveyor scale bar with cursor mm coordinates, and floating HUD overlays — with zero external binaries required (alongside `builtin.kicad_structure` and optional `kicad-cli` 9+ SVG sheets).
- **Pure-Rust Interactive SPICE Circuit Topology (`builtin.spice_circuit`)** ([`spice.rs`](../src/desktop/renderers/spice.rs)): Parses `.cir`, `.sp`, `.spice`, and `.ckt` netlists (including `+` continuations, `*`/`;` comments, `.subckt`, `.model`, `.param`, `.tran`/`.ac`/`.dc`/`.op`/`.meas`, and elements `R C L D Q M J V I E F G H K X S W`), builds a left-to-right signal-flow schematic layout with electrical symbols, coupled transformer (`K`) arcs and polarity dots, supply/ground rail classification, `.subckt` scope switching, and interactive net highlighting.
- **Code & Diffs (`builtin.code`, `builtin.diff`)**: Syntect syntax highlighting across 100+ languages with Graphite/Paper themes, virtualized line scrolling, in-view search (`Ctrl+F` / `⌘F`), and specialized fallback lexers for Verilog/VHDL, SPICE, Gerber, KiCad S-expressions, TOML/INI, and logs; Unified/Git diffs add dual line gutters and per-file hunk cards.
- **GFM Markdown (`builtin.markdown`)**: GitHub-style callouts (`NOTE`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`), inline and display TeX math plates (with one-click copy), footnotes, YAML frontmatter cards, content-weighted tables, task lists, local relative images, and a collapsible H1–H3 Heading Outline (TOC).
- **Structured data & EDA (`builtin.json_tree`, `builtin.json_table`, `builtin.jsonl`, `builtin.csv_table`, `builtin.xml_tree`, `builtin.config_outline`, `builtin.kicad_structure`)**: Virtualized searchable JSON tree (JSON Pointer copy) and array/dataset table + plots; JSONL/NDJSON union-of-keys record table; CSV/TSV interactive table, record view, and pan/zoom plots; `roxmltree`-backed XML/SVG DOM tree with tag/attribute pills and XPath copy; YAML/TOML/INI/ENV section outlines and KiCad DRC/ERC `.rpt` violation cards; and a pure-Rust KiCad S-expression **EDA Structure** inspector extracting board/sheet metadata, layers, component counts, and schedules even when `kicad-cli` is not installed. When `kicad-cli` 9+ is available (auto-discovered on `PATH`, `~/.local/opt/iris-kicad9-ppa/usr/bin/kicad-cli`, `~/.local/bin/kicad-cli`, or `/usr/bin/kicad-cli`), KiCad boards and schematics also render SVG visual sheets.
- **Notebooks, Diagrams & Office (`builtin.notebook`, `builtin.html`, `builtin.office`, `builtin.diagram`)**: Jupyter `.ipynb` viewer with Markdown, highlighted code cells, inline PNG/JPEG/SVG outputs, stream output folding, and tracebacks; pure-Rust interactive Graphviz DOT and Mermaid (`flowchart`, `sequence`, `state`, `class`, `er`) diagram canvas with zoom and pan; passive HTML editorial view (alongside WeasyPrint print preview); and passive Office readers for XLSX/XLSM/XLS/XLSB/ODS (including the split-pane **Formula Explorer** for XLSX/XLSM), DOCX/ODT, and PPTX/ODP.
- **Visual, 3D, Digital, Database, Audio/Video, Archives & Hex**: Unified `ImageCanvas` (`builtin.svg`, `builtin.image`) with HiDPI vector rasterization, zoom (`10%–1600%`), pan, 90° rotation, pixel grid (`≥ 400%`), and 3-way **Checker** / **Paper** / **Dark** backdrop mats; automatic **`ffmpeg` video contact-sheet adapter** (`builtin.ffmpeg_contact_sheet` in [`plugins.rs`](../src/desktop/renderers/plugins.rs)) generating local 2×2 timestamped contact-sheet PNGs into `ImageCanvas` for `.mp4`/`.webm`/`.mkv`/`.mov`/`.avi`/`.m4v` when `ffmpeg` is on `PATH`; PDF via Poppler (`pdfinfo` / `pdftoppm`); interactive VCD Digital Waveform canvas; solid 3D viewport for STL, OBJ, GLB/glTF, and native `roxmltree`-parsed `.3mf` meshes plus OpenSCAD `.scad` inspection; read-only SQLite browser for **Tables** and **Views** with **Schema** DDL and inline **BLOB** hex preview; interactive zoomable PCM WAV waveforms and Standard MIDI piano-roll views; Tajima `.dst` embroidery stitch viewer; recursive in-place ZIP, TAR, and native Rust `zstd` archive inspection; and paged **Hex** with search highlighting and a live **Data Inspector** footer (`u8`/`i8`, binary, `u16` LE/BE, `u32` LE/BE, `f32` LE).

#### Extending with custom renderers and JSON plugins

Studio supports two first-class extension paths:

1. **In Rust (`FileRenderer` trait + `RendererRegistry::register`)**: Implement [`FileRenderer`](../src/desktop/renderers/mod.rs) (`descriptor`, `score`, `render`) returning a `Box<dyn RenderedView>`, and register it via `RendererRegistry::register(Arc::new(MyRenderer::new()))`. Registering an implementation with an existing descriptor `id` replaces the earlier entry cleanly.
2. **Declarative JSON plugin manifests (`plugins.rs`)**: Drop one or more `*.json` manifest files (up to `256 KiB` each) into any of these directories (searched in precedence order):
   - `$PERSONAS_WORKSPACE_RENDERERS_DIR/*.json`,
   - `<workspace_root>/.personas/renderers/*.json` (workspace-local manifests, plus `./.personas/renderers/*.json`),
   - `$PERSONAS_RENDERERS_DIR/*.json`,
   - `$XDG_CONFIG_HOME/personas-studio/renderers/*.json`, or
   - `~/.config/personas-studio/renderers/*.json`.

   Directories are canonicalized and deduplicated; duplicate manifest `id` values keep the first discovered entry in alphabetical filename order. Each manifest requires a non-empty `id` (the `builtin.` prefix is reserved), `label`, non-empty `command` array (`[executable, arg1, ...]`), `output_kind`, and at least one matcher (`extensions`, `format_ids`, or `mime_prefixes`):

```json
{
  "id": "custom.spice-summary",
  "label": "Circuit Summary",
  "description": "Summarize SPICE netlist topology as Markdown",
  "extensions": ["cir", "sp", "spice"],
  "format_ids": ["spice"],
  "mime_prefixes": [],
  "priority": 95,
  "requires_tool": "spice-to-md",
  "env_passthrough": ["PYTHONPATH", "KICAD_SYMBOL_DIR"],
  "command": ["spice-to-md", "{input}", "-o", "{output}"],
  "output_kind": "markdown",
  "timeout_secs": 15,
  "max_bytes": 16777216,
  "supports_inline": true
}
```

- **Field reference & defaults** ([`ExternalPluginManifest`](../src/desktop/renderers/plugins.rs)):
  - `extensions`: Case-insensitive single or compound extensions (leading `.` stripped, e.g. `"cir"` or `"tar.zst"`).
  - `format_ids` / `mime_prefixes`: Case-insensitive matches against `FileProbe::format_id` or prefixes of `FileProbe::declared_mime`.
  - `priority`: Optional `i16` score (default `60`; built-in primary views score `78`–`94`, universal `builtin.hex` scores `10`).
  - `requires_tool`: Optional executable name or absolute path checked at registration time; if unavailable on the host, the plugin is skipped cleanly without surfacing broken tabs.
  - `env_passthrough`: Optional list of allowlisted non-secret library/runtime/data environment variables (`LD_LIBRARY_PATH`, `DYLD_LIBRARY_PATH`, `PYTHONPATH`, `FONTCONFIG_PATH`, `KICAD_SYMBOL_DIR`, `OPENSCADPATH`, `TZ`, etc.) forwarded into the sandboxed child environment.
  - `command`: Executable must be an absolute path or a bare command name resolved on `PATH` (relative paths containing `/` or `\` and NUL bytes are rejected). Arguments expand `{input}` (the staged file inside the sandbox directory) and `{output}` (the expected output file path). If `{output}` is omitted from `command` and no output file is written, captured `stdout` is used as the rendered payload.
  - `output_kind` (and optional `output_mime`): `"text"`, `"markdown"` (alias `"md"`), `"html"` (alias `"htm"`), `"json"`, `"svg"`, or `"png"`. Studio delegates the plugin’s output to the highest-priority built-in renderer in `RendererRegistry::standard()` (with recursion depth guarded so plugins cannot trigger nested plugins) or falls back to a native built-in text/Markdown/HTML/JSON/SVG/PNG view.
  - `timeout_secs`: Optional `u64` (default `15`, clamped to `1..=120` seconds).
  - `max_bytes`: Optional `u64` input cap (default `32 MiB`). Plugin outputs are also capped at `32 MiB` (`64M` pixels for PNG), and captured `stderr` diagnostics are tail-capped at `16 KiB`.
  - `supports_inline`: Optional `bool` (default `false`; set `true` to also appear inside bounded inline surfaces such as Delivery Desk previews).
- **Security guarantees**: Every declarative plugin executes directly without a shell inside a fresh, per-invocation isolated `TempDir` (`personas-plugin-*`, removed on completion) with a cleared environment (`env_clear()`) containing only a minimal absolute-directory `PATH`, `HOME`/`TMPDIR`/`XDG_CACHE_HOME` pointed at the temp directory, `LANG=C.UTF-8`, `LC_ALL=C.UTF-8`, any allowlisted `env_passthrough` entries, and `stdin` bound to `/dev/null`. On Linux, a `seccomp-BPF` filter (`PR_SET_NO_NEW_PRIVS` + `SECCOMP_MODE_FILTER`) denies `AF_INET`/`AF_INET6` network sockets with `EPERM` (while permitting `AF_UNIX` for local rendering IPC). On Unix, the plugin runs in its own process group (`process_group(0)`) and receives `SIGKILL` across the entire process group if `timeout_secs` elapses.

### Follow a document through an issued edition

Open the delivery and choose **Read document…**. Pick a Markdown file by its issued path. In **File preview**, choose a heading, use **Previous section** or **Next section**, or switch to **Section source**. **Copy section source** gives the original Markdown for that section, not a transcript of the rendered table. The file’s identity and qualifications are still available on the delivery desk.

![A section of the issued battery guide in Studio, with the battery, buffer and load endpoints beside the issuer’s limits](assets/studio-issued-document.jpg)

In **Reading view**, click a linked description or an unambiguous `code path` to inspect that file in the **same edition**. Hover to see the actual logical path and revision, which may differ from the words used to label it. For example, in the [fixed-electrode study](../examples/exodus-design-room/fixed/), the pumped-resonator link opens the simulation ZIP. The separate PCB link opens another guide; in its **Open the design** section, click **Fixed-electrode circuit and PCB** to inspect the original board ZIP. Use **← Back to document** twice to retrace that route. Reading a checker link opens its file, not a command. Unmatched names and external URLs in issued files are not launch actions.

![Hovering the pumped-resonator description shows the exact simulation ZIP in Ravi’s edition, beside his separate qualification for the PCB.](assets/studio-inline-edition.jpg)

**Files named here** still lists matching companions across the whole document, even if their names are outside the section on screen. For example, open `exodus/20W/START-HERE.md` in the [seven-file battery study](../examples/exodus-design-room/battery/). Open `exodus/20W/internal-battery-loop.zip` from that list, then **← Back to document** to return to the guide’s section. The ZIP is checked when opened; finding its path in a guide does not verify its bytes or endorse its contents. The edition’s own **Save** actions still verify the original at save time.

Plain relative Markdown links resolve from the document’s directory. An inline code span may also name a file from the edition root. If those readings identify different files, neither is offered for that mention. There is no basename search, URL fetching or command execution. Image destinations, URL-encoded links, anchors and query strings do not create file actions. A document inside a ZIP has its own sections, but is not a list of links to the enclosing delivery. Browse that ZIP for its companions.

The in-page reader uses top-level headings for sections (not headings quoted inside a list or code block). Its limits are 64 KiB of UTF-8, 256 sections and 16,384 parser events. Outside these limits, use the source preview or open the full file. These are display limits, not limits on what a persona can issue.

### Compare two logic records

Open a `.vcd` file from **File viewer**, or find it inside a delivery’s ZIP under **File preview**. In **Timing register**, select a record and click **Set reference**. Select a second record to see its before/after value and **cursor time minus reference time**. **Copy timing** includes the file name, SHA-256, signal identifiers, record numbers, times and signed interval. Use **Signals at cursor** to read the last assigned value of each declared name after that particular record, or **Source** to inspect the VCD text.

![The corrected shuttle issue open in Studio, with the charge command selected 5,000 microseconds after the clamp command](assets/studio-vcd-timing.jpg)

In the [rotorless study](../examples/exodus-design-room/rotorless/), open `finite-contact/electronics/eli_shuttle/electrical/switching/targets.vcd`. Pin record 4 (clamp goes high at 15,000 µs) and select record 5 (charge goes high at 20,000 µs): **5,000 µs**. The first three assignments share tick zero; they establish initial values, not three known transitions from low. This VCD is a target schedule. Compare the controller’s separately emitted `trace.log` to verify logic timing; neither file reports physical contacts.

Studio retains same-tick assignments in file order, including repeated values. Aliases with the same identifier share a value. A missing assignment is **not recorded**, distinct from `0`, unknown `x` and high-impedance `z`. Without a declared timescale the register reports ticks, not seconds. Preview limits are 8 MiB, 4,096 declarations, 32 scope levels, 256 bits per signal and 131,072 assignments. For unsupported input (for example real values or a `$dumpoff` recording gap), Studio offers source or paged bytes rather than a partial timing result. These limits do not change the issued file.

### Read a sideways PDF sheet

In **File viewer**, a retained PDF, a delivery’s **File preview**, or **Print preview**, click **Page … of …**. Count physical PDF pages starting at 1, not the printed labels: [Fig. 23B in the patent](../examples/ec1-energy-control/patent-reading/) is on PDF page **20**, drawing sheet **18**. Enter a whole page number and press **Enter** or **Open page**. An out-of-range entry leaves the current page in place. **Escape** dismisses the entry without jumping.

Choose **View: 90° right** to read that plot. **90° left**, **180°** and **Original** are absolute orientations. Paging keeps the turn; opening another document starts in its own original orientation. Use **Fit** or **Fit page** to see the sheet edges, then zoom to read the legend. This only turns the display. **Save this file…** rechecks and saves the exact issued member, not a screenshot or a newly rotated PDF. In **Print preview**, **Save PDF…** saves the generated print document with its original page sizes and orientations.

If the content of a registered file is missing, its library entry remains visible as **Bytes missing**, not zero bytes. The issue reader cannot substitute a working file or an earlier output. Restore the exact bytes before retrying Save.

![Page 20 of the patent open in Studio. The 90° right view makes the voltage axis, force axis and line key readable.](assets/studio-patent-sheet.jpg)

### Inspect a workbook formula

In a delivery’s **File preview** or the **File viewer**, choose an XLSX/XLSM sheet and **Formulas**. Enter the worksheet address (such as `D22`), or use **Previous** and **Next** to move between formula cells on that sheet. The address is not the data row number in a sorted or filtered **Values** table. **Copy expression** copies the text stored in the formula element, without adding `=`. Switching sheets starts at the new sheet’s first formula. **Save this file…** on a delivery still saves the original workbook, not the displayed cells.

![Full turns, cell D22: the stored strict-crossover expression and its saved result of 34. Studio has not recalculated it.](assets/studio-workbook-formula.jpg)

**Saved result** is what the file says, not a live calculation. An absent cached value, an empty value element, a saved zero and a cell with no formula are different. Shared and array records show the stored group or range when present; Studio does not invent an expression at every covered cell. The inspector follows local worksheet relationships, not tab numbers. An ambiguous sheet link is unavailable. A widely spaced sheet can have readable formulas even when its values would not fit in a rectangular preview. Formula inspection is bounded to 16 MiB of XML per part and 32 MiB across a workbook. It is a view of worksheet cell formulas, not an inventory of names, links or macros, or a safety check for opening a workbook in another application.

**Values** does not apply spreadsheet number formatting: for example, a stored `0.6` may be shown as `60%` by the author’s spreadsheet. Studio neither executes macros nor starts an office converter to recalculate a workbook it cannot read; it offers byte inspection instead. To test the calculation, inspect the file first, save a copy and change inputs in a trusted spreadsheet. The [rotary receiving check](../examples/ec1-energy-control/rotary/) shows how the issued `34` was checked separately against equality and the first complete turn strictly *over* the charge cost.

## Previewing produced files

The **Files** view includes downloaded references as well as authored outputs.
Workspace files are shared across the runtime's tasks. They are current disk
contents, not proof of authorship, formal delivery, acceptance, or completion.
Use **Recorded files** for attributed deliveries and citations. Each cited version
remains distinct; a citation does not establish formal release or completion.
This view uses the native result exporter in a temporary preview folder and
retains its exact bytes, source records, and qualifications. It refreshes when
the task's delivered or cited file references change. Previewing a file
does not resume a session or execute generated code.

Browse folders or search relative filenames, filter by format, and select a file.
**Expand viewer** gives previews the full workspace width; **Restore panels**
returns the task outliner and persona inspector. On narrower windows the persona
inspector yields space to the viewer; profiles remain available from **Personas**.
**Refresh file list** discovers new outputs. **Include hidden & cache files**
includes dotfiles, `__pycache__`, and `node_modules`. The browser reports unreadable
entries. Decoding happens on a worker; a late result cannot replace
the preview of a newer selection or another workspace.

- PNG, JPEG, WebP, BMP, TIFF, ICO, GIF, SVG and common scientific raster images render in the unified `ImageCanvas` with fit,
  zoom (`10%–1600%`), pan, 90° rotation, pixel grid (`≥ 400%`), and **Checker** / **Paper** / **Dark** backdrop mats.
- Markdown renders GFM callouts, inline and display math plates, footnotes, YAML frontmatter cards, headings, emphasis, lists, quotes, content-weighted tables, task lists, links,
  a collapsible H1–H3 outline, and highlighted code blocks. Workspace Markdown can display local image
  references relative to its folder; remote images remain explicit links.
  Inline HTML in Markdown remains visible text. Source view remains
  available. Source files use Syntect 100+ language syntax highlighting and selectable text.
- JSON opens as an expandable parameter tree with original values and units;
  the exact source remains available. Arrays of records, arrays of rows, and
  objects of scalar column arrays also offer a table and numeric plots. Nested
  datasets can be selected by their exact JSON Pointer, including escaped `/`
  and `~` in field names. Scalar arrays also have a value table. Structural
  discovery makes no claim about which dataset is a simulation result or whether
  it is valid. Named columns remain headers even when their names are numeric.
- Compiled WebAssembly files show the module’s imports, exports and function signatures. The viewer reads the declarations without starting the module. Select a timestamp under **Recorded runs** in the inspector to open the actual execution result for this exact revision. The activity panel also links each computation to its program and receipt.
- A persona’s OpenSCAD render links the editable source, measured STL, compiler, diagnostics and exact receipt. Open the source or the mesh in the **Files** floating sheet (**⌘K** / **Ctrl+K** → **Files & artifacts**) or directly from the Focus drawer to see the render in its inspector. The axis table shows the minimum, maximum and span in model coordinates. The activity timeline also opens the source and mesh directly, including outputs that have yet to receive a library name.
- To make an independent check, open an exact `.scad` source in the **Files** floating sheet (**⌘K** / **Ctrl+K** → **Files & artifacts**) and choose **Render model…**. Install the workspace compiler if requested, set any variable overrides and select the project’s companion files. **Render STL** opens the resulting mesh or its failure receipt. The inspector identifies the operator and keeps this check alongside earlier renders of the same artifact.
- CSV/TSV offer a paged table and a plot with selectable horizontal axis and
  series, alongside the original source and a copy action. Hover for exact values. Missing or nonnumeric values leave gaps;
  points follow file order. Header detection can be overridden. All rows remain
  available through page navigation, and plots use the complete loaded dataset.
- STL, OBJ, GLB/glTF, and native `.3mf` render in a solid 3D viewport with orbit, pan, zoom,
  fit, a grid, wireframe, and Dark/Paper stage mats. This is a geometry preview, without textures,
  animation, CAD constraints, or engineering validation. GLB is convenient for
  self-contained models inside packages. Local glTF can load adjacent buffers;
  remote buffers are not fetched.
- STEP first uses its native Open CASCADE renderer. If that renderer is missing
  or cannot decode the source, a same-name STL, OBJ, or GLB companion can be
  shown instead. The viewer identifies the companion and native failure; it
  does not label the companion as decoded STEP geometry. Cancellation stops
  preview work without starting a fallback.
- ZIP packages list their contents. Select an entry to preview it without
  extracting the whole package; **Back to archive** returns to the listing.

### Additional engineering and scientific formats

| Format | Compatible renderer | In-UI representation and limits |
| --- | --- | --- |
| DXF | Python 3 + ezdxf | Fitted modelspace drawing plus a [layer and circle register](#read-the-layers-of-a-dxf-drawing). Paper layouts, external references, proxy entities and CAD constraints are not represented by the drawing. |
| DWG | LibreDWG `dwg2dxf` + Python 3 + ezdxf | Converted modelspace SVG. DWG version and entity coverage depend on LibreDWG; unsupported objects and paper layouts may be lost. |
| Gerber / Excellon | `gerbv` for a single file; Python 3 + Gerbonara for issued ZIP overlays | The file viewer renders one layer. In the delivery desk, **Overlay CAM layers…** plots selected artwork and drills from one exact ZIP in common coordinates. Neither is a manufacturing check. |
| STEP / IGES | Python 3 + Open CASCADE (OCP) | Actual BREP decoded and tessellated to STL for 3D review. PMI, colors, constraints and assembly semantics are not preserved. |
| FreeCAD `.FCStd` | Python 3 + Open CASCADE (OCP) | Stored BREP members read directly from the archive without loading the FreeCAD document or executing feature scripts; geometry is tessellated to STL. All stored BREP members are combined; documents that store intermediate feature shapes may show overlapping historical geometry. Parametric history, visible-object selection and GUI state are not rendered. |
| HDF5 | Python 3 + h5py + NumPy | Dataset names, shapes, dtypes, attributes and complete readable supported values become a parameter tree with tables/plots where applicable. There are no application value, dataset-count, group-count or hierarchy-depth caps. Hard-link cycles are identified by object identity; aliases and unresolved soft/external links remain listed. |
| Blender `.blend` | Blender background exporter | Scene geometry exported to GLB with automatic execution disabled. Modifiers may be applied; animation, materials, lighting, render settings and custom properties are not fully represented. |

These are optional compatible renderers; no tools are automatically installed. The Python adapters are bundled read-only parsers and do not execute code embedded in the selected artifact. They use normal installed Python packages, including user installations, while ignoring ambient Python environment overrides and keeping selected inputs outside the script import directory. Blender runs with `--disable-autoexec` and a bundled trusted exporter. DWG conversion is version/entity limited, not universal. Missing dependencies and malformed inputs remain explicit errors. DXF, CAD and FreeCAD inputs have no application file-size, member-size, total-extraction-size or entry-count caps. Actual parser, memory and host failures remain explicit. Renderer diagnostics are retained without a display truncation cap. The runtime does not redistribute Blender, LibreDWG, gerbv, Python packages, or Open CASCADE binaries; these remain separately installed tools. The OCP bindings are Apache-2.0, while the Open CASCADE core has LGPL-2.1 with the Open CASCADE exception. Any future bundling or linking of those binaries requires a separate license review.

### Compatible renderers inside the window

**Viewer support** lists built-in viewers, registered compatible renderers, and
missing executables on this computer. A compatible renderer produces a derived
image or SVG that the native egui viewport displays with fit, zoom, pan, and
page/sheet/frame navigation. It does not open a separate application window.
PCB layer previews default to a dark background for silkscreen and outline
contrast; document and schematic pages default to light paper. The background
control remains available. Native drawing pages use a longest raster edge of
2400 pixels, independent of the drawing's physical dimensions.

| Formats | Compatible renderer | In-UI representation and limits |
| --- | --- | --- |
| PDF | `pdfinfo` and `pdftoppm` (Poppler) | Selectable pages, rasterized on demand. No interactive forms or embedded program execution. |
| DOC/DOCX/ODT/RTF, PPT/PPTX/ODP | `soffice` or `libreoffice`, plus Poppler | Document and slide pages. Layout depends on installed fonts. Workbook previews use the built-in sheet reader, not Office page conversion. |
| KiCad `.kicad_pcb` | Pure-Rust **KiCad Vector Canvas** + **EDA Structure** + optional `kicad-cli` 9+ | Interactive pure-Rust vector rendering of copper tracks, pads, vias, silkscreen, Edge.Cuts, and triangulated zones (zero external tools required), plus pure-Rust S-expression board metadata/schedules and optional `kicad-cli` 9+ SVG export (`PATH`, `~/.local/opt/iris-kicad9-ppa/usr/bin/kicad-cli`, `~/.local/bin/kicad-cli`, or `/usr/bin/kicad-cli`). 3D component models, DRC, and manufacturing checks are not included. |
| KiCad `.kicad_sch` | Pure-Rust **KiCad Vector Canvas** + **EDA Structure** + optional `kicad-cli` 9+ | Interactive pure-Rust vector rendering of schematic symbols, wires, junctions, and net labels (zero external tools required), plus pure-Rust S-expression schedules and optional `kicad-cli` 9+ SVG export. Only the selected source is staged for `kicad-cli`, so separate hierarchical sheets and linked assets may be unavailable. |
| MP4/MOV/WebM/AVI/MKV/M4V | `ffprobe` and `ffmpeg` | Built-in `ffmpeg` 2×2 video contact-sheet adapter (`builtin.ffmpeg_contact_sheet`) in `ImageCanvas` plus eight on-demand timestamp frame samples. The playback control opens the original media in a player. |
| WAV/MP3/OGG/FLAC/M4A/AAC | `ffmpeg` | Whole-file waveform. The playback control opens the original audio in a player. |

Renderer preparation and decoding run on the existing preview worker. Page images
are created on demand and cached for the selected document; only the active page
texture is retained on the GPU. Switching sources releases the document's temporary
cache after any in-flight work exits. PDF pages are rendered to a longest side of
2400 pixels, video frames fit within 1600 by 1000, and audio waveforms use 1600 by
400. These are display resolutions, not source-size limits. Audio waveform creation
and office conversion may still need to read the whole source before a preview is
ready. **Cancel loading** terminates an owned compatible-renderer process group;
replacement selections also cancel it. Incomplete conversions are not published
as cached pages. Generation checks prevent late results from replacing a newer view.

Converters receive a staged copy of the selected bytes; recorded exports retain
their digest verification. They run without a shell. LibreOffice gets a private
profile with macro execution and active content disabled and untrusted document
links blocked. Media decoding permits local-file and pipe protocols only. These
settings are not an operating-system sandbox. Renderer failures and diagnostics
remain inspectable; a program on PATH alone does not establish version or format
compatibility. No tools are automatically installed. For custom multi-view
renderers or sandboxed external JSON plugins, see [Extending with custom renderers and JSON plugins](#extending-with-custom-renderers-and-json-plugins); for external page-conversion converters, extend `native_preview.rs`.

File rendering depends on the format, its contents and the installed decoders. Very large plain text and unknown binaries support paged inspection. Images that exceed the display resolution are scaled. **Actions → Open in external application** and **Open with…** pass local files to the desktop. Recorded deliveries and archive entries are materialized from their exact bytes in a temporary directory for that purpose.

The format filter includes **Data & parameters**, **Electronics**, and **Audio & video**. Markdown offers rendered and source views. Local Markdown resolves images relative to its folder. When a specialized renderer is unavailable, Studio can show readable source or a byte inspector and the renderer’s diagnostic.

**Actions → Reload preview** retries the
selected source. **Cancel loading** dismisses a list or preview request; already
running decoding may finish, but its late result cannot reopen that request or
replace a newer selection. **Retry** explicitly requests it again. A failed or
cancelled list is not reported as an empty successful listing. Repeated external
open actions are disabled while application selection or launch is pending.

**Pause** stops further work and waits for current calls and commands to record
their outcomes. **Cancel task** retains results and records cancellation; it
does not mark the task complete. **Resume work** lifts a work-wide pause;
**Resume participant** handles an individual's stop, pause or missing current
continuation. It offers a fresh choice without accepting responsibility. Choose
**Start / Continue** separately to start model execution.

Closing a window that started work requests a pause and waits for the session's final record.
**Cancel closing** keeps the window open; it does not undo an already recorded
pause. No tray or background execution is started. Reopening restores saved
work without starting a model call.

## Saved progress and recovery

The desktop and terminal share `progress.json` and `interaction.lock` under
`$PERSONAS_LAUNCHER_HOME`, `$XDG_STATE_HOME/ai-personas-launcher`, or
`~/.local/state/ai-personas-launcher`. Discovery also checks progress journals in
the immediate subfolders of `$XDG_STATE_HOME` and `~/.local/state`, including
separately named terminal runs. It reads journal metadata without signing in,
opening runtime databases, or replaying requests. It does not search the rest
of the home directory recursively.

Use **Workspaces → Open another folder**, or
`personas-desktop --progress /path/to/journal` for other locations. An explicit
`--progress` or `PERSONAS_LAUNCHER_HOME` opens that location directly. Otherwise,
one saved runtime opens automatically and multiple saved runtimes appear in the
workspace picker. Existing runtime inspection does not require repeating setup
or loading the provider's model catalogue.
Only one window or terminal can control a progress folder at a time. Opening an
in-use workspace automatically shows live progress without taking its lock or
writing its journal. Tasks, activity, conversations, files, and sessions remain
readable and refresh while the controlling launcher runs. Work controls are
disabled in this view. Close the controlling launcher and choose **Reopen for
controls** to take over. Closing a viewing window does not pause the other launcher.
Appearance changes in a viewing window apply locally without overwriting the
controlling launcher's saved preferences.

Window appearance, size, and scale live separately in `desktop-window.json`.
Every task, session, feedback item, answer, amendment, and control keeps its
request identity before helper execution. Pending local inputs can be confirmed
with their original IDs. A session without a final record is never automatically
replayed. The UI can retain it in history before an explicit new session; the
runtime still enforces actual execution ownership and unresolved-operation holds.
Changing progress folders does not delete or reset their retained state.

Codex is searched on PATH and in common user, standalone, npm, NVM, and Homebrew
locations. The chosen home and state paths remain visible under Advanced.
Account status, model discovery, and sign-in use Codex's documented app-server
interface. Credentials stay inside the authentication helper and Codex; only
account metadata and temporary sign-in URL/code events reach the window.
Native sign-in likewise emits structured authorization events instead of parsed
terminal instructions. Login and model selection perform no inference.

The controller and display share immutable result and conversation snapshots.
Filtering and drawing messages borrow their records, including full provenance,
instead of copying the conversation on every repaint. Replacing a snapshot keeps
any frame already reading the previous snapshot consistent.
While a session runs, an otherwise idle window requests a frame once per second
for elapsed-time displays. Input and result events request an immediate frame;
loading and sign-in retain their faster animation refresh.

For host performance diagnosis, `AI_PERSONAS_RUNTIME_TIMINGS=1` enables structured
phase timings on stderr, including timings forwarded from native helpers through
the desktop. These contain phase labels, process and sequence identifiers,
elapsed milliseconds, and success flags. They exclude command, prompt, provider,
and credential bodies and do not enter persona context or durable work state.
Coordinator timings distinguish candidate selection, reservation, preparation,
and adoption; nested timings overlap and must not be summed as end-to-end time.

## Local bundles

After building all binaries on the target operating system, prepare the bundled document printer, then package Studio.

```sh
sh scripts/prepare-document-printer.sh target/release/document-printer
sh scripts/package-desktop.sh target/release target/desktop-bundle
```

Preparation downloads the interpreter and WeasyPrint wheels and prints a sample on the release host. The resulting bundle prints offline using GLib, Pango with PangoFT2, HarfBuzz, Fontconfig and the system’s fonts. The page viewer uses the Poppler utilities `pdfinfo` and `pdftoppm`. On Debian and Ubuntu the viewer utilities are in `poppler-utils`. On macOS the native libraries and viewer utilities are available through Homebrew as `pango` and `poppler`.

For a source build or a bundle prepared without the document printer, Studio can use an installed WeasyPrint 70 environment. Set `PERSONAS_PRINT_PYTHON` to the absolute path of its Python interpreter. Otherwise the runtime looks beside its executable for the packaged interpreter, then on PATH for `python3`.

The script refuses to overwrite an existing destination. On Linux, launch
`target/desktop-bundle/Personas`. The bundle includes a `.desktop` entry and SVG
icon; install its `bin` files on PATH and its `share` files under the matching
application/icon locations for an applications-menu entry. On macOS, open the
generated `Personas.app`. The bundle contains all four matching helpers and an
optional terminal launcher. Packaging performs no signing, notarization, or
publishing. Build and validate each architecture on its native operating system.

Keyboard focus and labeled controls use egui's AccessKit integration. **Settings**
provides dark/light appearance
and interface scaling. Windows and browser UI
support are not included in this release.

Font licenses and provenance are in `src/desktop/fonts` and are included under
`licenses/fonts` in local bundles. The fonts are embedded; no system font setup
or network download is needed when launching Personas.
