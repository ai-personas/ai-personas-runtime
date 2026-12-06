use ai_personas::{
    files, launch, protocol, provider,
    runtime::{
        self, Config, DirectProviderSettings, Mode, NeedInput, PersonaImport, PrepareRequest,
        Profile, Runtime, Seed,
    },
};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "ai-personas",
    version,
    about = "Explicit, transactional local AI Personas application"
)]
struct Cli {
    /// State directory (required for neural subcommands). Relative paths and symlinks resolve to the actual directory.
    #[arg(long, global = true)]
    state_root: Option<PathBuf>,
    /// Operator attribution, never persona authorship or proof of external authentication.
    #[arg(long, global = true)]
    operator: Option<String>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Clone, Copy, ValueEnum)]
enum ProfileArg {
    Synthetic,
    Strict,
    NonconformantResearch,
    Direct,
}
impl From<ProfileArg> for Profile {
    fn from(value: ProfileArg) -> Self {
        match value {
            ProfileArg::Synthetic => Self::Synthetic,
            ProfileArg::Strict => Self::Strict,
            ProfileArg::NonconformantResearch => Self::NonconformantResearch,
            ProfileArg::Direct => Self::Direct,
        }
    }
}
#[derive(Subcommand)]
enum LocalLlmCommand {
    /// Detect local GPU/VRAM, CPU cores/SIMD, RAM, and accelerator profile.
    Hardware,
    /// List Hugging Face GGUF models with hardware-estimated tok/s and best recommendation.
    Models {
        /// Optional live Hugging Face search query (e.g. "qwen3", "llama").
        #[arg(long, conflicts_with = "repo")]
        search: Option<String>,
        /// Optional specific Hugging Face repo to inspect (e.g. "unsloth/Qwen3-4B-Instruct-2507-GGUF").
        #[arg(long, conflicts_with = "search")]
        repo: Option<String>,
        /// Port to check for currently running local LLM server.
        #[arg(
            long,
            default_value_t = ai_personas::local_llm::DEFAULT_LOCAL_LLM_PORT,
            value_parser = clap::value_parser!(u16).range(1..=65535)
        )]
        port: u16,
        /// Show only models that fit in this machine's detected memory/VRAM.
        #[arg(long)]
        runnable_only: bool,
    },
    /// Automatically install llama-server (GPU or CPU), pull the chosen (or best suggested) HF model, and start serving.
    Start {
        /// Model ID, HF repo[:QUANT], or "auto" (default: best hardware-suggested model).
        #[arg(long)]
        model: Option<String>,
        /// Optional explicit HF repo ID (used with --hf-file for custom GGUF models).
        #[arg(long, requires = "hf_file")]
        hf_repo: Option<String>,
        /// Optional explicit `.gguf` file inside `--hf-repo`.
        #[arg(long, requires = "hf_repo")]
        hf_file: Option<String>,
        /// Loopback HTTP port (default 18080).
        #[arg(
            long,
            default_value_t = ai_personas::local_llm::DEFAULT_LOCAL_LLM_PORT,
            value_parser = clap::value_parser!(u16).range(1..=65535)
        )]
        port: u16,
    },
    /// Check local LLM server health, active model, and accelerator details.
    Status {
        /// Loopback HTTP port to probe (default 18080).
        #[arg(
            long,
            default_value_t = ai_personas::local_llm::DEFAULT_LOCAL_LLM_PORT,
            value_parser = clap::value_parser!(u16).range(1..=65535),
            conflicts_with = "endpoint"
        )]
        port: u16,
        /// Explicit loopback endpoint base URL to probe (e.g. http://127.0.0.1:18080/v1).
        #[arg(long, conflicts_with = "port")]
        endpoint: Option<String>,
    },
    /// Stop the managed local llama-server process.
    Stop,
}

#[derive(Subcommand)]
enum Command {
    /// Detect hardware, browse/rank Hugging Face GGUF models by tok/s, pull and run a local LLM server.
    LocalLlm {
        /// Output structured JSON instead of formatted human-readable output.
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        command: LocalLlmCommand,
    },
    /// Internal portable computation worker.
    #[command(hide = true)]
    ComputeWorker,
    #[command(hide = true)]
    WasiWorker,
    /// Inspect an owned character package, or show the shared contract when no file is given.
    Character {
        package: Option<PathBuf>,
        /// Evaluate both models on these exact contextual inputs. Omitted inputs are unknown.
        #[arg(long, requires = "package")]
        appraisal: Option<PathBuf>,
        /// Compare another package belonging to the same continuing persona.
        #[arg(long, requires = "package")]
        compare: Option<PathBuf>,
    },
    /// Forward-only editable persona networks with indexed state and direct inference.
    Neural {
        /// Stable identity for retrying an operator action with exactly the same content.
        #[arg(long, global = true)]
        request_id: Option<String>,
        #[command(subcommand)]
        command: ai_personas::neural::cli::Command,
    },
    /// Import selected provider settings and create a continuing local cohort. No inference.
    Setup {
        #[arg(long)]
        provider_config: PathBuf,
        /// JSON map covering every cohort ID with attributed label, text and provenance.
        #[arg(long)]
        persona_seeds: PathBuf,
        /// Existing working directory retained as canonical setup metadata.
        #[arg(long)]
        working_directory: PathBuf,
        /// Exact processing destination named in the new local sharing policy.
        #[arg(long)]
        destination: String,
        /// Number of continuing personas to create, not a population ceiling.
        #[arg(long, default_value_t = 3)]
        cohort: usize,
    },
    /// Run eligible work using the saved cohort, including admitted descendants.
    Run {
        #[arg(required_unless_present = "resume", conflicts_with = "resume")]
        need: Option<String>,
        #[arg(long)]
        resume: Option<String>,
        /// Require this setup's requester to explicitly accept the exact delivered release.
        #[arg(long, conflicts_with = "resume")]
        require_acceptance: bool,
        #[arg(long)]
        json: bool,
    },
    Result {
        work: String,
        #[arg(long)]
        json: bool,
        /// Save exact delivered and cited supporting files in a new directory.
        #[arg(long)]
        export_directory: Option<PathBuf>,
    },
    /// Record an explicit human acceptance or rejection of one exact retained local delivery.
    /// Requires --state-root and --operator; does not resume or complete work.
    StakeholderDecision {
        file: PathBuf,
    },
    /// Restore one host-private release anchor from exact adopted supply.
    /// Requires --state-root and --operator; no inference, funding, resume or closure.
    /// Normal orphan recovery may mark dispatched invocations uncertain; active invocations block recovery.
    RecoverClosureAnchor {
        file: PathBuf,
    },
    /// Inspect provider migration bindings. Requires --state-root and --operator.
    /// Opens Runtime normally, including possible ordinary orphan recovery; no network or credential resolution.
    ProviderMigrationSnapshot,
    /// Release provably ended, rejected local calls affected by a recorded stop.
    /// No inference, response adoption, resumption, effect replay or usage reset.
    RetireStoppedInvocations,
    /// Explicitly preview or apply a provider migration without inference or credential resolution.
    /// Requires --state-root and --operator matching the request. Normal Runtime opening may recover ordinary orphans, even during preview.
    MigrateProvider {
        file: PathBuf,
        #[arg(long)]
        preview: bool,
    },
    /// Inspect exact launch-global admission heads and spent steps. Requires --state-root and --operator.
    /// Uses metered reads; normal Runtime opening may recover orphan dispatches. No token measurement.
    LaunchAdmissionSnapshot,
    /// Preview or apply historical launch-global step metadata; work/stage retain purpose only.
    /// Requires --state-root, --operator, and exactly one of --preview or --apply. No inference or resume.
    /// Step settings and token figures are observational metadata, not execution quotas or usage measurements.
    /// Normal open/owner recovery and metered Store charges apply. Preview reserves no capacity.
    ExtendLaunchAdmission {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Inspect exact fences and allocation metadata for standalone human intake. No inference.
    HumanIntakeSnapshot,
    /// Inspect optional opportunities and episode allocations without inference or recovery.
    OptionalActivitySnapshot,
    /// Inspect identity status, independent quarantine and retirement blockers. No inference.
    PersonaLifecycleSnapshot { persona: String },
    /// Inspect reserved population capacity and exact creation fences. No inference.
    PersonaBirthSnapshot { parent: String },
    /// Inspect the exact fences for installing searchable native work-command guides.
    WorkCommandGuidesSnapshot,
    /// Install optional searchable native guide assets.
    /// Command definitions are supplied by default; installation starts no inference.
    InstallWorkCommandGuides {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Create a dormant identity from an exact accepted persona-authored asset proposal.
    /// Creates no work, commitment, model call or additional resources.
    CreatePersonaFromProposal {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Provision identity controls, reactivate, release quarantine or retire with exact authorization.
    ChangePersonaLifecycle {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Enable an optional opportunity without a resource or expiry quota; starts no work or model call.
    GrantOptionalActivity { file: PathBuf },
    /// Admit one explicitly triggered optional episode; starts no model call.
    StartOptionalActivity { file: PathBuf },
    /// Prevent further optional starts and discretionary work without erasing incurred costs.
    RevokeOptionalActivity { file: PathBuf },
    /// Inspect historical Store capacity settings and exact update fences. No inference.
    StoreCapacitySnapshot,
    /// Reclaim unused ordinary object-head allocation without deleting data or increasing limits.
    CompactStoreHeads {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Inspect historical assembled-context settings and exact update fences.
    ContextCapacitySnapshot,
    /// Update historical assembled-context settings without changing provider identity,
    /// selected context, continuation or invocation history. No context quota is enforced.
    ExtendContextCapacity {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Update historical Store capacity settings while preserving history, charges
    /// and unknown outcomes. These settings impose no application quota.
    ExtendStoreCapacity {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Inspect exact work fences and historical allocation remainders.
    /// Metered reads and normal open recovery apply; no grant, resume or inference.
    WorkResourceGrantSnapshot {
        work: String,
    },
    /// Update ordinary allocation metadata for an existing work.
    /// Historical repair allocation is preserved; these values impose no quota.
    /// Requires exact state/work fences and --preview or --apply. No repair grant,
    /// holds cleared, resume, inference or Store-account reset. Preview uses metered
    /// reads and may perform normal owner recovery; no future capacity is reserved.
    GrantWorkResources {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Inspect a work's historical repair allocation without recovery or inference.
    WorkRepairSnapshot {
        work: String,
    },
    /// Update recorded repair allocation without resuming work or adding inference.
    AllocateWorkRepair {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Atomically admit one human need with recorded allocation metadata.
    /// Uses exact current heads and --preview or --apply.
    /// No persona delegation, old-work resume, reset, inference or token reservation.
    AdmitHumanNeed {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Inspect delegation fences, existing opportunities and logical availability.
    /// Requires --state-root and --operator. Metered reads and normal recovery apply.
    IntakeDelegationSnapshot,
    /// Inspect one explicitly selected episode and its immutable pending proposal.
    /// No child creation, grant consumption, resume, or inference.
    IntakeEpisodeSnapshot {
        work: String,
    },
    /// Explicit prospective delegation; no consideration, child, resume or inference.
    /// Input is unique-key JSON without an application size quota. Preview checks
    /// execution ownership; ordinary opening/owner recovery may recover orphans.
    GrantIntakeDelegation {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Admit one exact adopted pending proposal. Requires --state-root and --operator.
    /// Unique-key JSON; exactly one of --preview or --apply. No inference.
    AdmitNeedProposal {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    /// Explicitly revoke one exact delegation; retain history and restore no capacity.
    RevokeIntakeDelegation {
        file: PathBuf,
        #[arg(long, required_unless_present = "apply", conflicts_with = "apply")]
        preview: bool,
        #[arg(long, required_unless_present = "preview", conflicts_with = "preview")]
        apply: bool,
    },
    Schema,
    /// Validate a complete Decision file without adopting it or dispatching effects.
    ValidateResponse {
        file: PathBuf,
    },
    /// Initialize exact runtime configuration; saved policies and allocations are metadata.
    InitState {
        config: PathBuf,
    },
    AddPersonaSeed {
        file: PathBuf,
    },
    ImportPersona {
        file: PathBuf,
    },
    /// Import one new supporting file, preserving operator-asserted source authorship.
    /// Requires --state-root and the saved --operator. No selection, event, resume or inference.
    /// Original import provenance is retained. Normal open/recovery and metering apply.
    ImportSupportingFile {
        file: PathBuf,
    },
    /// Record a historical computation declaration; computation is available by default.
    GrantComputation { file: PathBuf },
    /// Record revocation of a historical computation declaration; default access remains available.
    RevokeComputation { grant: String },
    /// Settle pending computations; never replay a dispatched execution.
    RecoverComputations,
    /// Record a historical HTTP declaration; HTTP(S) retrieval is available by default.
    GrantHttpFetch { file: PathBuf },
    /// Record revocation of a historical HTTP declaration; default access remains available.
    RevokeHttpFetch { grant: String },
    /// Settle HTTPS retrieval; never replay a dispatched request.
    RecoverHttpFetches,
    /// Settle native host commands without repeating a dispatched command.
    RecoverHostCommands,
    /// Inspect an existing tool allocation and exact fences for an explicit update.
    ToolGrantSnapshot {
        #[arg(long, value_parser = ["computation", "http_fetch"])]
        kind: String,
        grant: String,
    },
    /// Update tool declaration metadata without resetting usage, selecting context or running work.
    UpdateToolGrant {
        file: PathBuf,
        #[arg(long, conflicts_with = "apply", required_unless_present = "apply")]
        preview: bool,
        #[arg(long, conflicts_with = "preview", required_unless_present = "preview")]
        apply: bool,
    },
    AddNeed {
        file: PathBuf,
    },
    Prepare {
        #[arg(long)]
        persona: String,
        #[arg(long)]
        work: String,
        #[arg(long)]
        invocation: String,
        #[arg(long, value_enum)]
        profile: ProfileArg,
        /// JSON containing one exact grant {id,sha256}. Enables no opportunity.
        #[arg(long)]
        intake_delegation: Option<PathBuf>,
    },
    /// Unsupported across CLI lifecycles; use synthetic-submit.
    DispatchSynthetic {
        invocation: String,
    },
    /// Validate complete raw synthetic Decision JSON, then dispatch and adopt once.
    SyntheticSubmit {
        invocation: String,
        file: PathBuf,
    },
    /// Adopt or replay complete raw synthetic Decision JSON; never provider evidence.
    AdoptResponse {
        invocation: String,
        file: PathBuf,
    },
    /// Inspect one retained transport receipt without owner recovery or full-state reads.
    TerminalEvidence {
        invocation: String,
    },
    /// Acknowledge a retained complete rejected response; never replay an uncertain provider attempt.
    AcknowledgeCompleteRejection {
        invocation: String,
        reference: PathBuf,
    },
    /// Release only an observed failed response-only local lease; the persona stays held.
    AcknowledgeFailedAttempt {
        invocation: String,
        reference: PathBuf,
        #[arg(long, required = true)]
        acknowledge_remote_unknown: bool,
    },
    Status,
    /// Queue attributed requester feedback for a persona in an existing work. No inference or resume.
    Feedback {
        /// JSON object with id, work, persona and text, without an application text-size quota.
        file: PathBuf,
    },
    /// Inspect current scope and exact references without recovering an execution owner.
    AmendWorkSnapshot { work: String },
    /// Save an explicit task amendment and request eligible resumption without inference.
    AmendWork { file: PathBuf },
    /// Inspect current permitted shared questions, replies and owner decisions. No inference.
    Questions { work: String },
    /// Inspect current and available delegation sources without starting work.
    IntakeSourceSnapshot { work: String },
    /// Select a delegation source without changing scope, participation or continuation.
    SelectIntakeSource { file: PathBuf },
    /// Add a requester reply to an exact shared question. No implicit resume or consent.
    AnswerQuestion { file: PathBuf },
    /// Read accepted character and fragment revisions, with exact authorship.
    Development {
        persona: String,
        /// Limit inspection to this exact characteristic source.
        #[arg(long)]
        source: Option<String>,
        /// Check exact fragment-body supply in this accepted invocation.
        #[arg(long)]
        invocation: Option<String>,
    },
    /// Explicit legacy provisioning from existing resources; requires unfrozen state.
    ProvisionCloseout,
    /// Operator inspection: queued eligibility is not a prepared invocation.
    SchedulerInspect {
        #[arg(long)]
        max_entries: usize,
    },
    /// Consider a bounded page and prepare at most one fresh synthetic decision.
    /// Does not dispatch, launch a provider, resume stops, or renew allowances.
    SchedulerPrepare {
        #[arg(long)]
        invocation: String,
        #[arg(long)]
        max_considerations: usize,
    },
    /// Register one exact retained local dependency source; no external watch.
    RegisterDependency {
        file: PathBuf,
    },
    /// Deliver complete operator-local/mock evidence under an existing binding.
    DeliverLocalEvent {
        file: PathBuf,
    },
    /// Reconsider one persona; does not lift a work-wide pause.
    Resume {
        #[arg(long)]
        persona: String,
        #[arg(long)]
        work: String,
        /// Explicit fresh admission after a held failed attempt; exact acknowledgment reference.
        #[arg(long)]
        failed_attempt_ack: Option<PathBuf>,
    },
    /// Lift a work-wide pause without granting individual resumption or resources.
    ResumeWork {
        work: String,
    },
    Pause {
        work: String,
        reason: String,
    },
    /// Pause a provisioned identity using protected capacity, preserving all work and effects.
    PausePersona { persona: String, reason: String },
    /// Independently quarantine a provisioned identity using protected capacity.
    QuarantinePersona { persona: String, reason: String },
    Closeout {
        work: String,
        reason: String,
        #[arg(long)]
        canceled: bool,
    },
    ProviderReadiness,
    Doctor,
    Inbox {
        recipient: String,
        work: String,
    },
    /// Executes at most one explicitly configured direct HTTPS invocation. No retries.
    Step {
        #[arg(long)]
        persona: String,
        #[arg(long)]
        work: String,
        #[arg(long)]
        invocation: String,
        #[arg(long, value_enum)]
        profile: ProfileArg,
        #[arg(long)]
        provider_config: PathBuf,
        #[arg(long)]
        working_directory: PathBuf,
        /// Explicit episode selection for this existing opportunity; no implicit resume.
        #[arg(long)]
        intake_delegation: Option<PathBuf>,
    },
}
fn emit(value: &impl Serialize) -> runtime::Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
fn human_status(status: &str) -> &str {
    match status {
        "completed-as-recorded" => "Completion was recorded; current support has not been re-established.",
        "delivered-acceptance-unestablished" => "A local result is available; the permitted evidence does not establish required human acceptance.",
        "delivered-unfinished" => "A local result is available; work remains unfinished.",
        "delivered" => "A local result was delivered.",
        "open" => "Work is open.",
        "paused" => "Work is paused.",
        "canceled" => "Work was canceled.",
        "ended" => "Work has ended.",
        "ended-unfinished" => "Work ended without completion.",
        "optional-activity-ended-as-recorded" => "The optional activity ended. No artifact or later benefit was required or established.",
        "optional-activity" => "Optional activity: each persona chooses whether to participate and when to stop.",
        "withheld" => "This result is unavailable under current permissions.",
        "intake-incomplete" => "The request has not completed intake.",
        _ => "Current work state is not established by this result view.",
    }
}
/// Group only already-disclosed copies from one exact decision and disclosure
/// scope. Retain their subjects and count; stored messages and JSON stay exact.
fn append_messages(
    lines: &mut Vec<String>,
    messages: &[runtime::Message],
    sender_labels: &std::collections::BTreeMap<String, String>,
) -> runtime::Result<()> {
    let mut positions: std::collections::BTreeMap<Vec<u8>, usize> =
        std::collections::BTreeMap::new();
    let mut groups: Vec<(&runtime::Message, usize, Vec<&str>)> = Vec::new();
    for message in messages {
        let key = serde_json::to_vec(&(
            &message.sender,
            &message.recipient,
            &message.work,
            &message.invocation,
            &message.record_format,
            &message.text,
            &message.file_references,
            &message.history_references,
            &message.lineage,
            &message.exposure,
            message.local_deposit_only,
        ))?;
        if let Some(&index) = positions.get(&key) {
            let (_, count, subjects) = &mut groups[index];
            *count += 1;
            if !subjects.contains(&message.subject.as_str()) {
                subjects.push(message.subject.as_str());
            }
        } else {
            positions.insert(key, groups.len());
            groups.push((message, 1, vec![message.subject.as_str()]));
        }
    }
    for (message, count, subjects) in groups {
        let author = sender_labels.get(&message.sender)
            .filter(|label| *label != &message.sender)
            .map(|label| format!("{label} ({})", message.sender))
            .unwrap_or_else(|| message.sender.clone());
        lines.push(format!("{author} says:"));
        lines.push(message.text.clone());
        if count > 1 {
            lines.push(format!("Recorded {count} times in the same decision."));
            for subject in subjects {
                lines.push(format!("Subject: {subject}"));
            }
        }
        if !message.file_references.is_empty() {
            lines.push(format!("Attached file references: {}.", message.file_references.len()));
        }
        if !message.history_references.is_empty() {
            lines.push(format!("Attached history references: {}.", message.history_references.len()));
        }
        if !message.file_references.is_empty() || !message.history_references.is_empty() {
            lines.push("Use --json to inspect exact references; these counts do not supply their content.".into());
        }
        lines.push(String::new());
    }
    Ok(())
}

fn readable_result(value: &launch::Output) -> runtime::Result<String> {
    let mut lines = vec![
        format!("Work {}", value.work_id),
        human_status(&value.status).into(),
    ];
    if let Some(phase) = value.recorded_phase.as_ref().filter(|phase| *phase != &value.status) {
        lines.push(format!("Recorded work phase: {phase}."));
    }
    for creation in &value.persona_creations {
        let parent = creation["parent_label"].as_str().unwrap_or("Persona");
        let child = &creation["child"];
        if creation["status"] == "created" {
            lines.push(format!("Persona creation: {parent} created {} ({}). Initial character: {}.",
                child["label"].as_str().unwrap_or("Persona"),
                child["persona"].as_str().unwrap_or("unavailable"),
                if child["character_accepted"] == true { "accepted" } else { "not yet accepted" }));
            if let Some(opportunities) = child["work_opportunities"].as_array() {
                if opportunities.is_empty() {
                    lines.push("No work invitation is recorded. Open a task or optional activity to give this persona an opportunity.".into());
                }
                for opportunity in opportunities {
                    lines.push(format!("Child work {}: responsibility {}; {}. Open that work to inspect its result.",
                        opportunity["work"].as_str().unwrap_or("unavailable"),
                        if opportunity["responsibility_accepted"] == true { "accepted" } else { "not accepted" },
                        opportunity["continuation"].as_str().unwrap_or("unavailable")));
                }
            }
        } else {
            lines.push(format!("Persona creation: {parent}'s adopted request is pending. Continue this work to finish the recorded creation."));
        }
    }
    if let Some(activity) = &value.optional_activity {
        lines.push(format!("Activity phase: {}.", activity["phase"].as_str().unwrap_or("unavailable")));
        if !activity["revoked_at_unix"].is_null() {
            lines.push("This opportunity has been revoked.".into());
        }
        if let Some(participants) = activity["participants"].as_array() {
            for participant in participants {
                let label = participant["label"].as_str().unwrap_or("Persona");
                let status = match participant["status"].as_str() {
                    Some("pending_invocation") => "has a pending or unresolved model call",
                    Some("held") => "has an unresolved failed attempt",
                    Some("ready") => "ready to participate",
                    Some("invited") => "has not yet chosen",
                    Some("scheduled") => "chose to reconsider later",
                    Some("unavailable") => "is unavailable",
                    Some(status) => status,
                    None => "unavailable",
                };
                lines.push(format!("{label}: {status}."));
                let decision = &participant["last_authored_continuation"]["decision"];
                if let Some(reason) = decision["reason"].as_str().or_else(|| decision["purpose"].as_str()) {
                    lines.push(format!("{label}'s recorded choice: {reason}"));
                }
                if let Some(reason) = participant["lifecycle_reason"].as_str() {
                    lines.push(reason.into());
                }
            }
        }
    }
    if let Some(feedback) = &value.requester_feedback {
        if let Some(items) = feedback["items"].as_array().filter(|items| !items.is_empty()) {
            lines.push("Requester feedback: persona accounts are separate from actual artifact changes and your acceptance.".into());
            for item in items {
                let label = item["label"].as_str().unwrap_or("Persona");
                let status = match item["status"].as_str() {
                    Some("queued") => "has feedback waiting for delivery after the active work settles",
                    Some("delivery_unavailable") => "could not receive this retained input; inspect its delivery reason",
                    Some("superseded") => "has an earlier direction retained as replaced history",
                    Some("pending") => "has not yet accounted for this feedback",
                    Some("handled") => "marked this feedback handled",
                    Some("declined") => "declined this feedback",
                    _ => "has no currently available disposition for this feedback",
                };
                lines.push(format!("{label} {status}."));
                if let Some(text) = item["feedback_text"].as_str() { lines.push(format!("Your feedback: {text}")); }
                if let Some(references) = item["file_references"].as_array().filter(|refs| !refs.is_empty()) {
                    lines.push(format!("Attached file references: {}. Use --json to inspect exact references.", references.len()));
                }
                if let Some(reason) = item["account"]["reason"].as_str() { lines.push(format!("{label}'s account: {reason}")); }
            }
        }
    }
    for (index, record) in value.local_deliveries.iter().enumerate() {
        let delivery = &record.body;
        lines.push(String::new());
        let label = if index == 0 && delivery["release"].as_str() == value.focus_release.as_deref()
        {
            "Result discussed above (permitted local delivery; human acceptance is separate):"
        } else {
            "Other retained local result (human acceptance is separate):"
        };
        lines.push(label.into());
        if let Some(artifacts) = delivery["artifacts"].as_array() {
            for artifact in artifacts {
                let bundle: serde_json::Value = serde_json::from_str(
                    artifact["qualified_bundle_json"].as_str().ok_or_else(|| {
                        runtime::RuntimeError::Invalid("retained qualified bundle missing".into())
                    })?,
                )?;
                if let Some(entries) = bundle["entries"].as_array() {
                    for entry in entries {
                        let path = entry["path"].as_str().unwrap_or("Retained artifact");
                        let required_for = entry["roles"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|role| role["role"] == "qualification")
                            .filter_map(|role| {
                                entries
                                    .iter()
                                    .find(|candidate| candidate["reference"] == role["required_by"])
                            })
                            .filter_map(|root| root["path"].as_str())
                            .collect::<Vec<_>>();
                        let label = if required_for.is_empty() {
                            format!("Result: {path}")
                        } else {
                            format!(
                                "Required qualification for {}: {path}",
                                required_for.join(", ")
                            )
                        };
                        lines.push(label);
                        let attribution = bundle["source_attribution"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|record| record["reference"] == entry["reference"]);
                        let author = attribution
                            .and_then(|record| record["recorded_author"].as_str())
                            .or_else(|| entry["author"].as_str())
                            .unwrap_or("unavailable attribution");
                        let status =
                            attribution.and_then(|record| record["author_status"].as_str());
                        lines.push(match status {
                            Some(status) => format!("Attributed to {author} ({status})."),
                            None => {
                                format!("Attributed to {author}; origin details are unavailable.")
                            }
                        });
                        for (label, policy) in std::iter::once(("source-policy", &entry["policy"]))
                            .chain(
                                entry["binding_restrictions"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .map(|restriction| {
                                        ("accepted-binding", &restriction["binding"]["policy"])
                                    }),
                            )
                        {
                            if let Some(audience) = policy["audience"].as_array() {
                                let audience = audience
                                    .iter()
                                    .filter_map(|item| item.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                lines.push(format!(
                                    "Recorded {label} audience: {}.",
                                    if audience.is_empty() {
                                        "(none)"
                                    } else {
                                        &audience
                                    }
                                ));
                            }
                        }
                        lines.push("Recorded audiences are historical policy metadata. Original source identities, attribution and qualification remain attached.".into());
                        lines.push(entry["text"].as_str().unwrap_or("").into());
                        lines.push(String::new());
                    }
                }
            }
        }
    }
    append_messages(&mut lines, &value.messages, &value.message_sender_labels)?;
    if !value.human_decision_pointers.is_empty() {
        lines.push("A separate explicit human decision can be recorded with stakeholder-decision. Historical delivery pointers are available with result --json; current authority requires explicit operator inspection.".into());
    }
    if value.truncated {
        lines.push("Some retained content was omitted by the display limit.".into());
    }
    if let Some(reason) = &value.stop {
        let explanation = match reason.as_str() {
            "legacy_completion_requires_explicit_resume" => "The historical completion is retained. Targeted explicit resume is required before this legacy work can be reconsidered.",
            "paused" | "ended" | "unavailable" | "intake_incomplete" => "No foreground step was taken at this boundary.",
            "step_limit" | "consideration_bound" | "idle_or_consideration_bound" => "This retained session ended with a historical bound/eligibility reason. A current foreground run has no call quota and considers all participants in the requested work.",
            "lifetime_step_limit" => "This retained session reached a historical model-step limit. Current execution records usage without enforcing that quota; explicit Stop/Pause and unresolved calls remain effective.",
            "no_eligible_route" => "The foreground session stopped without selecting another step. Inspect current status if reconsideration is needed.",
            "character_fence" => "An accepted character change requires its next authorized handover.",
            // A hold may concern an earlier invocation or another work.
            "held" | "held_or_unresolved_invocation" => "The session is held. Inspect current work and invocation status before continuing.",
            "invalid_response" => "The latest response was not adopted. Inspect it before explicitly deciding what to do next.",
            "provider_preflight_or_transport_failed" => "The provider could not complete this attempt. Inspect its retained status before recovery.",
            "selection_overflow" => "A retained selection overflow was recorded. Current ordinary assembly has no application byte quota; inspect its exact diagnostic and current selections before continuing.",
            "mandatory_context_overflow" => "Context construction failed with a retained overflow diagnostic. Current ordinary assembly has no application byte quota; inspect the exact diagnostic and source binding before continuing.",
            "snapshot_changed" => "The retained state changed while this step was being prepared or recorded. Inspect current work and invocation status before continuing; this is not a resource quota or permission to replay an action.",
            "store_operation_failed" | "store_or_resource_limit" => "A Store operation failed. Inspect its retained error and outcome before continuing.",
            _ => "The next step is blocked or unresolved and needs explicit inspection.",
        };
        lines.push(explanation.into());
    }
    Ok(lines.join("\n"))
}
fn emit_result(value: &launch::Output, json: bool) -> runtime::Result<()> {
    if json {
        return emit(value);
    }
    println!("{}", readable_result(value)?);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportSupportingFileRequest {
    operator: String,
    owner: String,
    record: files::FileRevision,
}
impl ImportSupportingFileRequest {
    fn validate(&self, operator: &str) -> runtime::Result<()> {
        let record = &self.record;
        if self.operator != operator
            || record.author.is_empty()
            || record.author.chars().any(|c| c.is_control() || c.is_whitespace())
            || record.scope != files::Scope::Assets
            || record.retired
            || record.bytes.is_empty()
            || record.computed_revision()? != record.revision
        {
            return Err(runtime::RuntimeError::Invalid(
                "supporting import requires the matching operator, an explicit source author identity, one nonempty live asset, and its exact computed revision".into(),
            ));
        }
        Ok(())
    }
}

fn argument(name: &str) -> runtime::RuntimeError {
    runtime::RuntimeError::Invalid(format!("{name} is required for this command"))
}

fn local_llm_simd_label(hw: &ai_personas::local_llm::LocalHardwareProfile) -> &'static str {
    if hw.has_avx512 {
        "AVX-512"
    } else if hw.has_avx2 {
        "AVX2"
    } else if hw.has_neon {
        "NEON"
    } else {
        "scalar"
    }
}

fn local_llm_tok_source_tag(m: &ai_personas::local_llm::RankedLocalModel) -> &'static str {
    if m.measured_decode_tok_s.is_some() {
        "meas"
    } else if !m.estimate.matched_profile.is_empty() {
        "bench"
    } else {
        "est"
    }
}

fn local_llm_ctx_label(ctx: u32) -> String {
    if ctx >= 1024 {
        format!("{}K", ctx / 1024)
    } else {
        ctx.to_string()
    }
}

fn local_llm_fit_short(m: &ai_personas::local_llm::RankedLocalModel) -> String {
    match m.estimate.fit {
        ai_personas::local_llm::ExecutionFit::GpuOptimal => "GPU 100%".into(),
        ai_personas::local_llm::ExecutionFit::GpuPartial => {
            format!("Hybrid {}%", m.estimate.gpu_offload_pct)
        }
        ai_personas::local_llm::ExecutionFit::CpuOptimal => "CPU RAM".into(),
        ai_personas::local_llm::ExecutionFit::CpuTight => "CPU Tight".into(),
        ai_personas::local_llm::ExecutionFit::TooLarge => "Too Large".into(),
    }
}

fn local_llm_status_cell(m: &ai_personas::local_llm::RankedLocalModel) -> String {
    let base = if m.running {
        "RUNNING"
    } else if !m.estimate.fit.runnable() {
        "too large"
    } else if m.downloaded {
        "cached"
    } else {
        "remote"
    };
    let badge = match m.badge.as_deref() {
        Some("SUGGESTED BEST") => Some("BEST"),
        Some("FASTEST TOK/S") => Some("FAST"),
        Some("HIGHEST QUALITY") => Some("QUAL"),
        Some(other) => Some(other),
        None => None,
    };
    match badge {
        Some(tag) => format!("{base} [{tag}]"),
        None => base.to_owned(),
    }
}

fn local_llm_pick_callouts(
    ranked: &[ai_personas::local_llm::RankedLocalModel],
) -> (
    Option<ai_personas::local_llm::RankedLocalModel>,
    Option<ai_personas::local_llm::RankedLocalModel>,
    Option<ai_personas::local_llm::RankedLocalModel>,
) {
    let suggested = ranked.iter().find(|m| m.is_suggested_best).cloned();
    let fastest = ranked
        .iter()
        .enumerate()
        .filter(|(_, m)| m.estimate.fit.runnable() && m.spec.total_params_b >= 2.5)
        .max_by(|(ia, a), (ib, b)| {
            a.effective_tok_s()
                .partial_cmp(&b.effective_tok_s())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| ib.cmp(ia))
        })
        .or_else(|| {
            ranked
                .iter()
                .enumerate()
                .filter(|(_, m)| m.estimate.fit.runnable())
                .max_by(|(ia, a), (ib, b)| {
                    a.effective_tok_s()
                        .partial_cmp(&b.effective_tok_s())
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| ib.cmp(ia))
                })
        })
        .map(|(_, m)| m.clone());
    let highest_quality = ranked
        .iter()
        .enumerate()
        .filter(|(_, m)| m.estimate.fit.runnable() && m.effective_tok_s() >= 6.0)
        .max_by(|(ia, a), (ib, b)| {
            a.spec
                .supports_tools
                .cmp(&b.spec.supports_tools)
                .then_with(|| a.spec.quality_tier.cmp(&b.spec.quality_tier))
                .then_with(|| {
                    a.spec
                        .total_params_b
                        .partial_cmp(&b.spec.total_params_b)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| {
                    a.estimate
                        .recommendation_score
                        .partial_cmp(&b.estimate.recommendation_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| ib.cmp(ia))
        })
        .or_else(|| {
            ranked
                .iter()
                .enumerate()
                .filter(|(_, m)| m.estimate.fit.runnable())
                .max_by(|(ia, a), (ib, b)| {
                    a.spec
                        .quality_tier
                        .cmp(&b.spec.quality_tier)
                        .then_with(|| {
                            a.spec
                                .total_params_b
                                .partial_cmp(&b.spec.total_params_b)
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| ib.cmp(ia))
                })
        })
        .map(|(_, m)| m.clone());
    (suggested, fastest, highest_quality)
}

fn push_unexposed_gpu_banner(
    lines: &mut Vec<String>,
    hw: &ai_personas::local_llm::LocalHardwareProfile,
) {
    if !hw.unexposed_host_gpus.is_empty() {
        lines.push(String::new());
        lines.push("==============================================================================".into());
        lines.push(
            "WARNING: Unexposed host GPU(s) detected — currently falling back to CPU mode!".into(),
        );
        for gpu in &hw.unexposed_host_gpus {
            lines.push(format!(
                "  Host GPU: {} (~{:.0} GB VRAM, via {})",
                gpu.name, gpu.vram_gb, gpu.detection_source
            ));
        }
        if let Some(hint) = hw
            .gpu_access_hint
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            lines.push(format!("  Hint:     {hint}"));
        }
        lines.push("==============================================================================".into());
    } else if let Some(hint) = hw
        .gpu_access_hint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(String::new());
        lines.push(format!("NOTE (GPU access): {hint}"));
    }
}

fn format_local_llm_hardware_human(
    hw: &ai_personas::local_llm::LocalHardwareProfile,
    llama_server_path: Option<&PathBuf>,
    suggested: Option<&ai_personas::local_llm::RankedLocalModel>,
    bench_ref: Option<&ai_personas::local_llm::ModelHardwareEstimate>,
) -> String {
    let mut lines = vec![
        "Local LLM Hardware Profile".to_owned(),
        format!(
            "  CPU:          {} ({} physical cores / {} threads, {}, ~{:.0} GB/s)",
            hw.cpu_model,
            hw.physical_cores,
            hw.logical_cores,
            local_llm_simd_label(hw),
            hw.cpu_bandwidth_gb_s
        ),
        format!(
            "  RAM:          {:.1} GB available / {:.1} GB total",
            hw.ram_available_gb, hw.ram_total_gb
        ),
        format!(
            "  Accelerator:  {} — {}",
            hw.accelerator.label(),
            hw.gpu_headline()
        ),
    ];
    for (i, gpu) in hw.gpus.iter().enumerate() {
        let mem = if gpu.unified_memory { "unified" } else { "VRAM" };
        lines.push(format!(
            "  GPU #{}:       {} · {:.0} GB {} (~{:.0}W TDP, {})",
            i + 1,
            gpu.name,
            gpu.vram_gb,
            mem,
            gpu.tdp_watts,
            gpu.detection_source
        ));
    }
    push_unexposed_gpu_banner(&mut lines, hw);
    if let Some(est) = bench_ref.filter(|e| !e.matched_profile.is_empty()) {
        lines.push(format!(
            "  Benchmarks:   {} ({})",
            est.matched_profile, est.confidence
        ));
        if !est.benchmark_source.is_empty() {
            lines.push(format!("  Bench Source: {}", est.benchmark_source));
        }
    }
    match llama_server_path {
        Some(path) => lines.push(format!("  llama-server: installed ({})", path.display())),
        None => lines.push(
            "  llama-server: not installed yet (auto-installed on `ai-personas local-llm start`)"
                .into(),
        ),
    }
    if let Some(best) = suggested {
        let tag = local_llm_tok_source_tag(best);
        lines.push(format!(
            "  Top Model:    {} ({:.1} GB · {} · {:.1}/{:.0} tok/s [{}] · {} ctx)",
            best.spec.model_id,
            best.spec.size_gb(),
            local_llm_fit_short(best),
            best.effective_tok_s(),
            best.estimate.estimated_prefill_tok_s,
            tag,
            local_llm_ctx_label(best.estimate.recommended_ctx_size),
        ));
        lines.push(format!("                {}", best.estimate.fit_note));
    } else {
        lines.push("  Top Model:    no runnable catalog model fits detected memory".into());
    }
    lines.join("\n")
}

fn format_local_llm_models_human(
    hw: &ai_personas::local_llm::LocalHardwareProfile,
    status: &ai_personas::local_llm::LocalServerStatus,
    suggested: Option<&ai_personas::local_llm::RankedLocalModel>,
    fastest: Option<&ai_personas::local_llm::RankedLocalModel>,
    highest_quality: Option<&ai_personas::local_llm::RankedLocalModel>,
    models: &[ai_personas::local_llm::RankedLocalModel],
) -> String {
    let mut lines = vec![
        format!("Hardware: {}", hw.summary_line()),
        format!("Server:   {} — {}", status.endpoint_base, status.detail),
    ];
    push_unexposed_gpu_banner(&mut lines, hw);
    if let Some(sample) = suggested
        .or_else(|| models.iter().find(|m| !m.estimate.matched_profile.is_empty()))
    {
        if !sample.estimate.matched_profile.is_empty() {
            lines.push(format!(
                "Benchmarks: {} ({}) · {}",
                sample.estimate.matched_profile,
                sample.estimate.confidence,
                sample.estimate.benchmark_source
            ));
        }
    }
    let fmt_callout = |label: &str, m: &ai_personas::local_llm::RankedLocalModel| -> String {
        format!(
            "  {:<16} {}  ({:.1} GB · {} · {:.1}/{:.0} tok/s [{}] · {} ctx)",
            label,
            m.spec.model_id,
            m.spec.size_gb(),
            local_llm_fit_short(m),
            m.effective_tok_s(),
            m.estimate.estimated_prefill_tok_s,
            local_llm_tok_source_tag(m),
            local_llm_ctx_label(m.estimate.recommended_ctx_size),
        )
    };
    if suggested.is_some() || fastest.is_some() || highest_quality.is_some() {
        lines.push(String::new());
        if let Some(m) = suggested {
            lines.push(fmt_callout("SUGGESTED BEST:", m));
        }
        if let Some(m) = fastest {
            lines.push(fmt_callout("FASTEST TOK/S:", m));
        }
        if let Some(m) = highest_quality {
            lines.push(fmt_callout("HIGHEST QUALITY:", m));
        }
    }
    lines.push(String::new());
    if models.is_empty() {
        lines.push("No matching local LLM models found.".into());
        return lines.join("\n");
    }
    let rows: Vec<[String; 6]> = models
        .iter()
        .map(|m| {
            let speed = if m.estimate.fit.runnable() {
                format!(
                    "{:.1}/{:.0} tok/s [{}]",
                    m.effective_tok_s(),
                    m.estimate.estimated_prefill_tok_s,
                    local_llm_tok_source_tag(m)
                )
            } else {
                "-".into()
            };
            let ctx = if m.estimate.fit.runnable() {
                local_llm_ctx_label(m.estimate.recommended_ctx_size)
            } else {
                "-".into()
            };
            [
                m.spec.model_id.clone(),
                format!("{:.1} GB", m.spec.size_gb()),
                local_llm_fit_short(m),
                speed,
                ctx,
                local_llm_status_cell(m),
            ]
        })
        .collect();
    let headers = [
        "MODEL ID",
        "SIZE",
        "FIT",
        "DECODE/PREFILL",
        "CTX",
        "STATUS",
    ];
    let mut widths = headers.map(str::len);
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.len());
        }
    }
    lines.push(format!(
        "{:<w0$}  {:>w1$}  {:<w2$}  {:<w3$}  {:>w4$}  {:<w5$}",
        headers[0],
        headers[1],
        headers[2],
        headers[3],
        headers[4],
        headers[5],
        w0 = widths[0],
        w1 = widths[1],
        w2 = widths[2],
        w3 = widths[3],
        w4 = widths[4],
        w5 = widths[5],
    ));
    lines.push(format!(
        "{}  {}  {}  {}  {}  {}",
        "-".repeat(widths[0]),
        "-".repeat(widths[1]),
        "-".repeat(widths[2]),
        "-".repeat(widths[3]),
        "-".repeat(widths[4]),
        "-".repeat(widths[5]),
    ));
    for row in &rows {
        lines.push(format!(
            "{:<w0$}  {:>w1$}  {:<w2$}  {:<w3$}  {:>w4$}  {:<w5$}",
            row[0],
            row[1],
            row[2],
            row[3],
            row[4],
            row[5],
            w0 = widths[0],
            w1 = widths[1],
            w2 = widths[2],
            w3 = widths[3],
            w4 = widths[4],
            w5 = widths[5],
        ));
    }
    lines.join("\n")
}

fn format_local_llm_start_ready_human(
    hw: &ai_personas::local_llm::LocalHardwareProfile,
    state: &ai_personas::local_llm::ManagedServerState,
) -> String {
    let mut lines = vec![
        "Local LLM Ready".to_owned(),
        format!("  Model:       {}", state.model_id),
        format!("  Endpoint:    {}", state.endpoint_base),
        format!(
            "  Accelerator: {} (gpu_layers={}, threads={})",
            state.accelerator, state.gpu_layers, state.threads
        ),
        format!(
            "  Context:     {} ({} slot{})",
            local_llm_ctx_label(state.ctx_size),
            state.parallel_slots,
            if state.parallel_slots == 1 { "" } else { "s" }
        ),
        format!(
            "  Auth:        {}",
            if state.auth_enabled {
                "enabled (loopback API key)"
            } else {
                "disabled"
            }
        ),
        format!("  PID:         {}", state.pid),
        format!("  Log:         {}", state.log_path.display()),
    ];
    push_unexposed_gpu_banner(&mut lines, hw);
    lines.join("\n")
}

fn format_local_llm_status_human(status: &ai_personas::local_llm::LocalServerStatus) -> String {
    let mut lines = vec![
        format!("Endpoint: {}", status.endpoint_base),
        format!(
            "State:    {} ({})",
            if status.healthy {
                "RUNNING"
            } else {
                "NOT RUNNING"
            },
            if status.managed {
                "managed llama-server"
            } else if status.healthy {
                "external server"
            } else {
                "no active managed server"
            }
        ),
        format!("Detail:   {}", status.detail),
    ];
    if let Some(active) = &status.active_model {
        lines.push(format!("Model:    {active}"));
    }
    if !status.served_models.is_empty() {
        lines.push(format!("Served:   {}", status.served_models.join(", ")));
    }
    if let Some(st) = &status.state {
        lines.push(format!(
            "Process:  PID {} · {} · {} ctx · {} slot{} · auth={}",
            st.pid,
            st.accelerator,
            local_llm_ctx_label(st.ctx_size),
            st.parallel_slots,
            if st.parallel_slots == 1 { "" } else { "s" },
            if st.auth_enabled { "on" } else { "off" }
        ));
        lines.push(format!("Log:      {}", st.log_path.display()));
    }
    lines.join("\n")
}

struct LocalLlmSignalCancelGuard {
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl LocalLlmSignalCancelGuard {
    fn spawn() -> (std::sync::Arc<std::sync::atomic::AtomicBool>, Self) {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            ai_personas::process_control::signal().is_some(),
        ));
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_watch = cancel.clone();
        let done_watch = done.clone();
        let handle = tokio::spawn(async move {
            while !done_watch.load(std::sync::atomic::Ordering::Acquire) {
                if ai_personas::process_control::signal().is_some() {
                    cancel_watch.store(true, std::sync::atomic::Ordering::Release);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        });
        (
            cancel,
            Self {
                done,
                handle: Some(handle),
            },
        )
    }

    async fn finish(mut self) {
        self.done
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.await;
        }
    }
}

impl Drop for LocalLlmSignalCancelGuard {
    fn drop(&mut self) {
        self.done
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

fn local_llm_quant_matches(actual: &str, requested: &str) -> bool {
    actual.eq_ignore_ascii_case(requested)
        || actual.to_ascii_uppercase().replace('-', "_")
            == requested.to_ascii_uppercase().replace('-', "_")
}

#[tokio::main]
async fn main() {
    match run(Cli::parse()).await {
        Ok(()) => {
            if let Some(code) = ai_personas::process_control::exit_code() {
                std::process::exit(code);
            }
        }
        Err(error) => {
            eprintln!(
                "{}",
                serde_json::json!({"status":"error","error":error.to_string(),"automatic_retry":false})
            );
            std::process::exit(ai_personas::process_control::exit_code().unwrap_or(1));
        }
    }
}
async fn run(cli: Cli) -> runtime::Result<()> {
    let _signals = if matches!(
        &cli.command,
        Command::Run { .. }
            | Command::Step { .. }
            | Command::LocalLlm {
                command: LocalLlmCommand::Start { .. },
                ..
            }
            | Command::Neural {
                command: ai_personas::neural::cli::Command::Run { .. }
                    | ai_personas::neural::cli::Command::Init { .. }
                    | ai_personas::neural::cli::Command::ConnectCodex(_)
                    | ai_personas::neural::cli::Command::ConnectLocalLlm { .. }
                    | ai_personas::neural::cli::Command::InstallOpenscad { .. }
                    | ai_personas::neural::cli::Command::RenderScad { .. }
                    | ai_personas::neural::cli::Command::InstallCommand { .. }
                    | ai_personas::neural::cli::Command::RunCommand { .. },
                ..
            }
    ) {
        Some(ai_personas::process_control::install()?)
    } else {
        None
    };
    if let Command::LocalLlm { json, command } = cli.command {
        use ai_personas::local_llm;
        match command {
            LocalLlmCommand::Hardware => {
                let hw = local_llm::LocalHardwareProfile::detect();
                let llama_server_path =
                    local_llm::find_installed_llama_server().map(|(p, _)| p);
                let ranked = local_llm::rank_models_for_hardware(&hw, &[], None);
                let suggested = ranked.iter().find(|m| m.is_suggested_best).cloned();
                let bench_ref = suggested
                    .as_ref()
                    .or_else(|| ranked.iter().find(|m| !m.estimate.matched_profile.is_empty()))
                    .map(|m| &m.estimate);
                if json {
                    return emit(&serde_json::json!({
                        "hardware": hw,
                        "summary": hw.summary_line(),
                        "gpu_headline": hw.gpu_headline(),
                        "benchmark_profile": bench_ref.map(|e| serde_json::json!({
                            "matched_profile": e.matched_profile,
                            "source": e.benchmark_source,
                            "confidence": e.confidence,
                        })),
                        "llama_server_installed": llama_server_path,
                        "suggested_best": suggested,
                    }));
                }
                println!(
                    "{}",
                    format_local_llm_hardware_human(
                        &hw,
                        llama_server_path.as_ref(),
                        suggested.as_ref(),
                        bench_ref,
                    )
                );
                return Ok(());
            }
            LocalLlmCommand::Models {
                search,
                repo,
                port,
                runnable_only,
            } => {
                let hw = local_llm::LocalHardwareProfile::detect();
                let status = local_llm::probe_server(&local_llm::default_endpoint_base(port)).await;
                let extra = if let Some(r) = repo {
                    local_llm::inspect_huggingface_repo(&r)
                        .await
                        .map_err(runtime::RuntimeError::Invalid)?
                } else if let Some(q) = search {
                    local_llm::search_huggingface_gguf(&q, 8)
                        .await
                        .map_err(runtime::RuntimeError::Invalid)?
                } else {
                    Vec::new()
                };
                let running_model = status.active_model.as_deref().filter(|_| status.healthy);
                let mut ranked = local_llm::rank_models_for_hardware(&hw, &extra, running_model);
                let (suggested, fastest, highest_quality) = local_llm_pick_callouts(&ranked);
                if runnable_only {
                    ranked.retain(|m| m.estimate.fit.runnable());
                }
                if json {
                    return emit(&serde_json::json!({
                        "hardware": {
                            "summary": hw.summary_line(),
                            "gpu_headline": hw.gpu_headline(),
                            "cpu_model": hw.cpu_model,
                            "physical_cores": hw.physical_cores,
                            "logical_cores": hw.logical_cores,
                            "has_avx2": hw.has_avx2,
                            "has_avx512": hw.has_avx512,
                            "has_neon": hw.has_neon,
                            "ram_total_gb": hw.ram_total_gb,
                            "ram_available_gb": hw.ram_available_gb,
                            "accelerator": hw.accelerator,
                            "has_gpu": hw.has_gpu(),
                            "gpus": hw.gpus,
                            "unexposed_host_gpus": hw.unexposed_host_gpus,
                            "gpu_access_hint": hw.gpu_access_hint,
                            "total_vram_gb": hw.total_vram_gb,
                            "gpu_bandwidth_gb_s": hw.gpu_bandwidth_gb_s,
                            "cpu_bandwidth_gb_s": hw.cpu_bandwidth_gb_s,
                            "capability_tier": hw.capability_tier,
                            "recommended_rig_label": hw.recommended_rig_label,
                            "runnable_models_note": hw.runnable_models_note,
                        },
                        "server": status,
                        "runnable_only": runnable_only,
                        "suggested_best": suggested,
                        "fastest": fastest,
                        "highest_quality": highest_quality,
                        "models": ranked,
                    }));
                }
                println!(
                    "{}",
                    format_local_llm_models_human(
                        &hw,
                        &status,
                        suggested.as_ref(),
                        fastest.as_ref(),
                        highest_quality.as_ref(),
                        &ranked,
                    )
                );
                return Ok(());
            }
            LocalLlmCommand::Start {
                model,
                hf_repo,
                hf_file,
                port,
            } => {
                let hw = local_llm::LocalHardwareProfile::detect();
                let req_repo = hf_repo.as_deref().map(str::trim).filter(|s| !s.is_empty());
                let req_file = hf_file.as_deref().map(str::trim).filter(|s| !s.is_empty());
                if req_repo.is_some() != req_file.is_some() {
                    return Err(runtime::RuntimeError::Invalid(
                        "Supply both --hf-repo and --hf-file together.".into(),
                    ));
                }
                let spec = if let (Some(r), Some(f)) = (req_repo, req_file) {
                    let explicit_model = model
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
                    local_llm::curated_catalog()
                        .into_iter()
                        .find(|m| m.hf_repo == r && m.hf_file == f)
                        .filter(|c| {
                            explicit_model
                                .is_none_or(|m| m.eq_ignore_ascii_case(&c.model_id))
                        })
                        .unwrap_or_else(|| {
                            local_llm::LocalModelSpec::custom_hf(
                                explicit_model,
                                r,
                                f,
                                "Custom Hugging Face GGUF",
                            )
                        })
                } else if let Some(sel) = model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
                {
                    let (repo_part, requested_quant) =
                        local_llm::catalog::parse_hf_selector_quant(sel);
                    let curated_match = local_llm::find_curated_model(sel).filter(|c| {
                        !(requested_quant
                            .is_some_and(|req| !local_llm_quant_matches(&c.quant, req))
                            && repo_part.contains('/'))
                    });
                    if let Some(curated) = curated_match {
                        curated
                    } else if repo_part.contains('/') {
                        let found = local_llm::inspect_huggingface_repo(sel)
                            .await
                            .map_err(runtime::RuntimeError::Invalid)?;
                        if found.is_empty() {
                            return Err(runtime::RuntimeError::Invalid(format!(
                                "No single-file GGUF found in Hugging Face repo '{repo_part}'."
                            )));
                        }
                        local_llm::catalog::select_repo_quant(&found, requested_quant).ok_or_else(
                            || {
                                let available = found
                                    .iter()
                                    .map(|s| s.quant.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                runtime::RuntimeError::Invalid(format!(
                                    "Quantization '{}' not found in Hugging Face repo '{repo_part}'. Available quants: {available}.",
                                    requested_quant.unwrap_or("GGUF")
                                ))
                            },
                        )?
                    } else {
                        return Err(runtime::RuntimeError::Invalid(format!(
                            "Unknown local model '{sel}'. Run `ai-personas local-llm models` to list available models or pass a Hugging Face owner/repo[:QUANT]."
                        )));
                    }
                } else {
                    let ranked = local_llm::rank_models_for_hardware(&hw, &[], None);
                    ranked
                        .iter()
                        .find(|m| m.is_suggested_best)
                        .or_else(|| ranked.iter().find(|m| m.estimate.fit.runnable()))
                        .map(|m| m.spec.clone())
                        .ok_or_else(|| {
                            runtime::RuntimeError::Invalid(
                                "No runnable model fits this machine's hardware profile".into(),
                            )
                        })?
                };
                let (cancel, cancel_guard) = LocalLlmSignalCancelGuard::spawn();
                let state = local_llm::ensure_model_running(
                    &spec,
                    &hw,
                    port,
                    &|p| {
                        if json {
                            eprintln!(
                                "{}",
                                serde_json::json!({
                                    "event": "local_llm_progress",
                                    "phase": p.phase,
                                    "message": p.message,
                                    "downloaded_bytes": p.downloaded_bytes,
                                    "total_bytes": p.total_bytes,
                                    "speed_bytes_per_sec": p.speed_bytes_per_sec,
                                })
                            );
                        } else if let Some(pct) = p.pct() {
                            if p.speed_bytes_per_sec > 0.0 {
                                eprintln!(
                                    "[{}] {} ({:.1}%, {:.1} MB/s)",
                                    p.phase,
                                    p.message,
                                    pct * 100.0,
                                    p.speed_bytes_per_sec / (1024.0 * 1024.0)
                                );
                            } else {
                                eprintln!("[{}] {} ({:.1}%)", p.phase, p.message, pct * 100.0);
                            }
                        } else {
                            eprintln!("[{}] {}", p.phase, p.message);
                        }
                    },
                    Some(cancel),
                )
                .await;
                cancel_guard.finish().await;
                let state = state.map_err(runtime::RuntimeError::Invalid)?;
                if json {
                    return emit(&serde_json::json!({
                        "status": "running",
                        "hardware": hw,
                        "hardware_summary": hw.summary_line(),
                        "server": state,
                    }));
                }
                println!("{}", format_local_llm_start_ready_human(&hw, &state));
                return Ok(());
            }
            LocalLlmCommand::Status { port, endpoint } => {
                let target = match endpoint.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(ep) => local_llm::normalize_loopback_endpoint_base(ep)
                        .map_err(runtime::RuntimeError::Invalid)?,
                    None => local_llm::default_endpoint_base(port),
                };
                let status = local_llm::probe_server(&target).await;
                if json {
                    return emit(&serde_json::json!({
                        "endpoint": target,
                        "server": status,
                    }));
                }
                println!("{}", format_local_llm_status_human(&status));
                return Ok(());
            }
            LocalLlmCommand::Stop => {
                let stopped = local_llm::stop_managed_server()
                    .map_err(runtime::RuntimeError::Invalid)?;
                if json {
                    return emit(&serde_json::json!({"stopped": stopped}));
                }
                if stopped {
                    println!("Stopped managed local LLM server.");
                } else {
                    println!("No managed local LLM server was running.");
                }
                return Ok(());
            }
        }
    }
    if let Command::Neural { command, request_id } = cli.command {
        let root=cli.state_root.as_deref().ok_or_else(||argument("--state-root"))?;
        let result=ai_personas::neural::cli::execute_with_request(root,cli.operator.as_deref().unwrap_or("user"),command,request_id.as_deref()).await
            .map_err(|e|runtime::RuntimeError::Invalid(e.to_string()))?;
        return emit(&result);
    }
    match &cli.command {
        Command::ComputeWorker => {
            return ai_personas::neural::workspace::compute_worker().map_err(|e|runtime::RuntimeError::Invalid(e.to_string()));
        }
        Command::WasiWorker => {
            return ai_personas::neural::commands::wasi_worker().map_err(|e|runtime::RuntimeError::Invalid(e.to_string()));
        }
        Command::Character { package, appraisal, compare } => {
            use ai_personas::persona_model::{Appraisal, FeatureContract, ModelPackage};
            let contract = FeatureContract::standard();
            let Some(package) = package else {
                let digest = contract.digest().map_err(runtime::RuntimeError::Invalid)?;
                return emit(&serde_json::json!({"contract":contract, "digest":digest}));
            };
            let model: ModelPackage = runtime::read_json_file(package, 0)?;
            let appraisal: Appraisal = appraisal.as_deref()
                .map(|path| runtime::read_json_file(path, 0)).transpose()?.unwrap_or_default();
            let inspect = |model: &ModelPackage| -> runtime::Result<_> {
                let evaluation = model.evaluate(&contract, &appraisal).map_err(runtime::RuntimeError::Invalid)?;
                let numerical = model.numerical_digest(&contract).map_err(runtime::RuntimeError::Invalid)?;
                let connections=model.appraisal_connections(&contract).map_err(runtime::RuntimeError::Invalid)?;
                Ok(serde_json::json!({"owner":model.persona, "package":evaluation.model,"appraisal_connections":connections,
                    "numerical":numerical, "evaluation":evaluation}))
            };
            let inspected = inspect(&model)?;
            if let Some(path) = compare {
                let other: ModelPackage = runtime::read_json_file(path, 0)?;
                if other.persona != model.persona {
                    return Err(runtime::RuntimeError::Invalid("Comparison requires the same persona owner".into()));
                }
                let comparison = inspect(&other)?;
                let outputs = &inspected["evaluation"]["outputs"];
                let changed_outputs: Vec<_> = contract.outputs.iter().map(|axis| &axis.id)
                    .filter(|id| outputs[*id]["value"] != comparison["evaluation"]["outputs"][*id]["value"])
                    .collect();
                return emit(&serde_json::json!({"base":inspected, "comparison":comparison,
                    "numerical_change":inspected["numerical"] != comparison["numerical"],
                    "changed_outputs_on_this_appraisal":changed_outputs}));
            }
            return emit(&inspected);
        }
        Command::Setup {
            provider_config,
            persona_seeds,
            working_directory,
            destination,
            cohort,
        } => {
            let root = launch::state_root(cli.state_root.as_deref())?;
            let operator = cli
                .operator
                .as_deref()
                .ok_or_else(|| argument("--operator"))?;
            let settings = launch::Setup {
                cohort: *cohort,
                destination: destination.clone(),
                provider: runtime::read_json_file(provider_config, 262_144)?,
                working_directory: working_directory.clone(),
            };
            let seeds = runtime::read_json_file(persona_seeds, 65_536)?;
            launch::setup(&root, operator, settings, seeds)?;
            return emit(&serde_json::json!({"setup_saved":true,"inference_performed":false}));
        }
        Command::Run {
            need,
            resume,
            require_acceptance,
            json,
        } => {
            let root = launch::state_root(cli.state_root.as_deref())?;
            let mut app = launch::open(&root, cli.operator.as_deref())?;
            let work = match (need, resume) {
                (Some(need), None) => {
                    launch::start_with_acceptance(&mut app, need, *require_acceptance)?
                }
                (None, Some(work)) => work.clone(),
                _ => return Err(argument("exactly one need or --resume")),
            };
            eprintln!("Work {work}");
            let result = if resume.is_some() {
                launch::continue_run(&mut app, &work).await?
            } else {
                launch::run(&mut app, &work).await?
            };
            return emit_result(&result, *json);
        }
        Command::Result { work, json, export_directory } => {
            let root = launch::state_root(cli.state_root.as_deref())?;
            if let Some(destination) = export_directory {
                return emit(&launch::export_result_at(&root, cli.operator.as_deref(), work, destination)?);
            }
            let output = launch::result_at(&root, cli.operator.as_deref(), work)?;
            return emit_result(&output, *json);
        }
        Command::Schema => {
            return emit(&serde_json::json!({"decision":protocol::decision_schema(),
            "provider_transport":protocol::ordinary_provider_schema(true),
            "provider_transport_without_need_proposals":protocol::ordinary_provider_schema(false),
            "initialization_provider_transport":protocol::initialization_provider_schema(),
            "ordinary_provider_carrier":{"type":"custom","name":"submit_decision",
                "scope":"oauth_responses_only",
                "api_key_responses":{"type":"json_schema","strict":false},
                "anthropic_messages":{"type":"tool","name":"submit_decision"},
                "grammar":provider::ordinary_decision_grammar(true),
                "grammar_without_need_proposals":provider::ordinary_decision_grammar(false),
                "unsupported_schema_fallback":"non-strict json_schema"},
            "legacy_provider_transport":runtime::provider_schema(),
            "adopt_response_input":"complete raw Decision JSON",
            "work_capability":{"id":"work.command.v1","binding_revision":runtime::work_binding(),"inputs":runtime::work_schema()}}))
        }
        Command::ValidateResponse { file } => {
            let bytes = runtime::read_regular_file(file)?;
            let decision = protocol::parse_decision(&bytes)?;
            return emit(
                &serde_json::json!({"structurally_valid":true,"invocation_id":decision.invocation_id,
                "authorized":false,"adopted":false,"effects_dispatched":false}),
            );
        }
        Command::DispatchSynthetic { .. } => {
            return Err(runtime::RuntimeError::NotReady(
                "standalone synthetic dispatch cannot retain execution ownership; use synthetic-submit"
                    .into(),
            ));
        }
        Command::ProviderReadiness | Command::Doctor => {
            return emit(&runtime::readiness());
        }
        _ => (),
    }
    let root = cli
        .state_root
        .as_ref()
        .ok_or_else(|| argument("--state-root"))?;
    let operator = cli
        .operator
        .as_deref()
        .ok_or_else(|| argument("--operator"))?;
    if let Command::Development {
        persona,
        source,
        invocation,
    } = &cli.command
    {
        return emit(&launch::development_at(
            root,
            operator,
            persona,
            source.as_deref(),
            invocation.as_deref(),
        )?);
    }
    if let Command::IntakeSourceSnapshot { work } = &cli.command {
        return emit(&launch::episode_selection::snapshot_at(root, operator, work)?);
    }
    if let Command::SelectIntakeSource { file } = &cli.command {
        let request = runtime::read_json_file(file, 0)?;
        return emit(&launch::episode_selection::select_at(root, operator, &request, runtime::unix_now()?)?);
    }
    if let Command::AmendWorkSnapshot { work } = &cli.command {
        return emit(&launch::task_amendment::snapshot(root, operator, work)?);
    }
    if let Command::AmendWork { file } = &cli.command {
        let input = runtime::read_json_file(file, 262_144)?;
        return emit(&launch::task_amendment::amend(root, operator, &input)?);
    }
    if let Command::Feedback { file } = &cli.command {
        let input: launch::FeedbackInput = runtime::read_json_file(file, 65_536)?;
        input.validate()?;
        let mut app = launch::open(root, Some(operator))?;
        return emit(&launch::feedback(
            &mut app,
            operator,
            &input,
            runtime::unix_now()?,
        )?);
    }
    if let Command::Questions { work } = &cli.command {
        return emit(&launch::shared_questions_at(
            root,
            operator,
            work,
            runtime::unix_now()?,
        )?);
    }
    if let Command::AnswerQuestion { file } = &cli.command {
        let input: launch::QuestionAnswerInput = runtime::read_json_file(file, 65_536)?;
        input.validate()?;
        let mut app = launch::open(root, Some(operator))?;
        return emit(&launch::answer_question(
            &mut app,
            operator,
            &input,
            runtime::unix_now()?,
        )?);
    }
    if let Command::ImportSupportingFile { file } = &cli.command {
        // Parse and validate before normal open can perform metered orphan recovery.
        let request: ImportSupportingFileRequest = runtime::read_json_file(file, 262_144)?;
        request.validate(operator)?;
        let mut app = launch::open(root, Some(operator))?;
        let source = request.record.source.clone();
        let revision = request.record.revision.clone();
        app.import_files(
            operator,
            &request.owner,
            vec![request.record],
            true,
            runtime::unix_now()?,
        )?;
        return emit(&serde_json::json!({
            "stored":"operator_import", "owner":request.owner,
            "source":source, "revision":revision, "protected":true,
            "selected":false, "persona_resumed":false, "inference_performed":false,
            "event_delivered":false, "budget_reset":false
        }));
    }
    if let Command::GrantComputation { file } = &cli.command {
        let request: runtime::ComputationGrantRequest = runtime::read_json_file(file, 16_384)?;
        let mut app = launch::open(root, Some(operator))?;
        return emit(&app.grant_computation(operator, request, runtime::unix_now()?)?);
    }
    if let Command::RevokeComputation { grant } = &cli.command {
        let mut app = launch::open(root, Some(operator))?;
        app.revoke_computation(operator, grant)?;
        return emit(&serde_json::json!({"revoked":grant}));
    }
    if let Command::RecoverComputations = &cli.command {
        let mut app = launch::open(root, Some(operator))?;
        let count = app.recover_computations(runtime::unix_now()?)?;
        return emit(&serde_json::json!({"settled_jobs":count,"dispatched_replayed":false}));
    }
    if let Command::GrantHttpFetch { file } = &cli.command {
        let request: runtime::HttpFetchGrantRequest = runtime::read_json_file(file, 16_384)?;
        let mut app = launch::open(root, Some(operator))?;
        return emit(&app.grant_http_fetch(operator, request, runtime::unix_now()?)?);
    }
    if let Command::RevokeHttpFetch { grant } = &cli.command {
        let mut app = launch::open(root, Some(operator))?;
        app.revoke_http_fetch(operator, grant)?;
        return emit(&serde_json::json!({"revoked":grant}));
    }
    if let Command::RecoverHttpFetches = &cli.command {
        let mut app = launch::open(root, Some(operator))?;
        let count = app.recover_http_fetches(runtime::unix_now()?)?;
        return emit(&serde_json::json!({"visited_jobs":count,"dispatched_replayed":false}));
    }
    if let Command::RecoverHostCommands = &cli.command {
        let mut app = launch::open(root, Some(operator))?;
        let count = app.recover_host_commands(runtime::unix_now()?)?;
        return emit(&serde_json::json!({"visited_jobs":count,"dispatched_replayed":false}));
    }
    if let Command::ToolGrantSnapshot { kind, grant } = &cli.command {
        let kind = match kind.as_str() {
            "computation" => runtime::ToolGrantKind::Computation,
            "http_fetch" => runtime::ToolGrantKind::HttpFetch,
            _ => unreachable!(),
        };
        let mut app = launch::open(root, Some(operator))?;
        return emit(&app.tool_grant_update_snapshot(operator, kind, grant, runtime::unix_now()?)?);
    }
    if let Command::UpdateToolGrant { file, apply, .. } = &cli.command {
        let request: runtime::ToolGrantUpdateRequest = runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        let mut app = launch::open(root, Some(operator))?;
        return emit(&app.update_tool_grant(operator, request, *apply, runtime::unix_now()?)?);
    }
    if let Command::InitState { config } = &cli.command {
        let config: Config = runtime::read_json_file(config, 4 * 1024 * 1024)?;
        let mut app = Runtime::create(root, config, operator)?;
        return emit(&app.status()?);
    }
    // Reject malformed requests and attribution mismatches before opening state.
    let closure_anchor_request = if let Command::RecoverClosureAnchor { file } = &cli.command {
        let request: runtime::RecoverClosureAnchorRequest = runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let migration_request = if let Command::MigrateProvider { file, .. } = &cli.command {
        let request: launch::ProviderMigrationRequest = runtime::read_json_file(file, 262_144)?;
        if request.operator != operator {
            return Err(runtime::RuntimeError::Invalid(
                "migration request operator must match --operator".into(),
            ));
        }
        Some(request)
    } else {
        None
    };
    let admission_extension_request = if let Command::ExtendLaunchAdmission {
        file,
        preview,
        apply,
    } = &cli.command
    {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::LaunchAdmissionExtensionRequest =
            runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let head_compaction_request = if let Command::CompactStoreHeads {
        file, preview, apply,
    } = &cli.command {
        if preview == apply { return Err(argument("exactly one of --preview or --apply")); }
        let request: ai_personas::store::HeadCompactionRequest = runtime::read_json_file(file, 16_384)?;
        launch::head_compaction::validate(&request, operator)?;
        Some(request)
    } else { None };
    let store_capacity_request = if let Command::ExtendStoreCapacity {
        file, preview, apply,
    } = &cli.command {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let value: serde_json::Value = runtime::read_json_file(file, 16_384)?;
        for path in [
            "", "/expected_runtime", "/expected_launch", "/expected_limits",
            "/expected_limits/total", "/expected_limits/protected_closeout",
        ] {
            if !value.pointer(path).is_some_and(serde_json::Value::is_object) {
                return Err(argument("capacity request requires JSON objects"));
            }
        }
        let request: ai_personas::store::CapacityExtensionRequest = serde_json::from_value(value)?;
        launch::store_capacity::validate(&request, operator)?;
        Some(request)
    } else {
        None
    };
    let context_capacity_request = if let Command::ExtendContextCapacity {
        file, preview, apply,
    } = &cli.command {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let value: serde_json::Value = runtime::read_json_file(file, 16_384)?;
        for path in ["", "/expected_runtime", "/expected_launch"] {
            if !value.pointer(path).is_some_and(serde_json::Value::is_object) {
                return Err(argument("context capacity request requires JSON objects"));
            }
        }
        let request: launch::context_capacity::ContextCapacityRequest = serde_json::from_value(value)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let lifecycle_request = if let Command::ChangePersonaLifecycle { file, preview, apply } = &cli.command {
        if preview == apply { return Err(argument("exactly one of --preview or --apply")); }
        let request: launch::persona_lifecycle::Request = runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        Some(request)
    } else { None };
    let work_guides_request = if let Command::InstallWorkCommandGuides { file, preview, apply } = &cli.command {
        if preview == apply { return Err(argument("exactly one of --preview or --apply")); }
        let value: serde_json::Value = runtime::read_json_file(file, 16_384)?;
        for path in ["", "/expected_runtime", "/expected_launch"] {
            if !value.pointer(path).is_some_and(serde_json::Value::is_object) {
                return Err(argument("native-guide installation request requires JSON objects"));
            }
        }
        let request: launch::work_command_guides::Request = serde_json::from_value(value)?;
        request.validate(operator)?;
        Some(request)
    } else { None };
    let birth_request = if let Command::CreatePersonaFromProposal { file, preview, apply } = &cli.command {
        if preview == apply { return Err(argument("exactly one of --preview or --apply")); }
        let value: serde_json::Value = runtime::read_json_file(file, 16_384)?;
        for path in ["", "/proposal", "/expected_runtime", "/expected_launch"] {
            if !value.pointer(path).is_some_and(serde_json::Value::is_object) {
                return Err(argument("persona creation request requires JSON objects"));
            }
        }
        let request: launch::persona_birth::Request = serde_json::from_value(value)?;
        request.validate(operator)?;
        Some(request)
    } else { None };
    let work_resource_grant_request = if let Command::GrantWorkResources {
        file,
        preview,
        apply,
    } = &cli.command
    {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::WorkResourceGrantRequest = runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let repair_allocation_request = if let Command::AllocateWorkRepair {
        file, preview, apply,
    } = &cli.command {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::RepairAllocationRequest = runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let human_intake_request = if let Command::AdmitHumanNeed {
        file,
        preview,
        apply,
    } = &cli.command
    {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::HumanIntakeRequest = runtime::read_json_file(file, 65_536)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let intake_delegation_request = if let Command::GrantIntakeDelegation {
        file,
        preview,
        apply,
    } = &cli.command
    {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::IntakeDelegationRequest = runtime::read_json_file(file, 32_768)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let need_admission_request = if let Command::AdmitNeedProposal {
        file,
        preview,
        apply,
    } = &cli.command
    {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::AdmitNeedProposalRequest = runtime::read_json_file(file, 16_384)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let intake_revocation_request = if let Command::RevokeIntakeDelegation {
        file,
        preview,
        apply,
    } = &cli.command
    {
        if preview == apply {
            return Err(argument("exactly one of --preview or --apply"));
        }
        let request: launch::IntakeDelegationRevocationRequest =
            runtime::read_json_file(file, 32_768)?;
        request.validate(operator)?;
        Some(request)
    } else {
        None
    };
    let intake_selection = match &cli.command {
        Command::Prepare {
            intake_delegation: Some(file),
            ..
        }
        | Command::Step {
            intake_delegation: Some(file),
            ..
        } => {
            let selection: protocol::need::GrantReference = runtime::read_json_file(file, 4096)?;
            selection.validate()?;
            Some(selection)
        }
        _ => None,
    };
    // Untrusted response structure is checked before opening or reading managed state.
    let response_bytes = if let Command::AdoptResponse { file, .. }
    | Command::SyntheticSubmit { file, .. } = &cli.command
    {
        let bytes = runtime::read_regular_file(file)?;
        protocol::parse_decision(&bytes)?;
        Some(bytes)
    } else {
        None
    };
    if let Command::TerminalEvidence { invocation } = &cli.command {
        return emit(&Runtime::terminal_evidence_at(root, invocation)?);
    }
    // Only explicit host closeout commands may select protected control reads
    // and writes. The restricted handle cannot prepare, resume, or adopt work.
    if matches!(
        &cli.command,
        Command::AcknowledgeCompleteRejection { .. }
            | Command::Pause { .. }
            | Command::PausePersona { .. }
            | Command::QuarantinePersona { .. }
            | Command::Closeout { .. }
    ) {
        let mut app = Runtime::open_for_closeout(root)?;
        return match &cli.command {
            Command::AcknowledgeCompleteRejection {
                invocation,
                reference,
            } => {
                let reference = runtime::read_json_file(reference, 4096)?;
                app.acknowledge_complete_rejection(operator, invocation, reference)?;
                emit(
                    &serde_json::json!({"complete_response_rejected":true,"replayed":false,"usage":"unknown"}),
                )
            }
            Command::Pause { work, reason } => {
                app.pause(operator, work, reason)?;
                emit(&serde_json::json!({"paused":true,"goal_completed":false}))
            }
            Command::PausePersona { persona, reason } => {
                app.pause_persona(operator, persona, reason)?;
                emit(&serde_json::json!({"persona":persona,"paused":true,"obligations_resolved":false,"inference_performed":false,"budget_reset":false}))
            }
            Command::QuarantinePersona { persona, reason } => {
                app.quarantine_persona(operator, persona, reason)?;
                emit(&serde_json::json!({"persona":persona,"quarantined":true,"obligations_resolved":false,"inference_performed":false,"budget_reset":false}))
            }
            Command::Closeout {
                work,
                reason,
                canceled,
            } => {
                app.closeout(operator, work, *canceled, reason)?;
                emit(
                    &serde_json::json!({"closed_out":true,"goal_completed":false,"canceled":canceled}),
                )
            }
            _ => unreachable!(),
        };
    }
    // Capacity control must remain available when Ordinary reads are spent.
    // Its narrow launcher entry meters authority reads against existing Closeout
    // resources and performs no ordinary open recovery or model execution.
    match &cli.command {
        Command::WorkCommandGuidesSnapshot => {
            return emit(&launch::work_command_guides::snapshot_at(root, operator)?);
        }
        Command::InstallWorkCommandGuides { apply, .. } => {
            return emit(&launch::work_command_guides::install_at(root,
                work_guides_request.as_ref().expect("native-guide request checked"), *apply, runtime::unix_now()?)?);
        }
        Command::PersonaBirthSnapshot { parent } => {
            return emit(&launch::persona_birth::snapshot_at(root, operator, parent)?);
        }
        Command::CreatePersonaFromProposal { apply, .. } => {
            return emit(&launch::persona_birth::create_at(root,
                birth_request.as_ref().expect("birth request validated"), *apply, runtime::unix_now()?)?);
        }
        Command::PersonaLifecycleSnapshot { persona } => {
            return emit(&launch::persona_lifecycle::snapshot_at(root,operator,persona,runtime::unix_now()?)?);
        }
        Command::ChangePersonaLifecycle { apply, .. } => {
            return emit(&launch::persona_lifecycle::change_at(root,
                lifecycle_request.as_ref().expect("lifecycle request validated"),*apply,runtime::unix_now()?)?);
        }
        Command::OptionalActivitySnapshot => {
            return emit(&launch::optional_activity_snapshot_at(root,operator,runtime::unix_now()?)?);
        }
        Command::ContextCapacitySnapshot => {
            return emit(&launch::context_capacity::snapshot_at(root, operator)?);
        }
        Command::ExtendContextCapacity { apply, .. } => {
            return emit(&launch::context_capacity::extend_at(
                root,
                context_capacity_request.as_ref().expect("context request validated"),
                *apply,
                runtime::unix_now()?,
            )?);
        }
        Command::StoreCapacitySnapshot => {
            return emit(&launch::store_capacity::snapshot_at(root, operator)?);
        }
        Command::CompactStoreHeads { apply, .. } => {
            return emit(&launch::head_compaction::compact_at(root,
                head_compaction_request.as_ref().expect("head compaction request checked"), *apply)?);
        }
        Command::ExtendStoreCapacity { apply, .. } => {
            return emit(&launch::store_capacity::extend_at(
                root,
                store_capacity_request.as_ref().expect("capacity request validated before open"),
                *apply,
            )?);
        }
        Command::WorkRepairSnapshot { work } => {
            return emit(&launch::work_repair_snapshot_at(root, operator, work)?);
        }
        Command::AllocateWorkRepair { apply, .. } => {
            return emit(&launch::allocate_work_repair_at(
                root,
                repair_allocation_request.as_ref().expect("repair allocation validated"),
                *apply,
                runtime::unix_now()?,
            )?);
        }
        _ => {}
    }
    let mut app = Runtime::open(root)?;
    let now = runtime::unix_now()?;
    match cli.command {
        Command::LaunchAdmissionSnapshot => {
            emit(&launch::launch_admission_snapshot(&mut app, operator)?)
        }
        Command::ExtendLaunchAdmission { preview, apply, .. } => {
            let request = admission_extension_request
                .as_ref()
                .expect("admission extension request checked before opening state");
            match (preview, apply) {
                (true, false) => emit(&launch::preview_launch_admission_extension(
                    &mut app, request, now,
                )?),
                (false, true) => emit(&launch::extend_launch_admission(&mut app, request, now)?),
                _ => Err(argument("exactly one of --preview or --apply")),
            }
        }
        Command::HumanIntakeSnapshot => emit(&launch::human_intake_snapshot(&mut app, operator)?),
        Command::OptionalActivitySnapshot => unreachable!("optional inspection handled before ordinary open"),
        Command::GrantOptionalActivity { file } => {
            let request: launch::OptionalActivityRequest = runtime::read_json_file(&file,32_768)?;
            if request.operator != operator { return Err(argument("optional activity operator mismatch")); }
            emit(&launch::grant_optional_activity(&mut app,&request,now)?)
        }
        Command::StartOptionalActivity { file } => {
            let request: launch::OptionalActivityStart = runtime::read_json_file(&file,4096)?;
            if request.operator != operator { return Err(argument("optional activity operator mismatch")); }
            emit(&launch::start_optional_activity(&mut app,&request,now)?)
        }
        Command::RevokeOptionalActivity { file } => {
            let request: launch::OptionalActivityRevocation = runtime::read_json_file(&file,8192)?;
            if request.operator != operator { return Err(argument("optional activity operator mismatch")); }
            emit(&launch::revoke_optional_activity(&mut app,&request,now)?)
        }
        Command::ContextCapacitySnapshot | Command::ExtendContextCapacity { .. } => {
            unreachable!("context capacity handled before ordinary open")
        }
        Command::PersonaLifecycleSnapshot { .. } | Command::ChangePersonaLifecycle { .. } => {
            unreachable!("lifecycle handled before ordinary open")
        }
        Command::WorkCommandGuidesSnapshot | Command::InstallWorkCommandGuides { .. } => {
            unreachable!("native-guide installation handled before ordinary open")
        }
        Command::PersonaBirthSnapshot { .. } | Command::CreatePersonaFromProposal { .. } => {
            unreachable!("birth handled before ordinary open")
        }
        Command::StoreCapacitySnapshot | Command::ExtendStoreCapacity { .. } => {
            unreachable!("capacity control handled before ordinary open")
        }
        Command::CompactStoreHeads { .. } => {
            unreachable!("head compaction handled before ordinary open")
        }
        Command::WorkRepairSnapshot { .. } | Command::AllocateWorkRepair { .. } => {
            unreachable!("repair allocation handled before ordinary open")
        }
        Command::WorkResourceGrantSnapshot { work } => emit(&launch::work_resource_grant_snapshot(
            &mut app, operator, &work,
        )?),
        Command::GrantWorkResources { preview, apply, .. } => {
            let request = work_resource_grant_request
                .as_ref()
                .expect("work resource grant checked before opening state");
            match (preview, apply) {
                (true, false) => emit(&launch::preview_work_resource_grant(
                    &mut app, request, now,
                )?),
                (false, true) => emit(&launch::grant_work_resources(&mut app, request, now)?),
                _ => Err(argument("exactly one of --preview or --apply")),
            }
        }
        Command::AdmitHumanNeed { preview, apply, .. } => {
            let request = human_intake_request
                .as_ref()
                .expect("human intake checked before opening state");
            match (preview, apply) {
                (true, false) => emit(&launch::preview_human_intake(&mut app, request, now)?),
                (false, true) => emit(&launch::admit_human_need(&mut app, request, now)?),
                _ => Err(argument("exactly one of --preview or --apply")),
            }
        }
        Command::IntakeDelegationSnapshot => emit(&launch::intake_delegation_snapshot(
            &mut app, operator, now,
        )?),
        Command::IntakeEpisodeSnapshot { work } => {
            emit(&app.intake_episode_snapshot(operator, &work)?)
        }
        Command::GrantIntakeDelegation { preview, apply, .. } => {
            let request = intake_delegation_request
                .as_ref()
                .ok_or_else(|| argument("validated delegation request"))?;
            match (preview, apply) {
                (true, false) => emit(&launch::preview_intake_delegation(&mut app, request, now)?),
                (false, true) => emit(&launch::grant_intake_delegation(&mut app, request, now)?),
                _ => Err(argument("exactly one of --preview or --apply")),
            }
        }
        Command::AdmitNeedProposal { preview, apply, .. } => {
            let request = need_admission_request
                .as_ref()
                .ok_or_else(|| argument("validated need admission request"))?;
            match (preview, apply) {
                (true, false) => emit(&launch::preview_admit_need_proposal(
                    &mut app, request, now,
                )?),
                (false, true) => emit(&launch::admit_need_proposal(&mut app, request, now)?),
                _ => Err(argument("exactly one of --preview or --apply")),
            }
        }
        Command::RevokeIntakeDelegation { preview, apply, .. } => {
            let request = intake_revocation_request
                .as_ref()
                .ok_or_else(|| argument("validated revocation request"))?;
            match (preview, apply) {
                (true, false) => emit(&launch::preview_intake_delegation_revocation(
                    &mut app, request, now,
                )?),
                (false, true) => emit(&launch::revoke_intake_delegation(&mut app, request, now)?),
                _ => Err(argument("exactly one of --preview or --apply")),
            }
        }
        Command::ProviderMigrationSnapshot => emit(&launch::migration_snapshot(&mut app)?),
        Command::RetireStoppedInvocations => emit(&serde_json::json!({
            "retired_invocations": launch::retire_stopped_invocations(&mut app, operator, now)?,
            "inference_performed": false, "work_resumed": false, "replay_authorized": false,
        })),
        Command::MigrateProvider { preview, .. } => {
            let request = migration_request
                .as_ref()
                .expect("migration request checked before opening state");
            if preview {
                emit(&launch::preview_provider_migration(&mut app, request, now)?)
            } else {
                emit(&launch::migrate_provider(&mut app, request, now)?)
            }
        }
        Command::RecoverClosureAnchor { .. } => {
            let request = closure_anchor_request
                .as_ref()
                .expect("closure anchor request checked before opening state");
            emit(&app.recover_closure_anchor(operator, request, now)?)
        }
        Command::StakeholderDecision { file } => {
            let request: runtime::HumanStakeholderDecisionRequest =
                runtime::read_json_file(&file, 16_384)?;
            emit(&app.record_stakeholder_decision(operator, request, now)?)
        }
        Command::AddPersonaSeed { file } => {
            let seed: Seed = runtime::read_json_file(&file, 262_144)?;
            app.add_persona_seed(operator, seed)?;
            emit(
                &serde_json::json!({"stored":"operator_attributed_seed","character_accepted":false}),
            )
        }
        Command::ImportPersona { file } => {
            let import: PersonaImport = runtime::read_json_file(&file, 1024 * 1024)?;
            app.import_persona(operator, import, now)?;
            emit(&serde_json::json!({"stored":"operator_import","generated_by_llm":false}))
        }
        Command::AddNeed { file } => {
            let need: NeedInput = runtime::read_json_file(&file, 1024 * 1024)?;
            let review_readiness = runtime::formal_review_readiness_for_need(&need);
            app.add_need(operator, need)?;
            let mut receipt = serde_json::json!({
                "need_recorded":true,"responsibility_requires_own_response":true
            });
            if !review_readiness.is_null() {
                receipt["formal_review_readiness"] = review_readiness;
            }
            emit(&receipt)
        }
        Command::Prepare {
            persona,
            work,
            invocation,
            profile,
            intake_delegation: _,
        } => {
            let request = PrepareRequest {
                id: invocation,
                persona,
                work,
                profile: profile.into(),
                mode: Mode::Ordinary,
            };
            let prepared = match intake_selection {
                Some(selection) => app.prepare_with_intake_delegation(request, selection, now)?,
                None => app.prepare(request, now)?,
            };
            emit(&prepared)
        }
        Command::SyntheticSubmit { invocation, .. } => {
            let bytes = response_bytes.expect("synthetic response was parsed before opening state");
            emit(&app.submit_synthetic(&invocation, &bytes, now)?)
        }
        Command::AdoptResponse { invocation, .. } => {
            let bytes = response_bytes.expect("adopt response was parsed before opening state");
            emit(&app.adopt_response(&invocation, &bytes, now)?)
        }
        Command::Status => emit(&app.status()?),
        Command::Development { .. } => {
            unreachable!("development inspection handled before recovery")
        }
        Command::IntakeSourceSnapshot { .. } | Command::SelectIntakeSource { .. } => {
            unreachable!("source selection handled before recovery")
        }
        Command::Feedback { .. } => unreachable!("feedback handled before dispatch"),
        Command::AmendWork { .. } | Command::AmendWorkSnapshot { .. } => {
            unreachable!("amendment handled before execution-owner recovery")
        }
        Command::Questions { .. } | Command::AnswerQuestion { .. } => {
            unreachable!("shared questions handled before dispatch")
        }
        Command::ProvisionCloseout => {
            app.provision_closeout(operator)?;
            emit(
                &serde_json::json!({"closeout_capacity_provisioned":true,"allowance_increased":false}),
            )
        }
        Command::SchedulerInspect { max_entries } => {
            emit(&app.scheduler_inspect(runtime::SchedulerInspectRequest { max_entries }, now)?)
        }
        Command::SchedulerPrepare {
            invocation,
            max_considerations,
        } => emit(&app.scheduler_prepare(
            runtime::SchedulerPrepareRequest {
                invocation_id: invocation,
                max_considerations,
            },
            now,
        )?),
        Command::RegisterDependency { file } => {
            let request: runtime::RegisterDependencyRequest =
                runtime::read_json_file(&file, 262_144)?;
            emit(&app.register_dependency(operator, request, now)?)
        }
        Command::DeliverLocalEvent { file } => {
            let request: runtime::DeliverLocalEventRequest =
                runtime::read_json_file(&file, 262_144)?;
            emit(&app.deliver_local_event(operator, request, now)?)
        }
        Command::ResumeWork { work } => {
            app.resume_work(operator, &work)?;
            emit(
                &serde_json::json!({"work_resumed":true,"persona_permissions_changed":false,"dispatched":false,"budget_reset":false}),
            )
        }
        Command::AcknowledgeFailedAttempt {
            invocation,
            reference,
            acknowledge_remote_unknown,
        } => {
            let reference = runtime::read_json_file(&reference, 4096)?;
            let acknowledgment = app.acknowledge_failed_attempt(
                operator,
                &invocation,
                reference,
                acknowledge_remote_unknown,
            )?;
            emit(
                &serde_json::json!({"acknowledgment":acknowledgment.exact_ref()?,"receipt":acknowledgment,
                "persona_held":true,"dispatched":false,"remote_outcome":"unknown","replay_authorized":false}),
            )
        }
        Command::Resume {
            persona,
            work,
            failed_attempt_ack,
        } => {
            if let Some(path) = failed_attempt_ack {
                app.resume_after_failed_attempt(
                    operator,
                    &persona,
                    &work,
                    runtime::read_json_file(&path, 4096)?,
                )?;
            } else {
                app.resume(operator, &persona, &work)?;
            }
            emit(
                &serde_json::json!({"fresh_admission_permitted":true,"dispatched":false,"budget_reset":false}),
            )
        }
        Command::Inbox { recipient, work } => emit(&app.inbox(&recipient, &work)?),
        Command::Step {
            persona,
            work,
            invocation,
            profile,
            provider_config,
            working_directory,
            intake_delegation: _,
        } => {
            let profile: Profile = profile.into();
            // Reject removed execution profiles before reading provider settings.
            if profile != Profile::Direct {
                return Err(runtime::RuntimeError::NotReady("live step requires --profile direct; legacy CLI dispatch was removed and strict remote guarantees remain unavailable".into()));
            }
            let settings: DirectProviderSettings =
                runtime::read_json_file(&provider_config, 262_144)?;
            let request = PrepareRequest {
                id: invocation,
                persona,
                work,
                profile,
                mode: Mode::Ordinary,
            };
            let report = match intake_selection {
                Some(selection) => {
                    app.step_with_intake_delegation(
                        request,
                        selection,
                        settings,
                        working_directory,
                        now,
                    )
                    .await?
                }
                None => app.step(request, settings, working_directory, now).await?,
            };
            emit(&report)
        }
        Command::Schema
        | Command::ComputeWorker
        | Command::WasiWorker
        | Command::Character { .. }
        | Command::LocalLlm { .. }
        | Command::Neural { .. }
        | Command::Setup { .. }
        | Command::Run { .. }
        | Command::Result { .. }
        | Command::TerminalEvidence { .. }
        | Command::AcknowledgeCompleteRejection { .. }
        | Command::Pause { .. }
        | Command::PausePersona { .. }
        | Command::QuarantinePersona { .. }
        | Command::Closeout { .. }
        | Command::ValidateResponse { .. }
        | Command::ImportSupportingFile { .. }
        | Command::GrantComputation { .. }
        | Command::RevokeComputation { .. }
        | Command::GrantHttpFetch { .. }
        | Command::RevokeHttpFetch { .. }
        | Command::RecoverHttpFetches
        | Command::RecoverHostCommands
        | Command::RecoverComputations
        | Command::ToolGrantSnapshot { .. }
        | Command::UpdateToolGrant { .. }
        | Command::InitState { .. }
        | Command::DispatchSynthetic { .. }
        | Command::ProviderReadiness
        | Command::Doctor => unreachable!(),
    }
}
