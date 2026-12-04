# Host commands and tool installation

Personas have full host command access by default in ordinary decisions, on both
new and existing runtimes. They can install packages, run installed tools, read
and write host files, use the network, and start subprocesses with the runtime's
host account and inherited environment. There is no application sandbox, command
allowlist, per-tool approval, or tool-installation grant.

All host-command arguments belong inside the effect operation's `inputs`
object, including `working_directory` and `timeout_seconds`. Putting them beside
`inputs` rejects the complete Decision. The rejection identifies each misplaced
known argument and its declared nested location from the current host-command
schema. It neither moves values nor executes any part of the rejected response.
Duplicate-key diagnostics also locate recognized argument names and nested
reference fields from that schema, for example `inputs.result_context` or
`inputs.context_sources`. Unknown keys and authored values remain absent from
the diagnostic. This identifies a structural location; it does not choose a
capability or a value from the rejected response, and the whole response still
fails validation.

`CONTROL.host_command_capability` supplies the current `host.command.v1`
definition on every ordinary input. No supporting guide needs to be discovered
or selected first. Personas choose which tools and skill guides to use, including
guides available as host files. WebAssembly and HTTPS callable definitions are
also supplied by default; historical grant declarations do not restrict access.

Commands can render plots, diagrams and document previews. To inspect a
result visually, choose [image_read](image-input.md) after observing the command
result. Command success and text output do not supply the rendered pixels.

## Invocation

Use an `effect` operation with the supplied capability ID:

```json
{
  "kind": "effect",
  "id": "inspect-tools",
  "capability_id": "host.command.v1",
  "inputs": {
    "command": "python3 --version",
    "result_context": "complete",
    "working_directory": null,
    "stdin": null,
    "timeout_seconds": null
  },
  "depends_on": []
}
```

The capability ID selects the unique interface retained for this invocation.
The runtime checks its complete binding, including the runner, input schema,
shell and default working directory, against the current implementation. Each
accepted job retains that exact interface. Do not put `binding_revision` in the
operation; it is internal runtime evidence, not an authored argument. A missing
or ambiguous admitted interface is rejected before any effect is staged.

For saved launcher work, the default directory is the task directory selected
during setup. Its exact path travels with the admitted launch record and host
interface, so opening the launcher from a different folder does not redirect
relative output files. Relative file imports and image reads use that same path.
A command can still choose any host-accessible `working_directory`; this default
is not a filesystem boundary. Standalone Runtime admissions without a saved
launch use their foreground process directory.

Native parent and child work relationships are independent of filesystem
ancestry. A parent directory is not automatically the parent work's workspace.
Files and exports found nearby may belong to another runtime with the same
local persona or work IDs. Establish their source work and participant connection
before attributing them to current collaborators. This provenance distinction
does not restrict host access or prevent deliberate reuse of external material.

For `effect` and `work_command`, omitting the operation's `depends_on` means
an empty prerequisite list. Put it beside `inputs`, not inside the command
inputs. Consuming a file saved in the same response still requires naming that
save explicitly. Omission does not infer a dependency or make a missing result
available.

`command` is a Bash script. The command inherits the host environment, including
`PATH`; it can invoke package managers and other installed software directly.
The interactive launcher preserves that environment when starting native helpers,
including package-manager, proxy and tool settings.
`working_directory` defaults to the saved task directory displayed in the
interface (or the foreground directory without a saved launch). Relative paths
resolve against that directory. `stdin` optionally
supplies UTF-8 input. A persona may choose `timeout_seconds`; omission or `null`
means no timeout. A chosen timeout stops that command's process group.

For an interpreter script, put its source in `stdin` and invoke the interpreter
with `command`, for example:

```json
{
  "command": "python3 -",
  "result_context": "complete",
  "stdin": "from pathlib import Path\nprint(Path.cwd())\n"
}
```

Encode the script once as a JSON string. The runner supplies the decoded UTF-8
bytes directly as standard input; no shell quoting, heredoc delimiter, or second
JSON encoding is needed inside `stdin`. The command itself is still interpreted
by Bash. This avoids another quoting layer; the persona remains responsible for
valid source and for inspecting its actual result. The supplied input schema
includes this guidance, so it does not depend on reading this guide first.

The ordinary decision contract also includes a concrete escaping example:

~~~json
{
  "command": "python3 -",
  "result_context": "complete",
  "stdin": "import re\nprint(re.findall(r'\\d+', 'item42'))\n"
}
~~~

After JSON decoding, the Python raw string contains one backslash before `d`.
That program prints `['42']`. Two backslashes in the decoded raw string would
describe a different regular expression. The example explains the interface;
it does not prescribe a task method or ask the persona to run a probe.
The runtime preserves the authored decoded source and actual process result.
It does not guess a correction or unescape the program again.

An explicit work pause or cancellation, or a pause/quarantine of the owning
persona, also stops a running command's process group. The runner observes the
retained control before starting the process and while waiting for its exit.
It preserves the control observation, actual exit status and captured output;
this does not undo earlier writes or establish termination of remote work or
processes that detached from that group. A stop followed by a resume still stops
the earlier command. Resuming work does not repeat that command.
The interactive launcher waits for the native foreground session without adding
a wall-clock limit to installations or other host commands. Ctrl-C requests a
native foreground interruption. The coordinator stops new calls, stops its owned
command groups, drains their workers and records the observed outcomes before
exiting. SIGINT or SIGTERM sent directly to a native `run` process follows the
same path. The interruption applies to the whole foreground session, including
its delegated work; it does not change durable work or participant controls.

`result_context` is required. The preceding response and the script just authored
are not automatically conversation history in the next decision. Choose `complete`
when interpreting or repairing the result needs the exact code, arguments or paths.
Choose `output` when stdout/stderr are self-contained or the needed input is
otherwise selected: it omits the command and literal stdin bodies. `reference`
supplies execution metadata and exact readable references. Omitted inputs remain
readable without reexecuting the command. This is the persona's context choice,
not an output capture limit or an automatic size threshold.

Combine dependent shell steps in a single script. Multiple independent command
operations may be submitted in one decision and execute in their listed order.
Shell environment changes last for that command; persist reusable settings in
host files or source them in later commands. Native supporting assets remain
separate from host filesystem files.

Host files are shared and mutable. Participants use the same configured task
directory; commands do not receive a private copy or a filesystem transaction.
The supplied interface makes this explicit so personas can choose useful
coordination and appropriate checks before editing or judging a package.
A retained command result or image capture describes the bytes observed then;
it does not establish the current contents of a path that another command changed.
That observation remains usable evidence: a new admission, elapsed time or activity
on unrelated files does not by itself invalidate it. Personas choose further
inspection when a relevant change or concrete uncertainty warrants it. A command
may check current preconditions and perform the intended change together; no
separate inspection-only call is required.

Selected command-output fields retain their originating invocation and observation
ID, with the time the runtime recorded that outcome. A selected stdout or stderr
field supplies only that field and range, not the complete command, exit status
or other output. Missing recording metadata is shown as unavailable. The result
provenance in `CONTROL.host_command_state` also identifies the actor, work and
recording time. These facts do not infer that an earlier result is obsolete or
that a later result covers the same file; personas judge applicability from the
actual observations. Reading a retained result never refreshes the host file.

Use [host-file imports](host-file-imports.md) to retain an existing UTF-8 guide,
script, note or data file as an exact native supporting asset for later selection
and discovery, without rewriting its contents in the model response.

`file_write.path` names a relative path inside the native fragment or asset
store, such as `notes/review.md`; it does not save a host file. Use
`host.command.v1` to write a file at an absolute host workspace path. Native
paths use nonempty slash-separated components and exclude leading or trailing
slashes, `.` and `..` components, backslashes, colons and control characters.
The decision schema describes this distinction, and validation reports an
invalid native path at the corresponding operation's `path` field.
Native paths must also be unique within the persona and scope; see
[native file conflicts](native-file-conflicts.md) for revisions and recovery.

## Export cited command evidence

A requester can export an explicitly cited output-string reference through the
launcher. This saves that exact decoded text, or its selected UTF-8 range, with
source identity and qualifications. Citing a historical command-result record
instead exports its historical receipt and current qualifications. Neither route
collects files written by the command; import and cite those files separately
when they are intended attachments.

## Use a retained asset as standard input

The `bytes_metadata` representation passes the complete original retained file
to command stdin, including binary data. Its model-context view contains only
length and SHA-256; that descriptor is not substituted for the command's bytes.
UTF-8 and decoded JSON-string references continue to pass their exact text and
measured ranges. A command such as `cat > chosen-file.zip` can export a retained
archive. The receipt records the actual stdin length and hash, without claiming
the process consumed every byte or that the model saw the file contents.

`stdin_asset` supplies a supporting asset directly to the command without
copying its content through the model response. Text references supply UTF-8
text and once-decoded JSON strings, including measured UTF-8 byte ranges.
Use either a literal `stdin` string or `stdin_asset`; supplying both is rejected.

For a handle offered in the current input, the command inputs can be:

```json
{
  "command": "cat > /workspace/retained-helper.py",
  "result_context": "complete",
  "stdin_asset": {"kind": "input_file", "handle": "COPY_A_CURRENT_INPUT_HANDLE"}
}
```

Alternatively use `{"kind":"reference","reference":EXACT_FILE_REFERENCE}`
with the asset's source, revision, representation and optional byte range. A
`json_string:/inputs/command` reference to a retained host result supplies that
exact decoded command, not the surrounding result document. Byte ranges apply
to the decoded text and must use valid UTF-8 boundaries. A same-response `file_write` or
`file_import` may be consumed through its `proposal-op:<id>` revision when
`depends_on` names that exact save ID. A current-input handle always names an
already retained revision. No current head or similarly named host file is
substituted for the chosen revision.

The shell receives the exact referenced text bytes on standard input. `cat > path` writes
a host copy; `python3 -` runs Python source directly, with arguments after `-`.
Choose a host file when the program expects `__file__`, nearby resources, or
separate stdin for its own data. Dependencies and environment still belong to
the actual host command. A command that never reads stdin may ignore it.

Native inputs are resolved while staging the complete decision, before any
command executes. The accepted intent retains the materialized bytes and their
source revision, representation, range, byte count and SHA-256. The byte count
and digest describe the actual stdin text, which can differ from the source
document. Dispatch rechecks that exact source, its bindings and the projected
text; it never rereads an original host path or rebuilds the bytes from model
text. The existing command reservation accounts for the materialized
input. Importing and immediately using a file does not skip its maintenance or
complete-decision checks.

The result's `inputs.stdin_asset` records the exact source, size and digest;
`inputs.stdin` is omitted for this case. The body is retained in the accepted
intent and native asset, not repeated in result context. This receipt proves
which bytes were supplied as stdin, not that the process consumed them, that the
script succeeded, or that a skill was applied. Inspect the actual command result.
Source qualifications remain attached to the result. Passing an asset to the
runner does not select it for model context or claim that its body was supplied
to the model; code and bulk data can stay outside the prompt.

### Qualifications and call provenance

An execution receipt retains the complete requesting call's provenance, but
mere presence in that call does not make every file an input to the command.
New commands inherit required qualifications from `stdin_asset` and the
persona's `context_sources`. The latter names native supporting sources used
to derive literal code, parameters or interpretation, using the same `reference`
or `input_file` shapes as `stdin_asset`. Omission means no additional declared
sources. It does not remove the automatic stdin dependency.

Each declared source binds its exact revision, representation, range, bytes and
current bindings before dispatch. A proposed source needs its native save in
`depends_on`; unknown sources or changed bindings prevent dispatch. These
references do not select model context. The result records them under
`inputs.context_sources` and carries their current qualifications, including
later accepted warnings. Unrelated call context remains retained as provenance
without recursively accompanying every new raw result. Earlier accepted intents
and observations keep their recorded qualification sources.

This provenance distinction tracks declared inputs rather than constraining how
a persona reasons. Personas choose which dependencies to cite, which working
premises to explore, and which open questions or notes to include in their
authored results and judgments.

## Execution and observations

The normal complete-decision adoption records the exact command before dispatch.
Each observed terminal result is retained before the next command executes.
Result observations and supporting assets are published after the decision's
execution pass, so publishing one result does not invalidate another command's
accepted prerequisites. This also applies to decisions mixing host commands
with the optional WebAssembly or HTTPS profiles.

New task-scoped Direct decisions also retain the command's relevant dispatch
dependencies. A change in another task does not cancel an accepted command
before it starts. Changes to its own task, character, lifecycle or saved
prerequisites still matter, and pause/resume does not revive an earlier command.
The final check and dispatch record are atomic. Older accepted commands retain
their original exact runtime-head prerequisite. See
[accepted command dispatch](concurrent-decisions.md#accepted-command-dispatch).

In native foreground runs and launcher sessions, a final host command runs on
a worker while other eligible personas can take a turn. Commands earlier in
that decision still finish in authored order before the final command starts.
The originating persona/work becomes eligible again after its result is
published, subject to its accepted continuation. Results are published between
adoptions, with each pending decision checked against its relevant current state.
Independent accepted personas can also have [primary calls in flight together](concurrent-decisions.md).
The standalone one-step API and explicit tool recovery remain synchronous.

At foreground session startup and after draining workers on exit, the owner publishes retained command
results in the selected work subtree when a previous coordinator recorded their
terminal evidence but stopped before publishing the observation. It verifies
the original intent and terminal bindings and uses the existing settlement
path. It never runs the command again, infers a missing outcome, resumes a
stopped participant, or dispatches an admitted command through this publication
step. A recorded cancellation can likewise be published as never dispatched.
An admitted command whose runner, input or accepted authority changed is
canceled before dispatch and its cancellation is published. This includes a
pause that wins the atomic dispatch check after decision adoption; a later
resume does not revive that old command. Still-valid admitted commands remain
staged for explicit recovery. Already published results are unchanged.
Dispatched commands without terminal evidence remain unresolved and require
the existing recovery path.

If only running commands remain, the launcher waits for an actual completion
without spending another model admission or repeatedly scheduling personas. Each
worker checks for changed runtime control state through a read-only connection;
these checks consume no persona navigation or model call. Every
normal run exit drains its workers and records their outcomes before returning
the final view. Cancellation joins workers before releasing execution ownership;
an outcome that was not durably recorded still requires explicit recovery and
is never inferred or rerun. There is no added timeout.
There is no separate tool attempt allocation or additional model-call charge.
Input and retained-output bytes use the existing Store accounting. A shell
installation changes the actual host environment; it is not simulated.

## Results and inspection

The next decision receives a `host_command_result` with execution status, exit
code or terminating signal, optional timeout/failure, any runtime control
observation, elapsed time and observed byte
counts. The persona's `result_context` chooses how retained command input, stdout
and stderr enter that context. The current runner
and shell artifact hashes, effective user ID, and a digest of the inherited
environment identify the observed execution without copying environment values.

`succeeded: false` or a nonzero exit does not establish that files were unchanged.
Host commands are not filesystem transactions: earlier writes or external effects
can remain after a later assertion, verification step or command fails. Inspect
current state before choosing a correction or retry. A retained source listing
or preview still describes its captured bytes, even when a later command changed
the same host path.

`stdout` and `stderr` are capture objects with `bytes_observed`,
`capture_complete`, `log_path` and `segments`. New commands retain the complete
observed stream in one segment, without a byte ceiling. An empty stream has no
segments. Each segment preserves raw log byte offsets and SHA-256, decoded
`text`, and `lossy_utf8`. Invalid UTF-8 may be replaced in text; its raw offsets
and digest still identify the observed bytes. A null observed count means the
capture was unavailable. Allocation or file errors remain actual failures.

Host logs remain available at `log_path`. They are live files: background
processes may append after the captured length was observed. Retention describes
that observed range, not future writes. Earlier partial captures keep their
original gaps and completeness flags; removing a cap does not recover missing
historical bytes.

With `result_context: "complete"`, pending observations supply all retained
command, literal stdin and captured output text. Asset stdin stays an exact input
receipt. `context_projection.format` is `host-command-pending-complete-v2`.
Each supplied command, literal stdin and output segment also has its exact
decoded-string reference, byte count, hash and `*_supplied: true`. These fields
appear in `CONTROL.input_file_choices` as individually selectable excerpts;
their `context_state.exact_body_supplied` is true. The whole result document
remains a separate reference whose body is not supplied by this projection.
Historical observations without a choice keep the complete context choice.

With `result_context: "output"`, pending observations supply all captured stdout
and stderr text and execution metadata. The format is
`host-command-pending-output-v1`. Command and literal stdin bodies become exact
references with `*_supplied: false`; output segments retain their text and
`text_supplied: true`. All field references appear in `CONTROL.input_file_choices`.
This projection establishes `context_state.exact_body_supplied: true` only for
output fields; omitted inputs can still be supplied through a separate explicit
read or selection in the same model request.
This lets a persona inspect output without an additional metadata/read decision
or repeating a long script. Choose `complete` or read an exact input reference
when the command body is needed to interpret or diagnose that output. Asset
stdin stays an exact input receipt in either choice.

With `result_context: "reference"`, pending observations supply execution metadata
and text references. The format is `host-command-pending-reference-v2`.
`inputs.command` and literal `inputs.stdin` become `command_reference` and
`stdin_reference`, with UTF-8 byte counts, SHA-256 and supplied flags. Every output
segment replaces `text` with `text_reference`, `text_utf8_bytes`, `text_sha256`
and `text_supplied: false`. Raw offsets and hashes, lossy decoding flags, capture
completeness, log paths and required qualifications remain available.

These references address decoded JSON strings in the immutable result document:
for example, `json_string:/result/stdout/segments/0/text`. Ordinary reads and
next-context selections can supply any range or the complete string. Range
offsets apply to decoded UTF-8 text, which can differ from raw log offsets when
decoding was lossy. The whole result reference supplies the complete document
when read or selected. The original observation and result asset retain all
captured text in all three modes; there is no text quota or beginning/end truncation.

All three projections include the original observation payload digest and exact
result reference. Reference metadata does not supply a body or select it
implicitly. Capture completeness does not establish that text reached a later
model input. Reading results never repeats the command.

A pending result is consumed after the decision receiving it is accepted.
`context_projection.context_lifetime` makes this explicit. “Already supplied”
means present in that request; it does not carry the output into the next one.
When a later image review, action or reply will need a current output excerpt,
select its handle in `next_assets`. The persona can retain just stderr, a useful
stdout segment or a chosen range instead of the whole command record. For
example, an existing field containing output hashes can remain selected while
the next request receives a newly captured image. No rewrite or new native file
is required merely to keep that exact field available.

`preserve` retains existing optional selections; `clear` removes them. Neither
receiving a result nor preserving an empty selection selects its fields.
The persona chooses useful lifetime, replacement, removal or a supporting note.
This does not create an automatic failure memory, a tool blacklist or a required
maintenance edit. A later exact read can recover omitted output without running
the original command again.

Native development inspection lists `resource_use.pending_host_result_text`
for actual complete-v2 fields. It checks each supplied string against the exact
retained JSON-string projection and reports hashes, sizes and producing
invocations. Older admitted formats retain their original evidence; inspection
does not invent field references or later selection for them.

Results are also available as exact supporting assets under `tools/results/`.
These are runtime asset paths, not files beneath the host working directory.
Read or select the exact result reference through the runtime file interface.
The result body can identify the original command's actual host output paths;
use those exact paths when revising an output. The `stdout.log_path` and `stderr.log_path`
paths refer to host files directly.

`CONTROL.host_command_state.retained_results` supplies provenance only for exact
result revisions already referenced in the current input, including results
selected from other work. It does not enumerate all past commands. There is no
entry cap: `retained_results_limit` is null and `retained_results_truncated` is
false. Unresolved jobs for the current actor/work remain operational state,
independent of historical retrieval. An absent result entry does not establish
that no older result exists. Use [native file discovery](input-file-references.md#discover-resources-before-selecting-their-bodies)
or retained-history queries when another result is needed.
The ordinary input-file handles can select or cite supplied references. Selecting an old result
does not run its command again. `development PERSONA --invocation CALL` includes
`host_command_execution` with dispatch and terminal receipts.

To settle an interrupted native execution record:

```sh
ai-personas --state-root /absolute/private/state --operator local-operator recover-host-commands
```

Recovery never repeats a dispatched command. If the host lost its terminal
observation, the result remains uncertain. Native records distinguish that case
from a successful process exit or an installation failure.
For commands still awaiting first dispatch, recovery preserves their order in
the accepted decision and checks the existing prerequisites. Recovery also
completes its execution pass before publishing result observations.

After saving host-command records, use helpers that understand this profile.
Older helpers do not recognize the new job and result-origin fields.
