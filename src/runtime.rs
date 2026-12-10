//! Transactional application integration for the five production modules.
//!
//! Supported deployment: one trusted local operator, protected SQLite state,
//! explicit invocation admission, synthetic fixtures, and separately opted-in
//! explicitly configured direct HTTPS model transport. This is not an OS isolation boundary.
//! No scheduler, retry, provider probe, credential reader, or external-effect
//! runner is started implicitly. See `readiness` for deliberately blocked paths.
mod arrangements;
pub use arrangements::{
    ArrangementCommitment, ArrangementDecisionRuleInput, ArrangementTermsInput,
    ArtifactTransferInput, CommitmentChangeInput, WorkExactRef,
};
mod closure_readiness;
pub use closure_readiness::RecoverClosureAnchorRequest;
mod delivery_evidence;
mod requester_results;
mod discovery;
mod failed_attempt;
mod invocation_leases;
pub(crate) use invocation_leases::check_invocation_leases;
mod decision_scope;
mod provider_calls;
mod rejected_continuation;
mod orphaned_continuation;
mod history;
mod initialization;
mod work_guides;
mod work_instructions;
mod work_input_diagnostics;
mod input_files;
mod message_references;
mod intake;
pub use intake::WorkAllocation;
pub(crate) mod lifecycle;
mod need_proposals;
mod optional_activity;
pub use need_proposals::{IntakeEpisodeSnapshot, NeedInterface, PendingNeedProposal};
#[path = "launch.rs"]
pub mod launch;
pub use launch::step_accounting::LaunchStepAllowance;
mod stakeholder;
mod state_storage;
mod retained_records;
pub use retained_records::RetainedRecords;
mod exposure;
pub use exposure::{Exposure, ExposureManifest};
pub(crate) use exposure::with_read_validation;
use crate::phase_timing;
mod tools;
mod effect_interfaces;
mod http_tools;
mod host_tools;
pub use host_tools::HostCommandInterface;
pub(crate) use host_tools::inputs_schema as host_command_inputs_schema;
mod tool_authorization;
pub use tool_authorization::{
    ToolGrantKind, ToolGrantUpdateFence, ToolGrantUpdateRequest, ToolGrantUpdateTerms,
};
mod context_fit_recovery;
mod provider_context_recovery;
mod write_conflicts;
mod file_edits;
pub use write_conflicts::NativeWriteConflict;
pub use http_tools::{HttpFetchGrantRequest, HttpFetchInterface};
pub use tools::{ComputationGrantRequest, ComputationInterface};
pub mod warnings;
mod work_inspection;
pub use stakeholder::{HumanStakeholderDecisionReceipt, HumanStakeholderDecisionRequest};

use crate::{files as f, protocol as p, provider, store as s, work as w};
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use thiserror::Error;

mod host_import;
mod image_input;
mod local_evidence;
mod maintenance;
mod observability;
mod observation_projection;
mod request_context;
mod requester_feedback;
mod requester_wait;
pub use requester_feedback::Disposition as RequesterFeedbackDisposition;
mod peer_feedback;
mod collaborators;
mod requested_work;
mod work_ancestry;
mod character_development;
mod provider_continuation;
mod judgment_citations;
pub(crate) mod affect;
pub use peer_feedback::Disposition as PeerFeedbackDisposition;
pub(crate) mod questions;
pub use questions::{
    QuestionConclusionInput, QuestionDisposition, QuestionInput, QuestionReplyAccount,
    QuestionReplyDisposition, QuestionReplyInput,
};
pub use local_evidence::{
    DeliverPendingMockEventRequest, IngestMockEvidenceRequest, LocalEvidenceBasis,
    LocalEvidenceBridge, LocalEvidenceIngestion, LocalEvidenceReceipt, MockEvidenceBasisRequest,
    PendingMockDependency, PendingMockRegistration, RegisterPendingMockRequest,
    LOCAL_EVIDENCE_SERIALIZATION,
};

mod lineage;
use lineage::{
    active_selection, admission, allocate_navigation, attributed_context, carry_expiry_witness,
    character_exposure, character_refs, check_exposure, check_import_references,
    checked_wire_reference, corpus, corpus_for_delivery, current_policy, expanded_exposure,
    exposure_permitted, extend_exposure, file_reference, lifetime, lineage_permitted,
    policy_permitted, prepared_exposure, record, revision_importer, scoped_policy,
    selection_digest, trace_exposure, trace_exposure_with_validated, validate_inventory,
    wire_reference, work_exposure,
};
mod planning;
use planning::{
    check_output_policy, known_navigation_bytes, plan_response, proposal_index, resolve, scope,
    select,
};
mod recovery_controls;
pub use recovery_controls::CloseoutRuntime;
pub(crate) use recovery_controls::{
    runtime_control_configuration, runtime_control_id, runtime_control_is_current,
    runtime_control_object, runtime_control_requirements,
};
use recovery_controls::{
    failure_recovery_exposure, recovery_correction_observation, resume_participant_state,
    resume_work_state, retained_failure_exposure, ContextFitFailure, ProtocolCorrection,
    RetainedFailureContext,
};
mod rendering;
use rendering::{
    check_repair_projection, covers, fit_checkpoint, overflow_trigger, render_mode_with_history,
    render_with_history, repair_navigation_parts, require_render_fit, Rendered,
};
mod scheduler_events;
pub use scheduler_events::{
    DeliverLocalEventRequest, ForegroundScan, LocalDependency, LocalEventOrigin, LocalEventReceipt,
    LocalEventRecord, MessageWait, RegisterDependencyRequest, SchedulerConsideration,
    SchedulerDisposition, SchedulerInspectRequest, SchedulerInspection, SchedulerPrepareRequest,
    SchedulerPrepareResult, SchedulerState, WorkAuthority,
};
pub(crate) use scheduler_events::runtime_opportunity;
use scheduler_events::{
    active_invocations, check_local_dependency_additions, check_local_dependency_capacity,
    check_work_authority, continuation_permit, event_observation_id,
    invalidate_replaced_message_waits, local_dependency_exposure, local_dependency_visible,
    message_wait_exposure, message_wait_visible, ordinary_opportunity, scheduler_change,
    scheduler_entry, supplied_local_events, SchedulerAdmission,
};
mod selection_repair;
use selection_repair::{plan_selection_repair, validate_selection_repair};
mod transport_adoption;
use transport_adoption::terminal_diagnostic;
mod work_actions;
pub use work_actions::{
    offer_revision, work_binding, work_schema, WorkInterface, WORK_INVOCATION_CONTRACT,
};
use work_actions::{
    action, action_at, add_observation, apply_work_actions, check_supplied_closure_record,
    check_supplied_citation_namespace, check_supplied_operation_inputs, deposit_message,
    deposit_message_for_thread, observe, resolved_work_operation, validate_messages, work_ref,
};

const STATE_ID: &str = s::RUNTIME_CONTROL_STATE_ID;

const RESPONSE_LIMIT: usize = 262_144;

const INPUT_LIMIT: usize = 4 * 1024 * 1024;

const PROMPT_MARGIN: usize = 4096;

// Existing metadata bound, including the StoredObject envelope.
const TERMINAL_EVIDENCE_BYTES: u64 = 64 * 1024;

const TERMINAL_BODY_HEADROOM: u64 = 1024;

fn terminal_evidence_capacity(response_bytes: usize) -> Result<u64> {
    // A UTF-8 byte can require six JSON bytes (for example NUL -> \\u0000).
    // The additional headroom covers field names, quotes, lengths and digests.
    (response_bytes as u64)
        .checked_mul(6)
        .and_then(|n| n.checked_add(TERMINAL_EVIDENCE_BYTES))
        .and_then(|n| n.checked_add(TERMINAL_BODY_HEADROOM))
        .ok_or_else(|| invalid("terminal evidence capacity overflow"))
}

/// Historical strict carrier, retained for onboarding and exact old admissions.
/// New persona admissions return the complete Decision directly, using the
/// applicable ordinary or initial-character schema. adopt_response always
/// accepts raw Decisions.
pub fn provider_schema() -> Value {
    json!({"type":"object","properties":{"decision_json":{"type":"string"}},
        "required":["decision_json"],"additionalProperties":false})
}

/// Decode the complete carrier exactly once. Inner validation is deliberately
/// separate so its exact decoded bytes, including whitespace, retain identity.
pub fn decode_provider_carrier(bytes: &[u8]) -> Result<String> {
    let value = f::parse_json_unique(bytes)
        .map_err(|e| invalid(format!("provider carrier: {e}")))?;
    let object = value
        .as_object()
        .ok_or_else(|| invalid("provider carrier must be an object"))?;
    require(
        object.len() == 1,
        "provider carrier must contain only decision_json",
    )?;
    object
        .get("decision_json")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| invalid("provider carrier decision_json must be a string"))
}

/// Interpret only the response format bound to this exact admission. Direct
/// JSON keeps the original UTF-8 bytes; it performs no repair or reserialization.
fn decode_provider_decision(bytes: &[u8], schema: &Value) -> Result<String> {
    if direct_decision_schema(schema) {
        String::from_utf8(bytes.to_vec()).map_err(|_| invalid("provider decision is not UTF-8"))
    } else {
        require(
            schema == &provider_schema(),
            "unsupported provider response schema",
        )?;
        decode_provider_carrier(bytes)
    }
}

fn direct_decision_schema(schema: &Value) -> bool {
    schema == &provider::json_object_schema()
        || p::initialization_provider_schema().as_ref() == Some(schema)
        || [false, true].into_iter().any(|needs| schema == &p::ordinary_provider_schema(needs))
}

fn persona_output_schema(initial_character: bool, need_proposals: bool) -> Value {
    if initial_character {
        p::initialization_provider_schema().unwrap_or_else(provider::json_object_schema)
    } else {
        p::ordinary_provider_schema(need_proposals)
    }
}

fn composite_id(kind: &str, parts: &[&str]) -> String {
    let mut result = format!("{}:{kind}", kind.len());
    for part in parts {
        result.push_str(&format!(":{}:{part}", part.len()));
    }
    result
}

/// Keep historical wire-valid identities byte-for-byte. Hash only composites
/// that cannot be cited through the strict Decision identifier contract. The
/// length-prefixed preimage retains tuple boundaries and the observation domain.
/// Retained records are never renamed; maintenance evidence alone recognizes
/// their exact canonical legacy form, still subject to supplied-record checks.
fn bounded_composite_id(kind: &str, parts: &[&str]) -> String {
    let legacy = composite_id(kind, parts);
    if p::check_id(&legacy, "observation.id").is_ok() {
        legacy
    } else {
        format!("{kind}-sha256:{}", s::sha256_bytes(legacy.as_bytes()))
    }
}

fn observation_id(invocation: &str, kind: &str, suffix: &str) -> String {
    bounded_composite_id("observation", &[invocation, kind, suffix])
}

fn terminal_id(id: &str) -> String {
    format!("terminal:{}", s::sha256_bytes(id.as_bytes()))
}

const RECONSIDERATION_INTERFACE: &str = "one-shot-reconsideration-v2";

const DUTIES: &str = include_str!("runtime/ordinary_duties.txt");

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error(transparent)]
    Protocol(#[from] p::ProtocolError),
    #[error(transparent)]
    Store(#[from] s::StoreError),
    #[error("terminal_persistence: {source}")]
    TerminalPersistence { #[source] source: Box<RuntimeError> },
    #[error(transparent)]
    Files(#[from] f::FilesError),
    #[error(transparent)]
    Work(#[from] w::WorkError),
    #[error(transparent)]
    Provider(#[from] provider::ProviderError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("invalid application input: {0}")]
    Invalid(String),
    #[error("not ready: {0}")]
    NotReady(String),
    #[error("lifetime step limit reached")]
    LifetimeStepLimit,
    #[error("held without substantive adoption: {0}")]
    Held(String),
    #[error("held without substantive adoption: {0}")]
    NativeWriteConflict(Box<NativeWriteConflict>),
    // The missing-record fact depends only on the admitted prompt and response.
    // Other closure failures can depend on private current state.
    #[error("held without substantive adoption: exact closure evidence was not supplied")]
    ClosureRecordNotSupplied,
    #[error("episode invocation {invocation_id} was retired; fresh admission refused, charges and holds preserved")]
    EpisodeLeaseRetired { invocation_id: String },
    #[error("ordinary selected context requires {required_bytes} bytes; mandatory context requires {mandatory_bytes} bytes")]
    SelectionOverflow {
        required_bytes: usize,
        mandatory_bytes: usize,
        limit_bytes: usize,
        growth_bytes: usize,
        fixed_contract_bytes: usize,
        selection_sha256: String,
    },
}

pub type Result<T> = std::result::Result<T, RuntimeError>;

fn invalid(s: impl Into<String>) -> RuntimeError {
    RuntimeError::Invalid(s.into())
}

fn held(s: impl Into<String>) -> RuntimeError {
    RuntimeError::Held(s.into())
}

fn require(ok: bool, message: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(held(message))
    }
}

fn digest<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    Ok(s::sha256_bytes(&serde_json::to_vec(value)?))
}

fn identity(value: &str) -> Result<()> {
    if value.is_empty()
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid(
            "identity must be nonempty and contain no whitespace or controls",
        ));
    }
    Ok(())
}

fn text(value: &str, _historical_maximum: usize) -> Result<()> {
    if value.trim().is_empty() {
        return Err(invalid("blank text"));
    }
    Ok(())
}

fn increment(n: u64) -> Result<u64> {
    n.checked_add(1).ok_or_else(|| invalid("counter overflow"))
}

fn archive_id(id: &str) -> String {
    format!("adoption:{}", s::sha256_bytes(id.as_bytes()))
}

/// Original storage-format limits. Runtime reopening accepts only these or a
/// retained, explicitly authorized capacity-extension chain rooted in them.
pub fn storage_limits() -> s::Limits {
    s::Limits {
        total: s::Resources {
            attempts: 512,
            input_bytes: 512 * 1024 * 1024,
            output_bytes: 1024 * 1024 * 1024,
            navigation_bytes: 8 * 1024 * 1024 * 1024,
            retained_bytes: 4 * 1024 * 1024 * 1024,
        },
        protected_closeout: s::Resources {
            attempts: 16,
            input_bytes: 16 * 1024 * 1024,
            output_bytes: 16 * 1024 * 1024,
            navigation_bytes: 64 * 1024 * 1024,
            retained_bytes: 64 * 1024 * 1024,
        },
        max_body_bytes: INPUT_LIMIT as u64,
        max_record_bytes: INPUT_LIMIT as u64 + 16 * 1024,
        max_read_bytes: 8 * 1024 * 1024,
        max_page_bytes: 32 * 1024 * 1024,
        max_page_items: 128,
        max_batch_items: 256,
        max_id_bytes: 256,
        max_identity_records: 100_000,
        max_history_events: 100_000,
        busy_timeout_ms: 5000,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub context_bytes: usize,
    pub response_bytes: usize,
    pub output_reserve_bytes: usize,
    pub transport_output_reserve_bytes: u64,
    pub max_work_attempts: u64,
    /// Declared at need intake; a suballowance of work attempts, never additional funding.
    #[serde(default)]
    pub max_repair_attempts: u64,
    pub navigation_per_call: f::NavigationLimits,
    pub navigation_per_work: f::NavigationLimits,
    pub corpus: f::CorpusLimits,
    pub policies: f::PolicySnapshot,
    pub local_recipients: BTreeSet<String>,
    /// Historical population declaration; never an identity or creation quota.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persona_capacity: Option<usize>,
    /// Historical metadata only; this flag no longer authorizes a live adapter.
    pub allow_nonconformant_research: bool,
    #[serde(default)]
    pub allow_direct_provider: bool,
    pub require_physical_hard_bound: bool,
    pub require_token_hard_bound: bool,
    pub require_dollar_hard_bound: bool,
}

impl Config {
    /// No access policy, persona grant, destination, model, or recipient is inferred.
    pub fn local(policies: f::PolicySnapshot) -> Self {
        Self {
            context_bytes: 192 * 1024,
            response_bytes: 32 * 1024,
            output_reserve_bytes: 32 * 1024,
            transport_output_reserve_bytes: 2 * 1024 * 1024,
            max_work_attempts: 32,
            max_repair_attempts: 0,
            navigation_per_call: f::NavigationLimits {
                calls: 8,
                scanned_bytes: 64 * 1024 * 1024,
                inspected_revisions: 16_384,
                matches: 256,
                result_bytes: 32 * 1024,
            },
            navigation_per_work: f::NavigationLimits {
                calls: 128,
                scanned_bytes: 1024 * 1024 * 1024,
                inspected_revisions: 262_144,
                matches: 4096,
                result_bytes: 512 * 1024,
            },
            corpus: f::CorpusLimits {
                max_revisions: 4096,
                max_file_bytes: 262_144,
                max_total_bytes: 8 * 1024 * 1024,
                max_record_bytes: 1024 * 1024,
                max_total_record_bytes: 16 * 1024 * 1024,
                max_policy_entries: 256,
                max_qualifications_per_revision: 64,
                max_selection_references: 256,
                max_closure_references: 512,
                max_closure_edges: 2048,
                max_closure_bytes: 4 * 1024 * 1024,
                max_pattern_bytes: 4096,
                max_regex_size_bytes: 1024 * 1024,
                json: f::JsonLimits {
                    max_source_bytes: 262_144,
                    max_depth: 64,
                    max_nodes: 65_536,
                    max_decoded_bytes: 524_288,
                },
            },
            policies,
            local_recipients: BTreeSet::new(),
            persona_capacity: None,
            allow_nonconformant_research: false,
            allow_direct_provider: false,
            require_physical_hard_bound: false,
            require_token_hard_bound: false,
            require_dollar_hard_bound: false,
        }
    }
    fn validate(&self) -> Result<()> {
        // Saved resource declarations are historical; only record consistency
        // is validated. No application context, response or population quota.
        f::Corpus::from_revisions(
            Vec::<f::FileRevision>::new(),
            self.policies.clone(),
            self.corpus.clone(),
        )?;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grants {
    pub fragments: bool,
    pub assets: bool,
    pub character: bool,
    pub work_commands: bool,
    pub write_policies: BTreeSet<String>,
    pub communicate_with: BTreeSet<String>,
}

impl Grants {
    fn current(state: &State) -> Self {
        Self {
            fragments: true,
            assets: true,
            character: true,
            work_commands: true,
            write_policies: state.config.policies.active_policies.iter().map(|p| p.id.clone()).collect(),
            communicate_with: state.personas.keys().cloned()
                .chain(state.config.local_recipients.iter().cloned()).collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seed {
    pub id: String,
    pub label: String,
    pub text: String,
    pub provenance: String,
    pub requested_model: String,
    pub requested_effort: String,
    pub model_confirmed: bool,
    pub destination: String,
    pub audience: BTreeSet<String>,
    pub grants: Grants,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Character {
    pub revision: String,
    pub ocean: BTreeMap<String, String>,
    pub vad: BTreeMap<String, String>,
    pub own_voice: Vec<p::ExactRef>,
    pub attribution: String,
    #[serde(default)]
    pub exposure: Option<Exposure>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonaImport {
    pub seed: Seed,
    pub ocean: BTreeMap<String, String>,
    pub vad: BTreeMap<String, String>,
    pub voice: f::FileRevision,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selected {
    pub reference: p::ExactRef,
    /// Inclusive deadline in this persona/work's admission sequence.
    pub last_admission: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionFit {
    /// The accepted selection, or its verified lifetime-expiry-only subset.
    /// Original measured bytes remain a fit witness, not a new size measurement.
    pub selection_sha256: String,
    pub growth_bytes: usize,
    /// Exact measured instruction/schema bytes at this successful fit. Legacy
    /// checkpoints have no measurement; absence is never interpreted as zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_contract_bytes: Option<usize>,
    pub ordinary_bytes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairTrigger {
    pub selection_sha256: String,
    pub accepted_growth_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_fixed_contract_bytes: Option<usize>,
    pub ordinary_required_bytes: usize,
    pub mandatory_bytes: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuthoredContinuation {
    pub invocation: String,
    pub value: p::Continuation,
    pub exposure: Exposure,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkJudgmentOrigin {
    pub invocation: String,
    pub admitted_work_version: w::Version,
    pub mandate_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_serial: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admitted_at_unix: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Focus {
    /// Advances only when this persona is admitted on this work. Required in
    /// retained state: a former global deadline must not acquire this meaning.
    pub work_admission_serial: u64,
    pub fragments: Option<Vec<Selected>>,
    pub assets: Option<Vec<Selected>>,
    /// Primary-selected immutable image captures, part of next_assets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) images: Vec<image_input::selection::Selected>,
    /// Explicit selected provider turn; only a reference and provenance live
    /// in ordinary state. The prior input/output bodies remain host-private.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) provider_context: Option<provider_continuation::Selected>,
    pub permit: bool,
    /// Private host authorization for one admission after an ended participation.
    /// Missing retained state grants nothing; never supplied as persona authorship.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) explicit_resume_permit: bool,
    /// Set only by adoption of an ordinary Immediate/Wait/ReconsiderAt disposition. Missing
    /// historical state grants nothing. Later character adoption retains this
    /// prior route to a fresh decision; restricted repair stops clear it.
    #[serde(default)]
    pub ordinary_continuation: bool,
    pub continuation: Option<p::Continuation>,
    /// Exact last primary-authored intention and its original information lineage.
    /// Legacy absence cannot establish a safely attributable continuation body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) authored_continuation: Option<AuthoredContinuation>,
    pub pending_observations: Vec<String>,
    /// Each actual provider rejection keeps its own pending delivery overrides
    /// and provenance. A later rejection cannot restore an earlier rejected body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) provider_context_recoveries: Vec<provider_context_recovery::Pending>,
    /// Feedback remains pending until a persona account or explicit requester replacement.
    /// Ordinary observation consumption cannot erase an unresolved direction.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) pending_requester_feedback: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) feedback_dispositions: Vec<requester_feedback::Receipt>,
    /// Explicit requester replacements, separate from persona-authored accounts.
    /// Original observations and dispositions remain immutable history.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) feedback_replacements: BTreeMap<String, requester_feedback::Replacement>,
    /// Recipient-authored peer feedback dispositions; pending bodies remain current.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) peer_feedback: Vec<peer_feedback::Receipt>,
    pub protected_maintenance: Vec<Value>,
    pub last_judgment: Option<p::WorkDisposition>,
    // Consume obsolete stored fields without keeping their content in State.
    // Immutable earlier snapshots and adopted decisions remain the evidence.
    #[serde(default, rename = "working_state", skip_serializing)]
    _retired_working_state: Option<serde::de::IgnoredAny>,
    #[serde(default, rename = "work_activity", skip_serializing)]
    _retired_work_activity: Option<serde::de::IgnoredAny>,
    /// Recorded with the accepted judgment, under its existing exposure. Older
    /// judgments retain unknown origin; current scope cannot supply their basis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) judgment_origin: Option<WorkJudgmentOrigin>,
    #[serde(default)]
    pub selection_fit: Option<SelectionFit>,
    #[serde(default)]
    pub repair_trigger: Option<RepairTrigger>,
    #[serde(default)]
    pub judgment_exposure: Option<Exposure>,
    #[serde(default)]
    pub maintenance_exposures: Vec<Exposure>,
    /// Immutable explicit primary-authored dispositions of protected maintenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maintenance_dispositions: Vec<maintenance::DispositionReceipt>,
    /// Host-only exact release identities proved supplied by an adopted response.
    /// Retains provenance, never readiness, authority, or artifact bodies.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "closure_readiness::deserialize_anchors"
    )]
    pub(crate) closure_anchors: Vec<closure_readiness::Anchor>,
    /// Host-retained cursors; never included in CONTROL or accepted from a caller.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) discovery_cursors: BTreeMap<String, discovery::Cursor>,
    /// Message-history handles only; no caller-supplied offsets or mailbox context.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) history_cursors: BTreeMap<String, history::Cursor>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Persona {
    pub seed: Seed,
    pub created_by: String,
    /// Accepted persona-authored starting material, distinct from operator seeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) birth: Option<launch::persona_birth::Origin>,
    /// Absent on legacy identities until protected controls are explicitly funded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) lifecycle: Option<lifecycle::Record>,
    pub character: Option<Character>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) character_development: Option<character_development::Record>,
    /// Latest primary-authored contextual state receipt. Older receipts remain
    /// immutable observations; absence establishes no measured affect state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transient_affect: Option<String>,
    pub owner_epoch: u64,
    pub admission_serial: u64,
    pub active_invocation: Option<String>,
    /// Historical inventory cursor. New admissions use primary-requested discovery
    /// and neither read nor advance this declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fragment_inventory_after: Option<String>,
    /// Explicit local failure retirement never grants a new persona admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) failed_attempt_hold: Option<failed_attempt::FailedAttemptHold>,
    pub focus: BTreeMap<String, Focus>,
}

/// Host attribution for one immutable exact revision. Import event indices refer
/// to the retained, append-only operator_events array. Persona metadata is staged
/// with the file and becomes durable only in the accepted invocation's decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RevisionOrigin {
    OperatorImport {
        operator: String,
        event_index: usize,
    },
    PersonaInvocation {
        persona: String,
        invocation_id: String,
        operation_id: String,
    },
    NativeFileEdit {
        persona: String,
        invocation_id: String,
        operation_id: String,
        /// Untouched bytes originate in this exact base. Authored replacements
        /// remain in the accepted invocation's original file_edit operation.
        base: f::Reference,
    },
    HostFileImport {
        persona: String,
        invocation_id: String,
        operation_id: String,
        host_path: String,
        bytes: u64,
        sha256: String,
    },
    HostCommandResult {
        actor: String,
        work: String,
        invocation_id: String,
        intent_id: String,
        terminal_evidence: Option<s::ObjectRef>,
    },
    HttpFetchResult {
        actor: String,
        work: String,
        invocation_id: String,
        intent_id: String,
        terminal_evidence: Option<s::ObjectRef>,
    },
    ComputationResult {
        actor: String,
        work: String,
        invocation_id: String,
        intent_id: String,
        terminal_evidence: Option<s::ObjectRef>,
    },
    LocalEvidence {
        operator: String,
        actor: String,
        work: String,
        intent_id: String,
        basis: s::ObjectRef,
        request: Box<s::ObjectRef>,
        evidence: Box<s::ObjectRef>,
        terminal_receipt: Box<s::Receipt>,
        serialization: String,
        bytes_sha256: String,
        file_revision: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedRevision {
    /// Compact retained bytes; the FileRevision API and identity stay expanded.
    /// Snapshots and corpus views share this immutable record, never a mutable head.
    #[serde(with = "state_storage::shared_file_revision")]
    pub record: std::sync::Arc<f::FileRevision>,
    pub lineage: Vec<f::Reference>,
    /// Tool inputs whose required accompaniment follows this result. Permission
    /// ancestry remains in lineage/exposure. Legacy absence keeps the old scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification_sources: Option<Vec<f::Reference>>,
    #[serde(default)]
    pub exposure: Option<Exposure>,
    /// Missing historical metadata does not invent an accepted invocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<RevisionOrigin>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub owner: String,
    pub protected: bool,
    pub retired: bool,
    pub head: String,
    pub imported_by: Option<String>,
    pub revisions: Vec<ManagedRevision>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub id: String,
    pub actor: String,
    pub work: String,
    pub invocation: Option<String>,
    pub kind: String,
    pub at_unix: i64,
    pub payload: Value,
    pub sources: Vec<f::Reference>,
    /// Exact operative tool inputs, separate from transitive source permissions.
    /// Only trusted tool settlement sets this; legacy absence remains conservative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification_sources: Option<Vec<f::Reference>>,
    #[serde(default)]
    pub exposure: Option<Exposure>,
    #[serde(default)]
    pub qualified_roots: Vec<f::Reference>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub id: String,
    /// Native immutable-record encoding. Absence retains the earlier tuple
    /// identity; new complete records bind their typed citation attachments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_format: Option<String>,
    pub sender: String,
    pub recipient: String,
    pub work: String,
    /// A shared thread may belong to another work. `work` remains the actual
    /// authoring context; this field controls notification and wait routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_work: Option<String>,
    pub invocation: String,
    pub subject: String,
    pub text: String,
    /// Exact references explicitly chosen through this admission's handle table.
    /// These are citations, not supplied bodies or verified factual support.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_references: Vec<p::ExactRef>,
    /// Exact admitted history citations; bodies and captured pixels remain
    /// separate choices for the recipient's later context.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history_references: Vec<p::HistoryRecordReference>,
    pub lineage: Vec<f::Reference>,
    pub local_deposit_only: bool,
    #[serde(default)]
    pub exposure: Option<Exposure>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NeedOrigin {
    Human,
    /// A host-written availability notice bound to an operator-enabled opportunity,
    /// not a quoted human task request or a persona-authored purpose.
    OptionalOpportunity {
        opportunity: w::ExactRef,
        episode: String,
    },
    /// Host intake resolves an adopted reply or Communicate operation.
    /// Delegated intake separately proves an adopted closed ProposeNeed operation.
    PersonaResponse {
        invocation_id: String,
        operation_id: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeSpec {
    pub description: String,
    pub criterion: String,
    pub required_reviews: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleSpec {
    pub terms: String,
    pub funding: String,
    pub policy: String,
    pub independence: w::Independence,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invitation {
    pub id: String,
    pub to: String,
    pub terms: w::CommitmentTerms,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeedInput {
    pub id: String,
    pub origin: NeedOrigin,
    pub request: String,
    pub boundaries: String,
    pub authorization: String,
    pub assumptions: String,
    pub terms: String,
    pub policy_id: String,
    pub outcomes: BTreeMap<String, OutcomeSpec>,
    pub review_roles: BTreeMap<String, RoleSpec>,
    pub decision_rule: w::DecisionRule,
    pub delivery_to: BTreeSet<String>,
    pub stakeholders: BTreeSet<String>,
    pub invitations: Vec<Invitation>,
}

/// Projection only: use after successful intake. This does not validate a need,
/// waive required reviews, or establish readiness when the result is null.
pub fn formal_review_readiness_for_need(input: &NeedInput) -> Value {
    formal_review_readiness(input.outcomes.iter().flat_map(|(outcome, spec)| {
        spec.required_reviews.iter().filter_map(move |role| {
            input
                .review_roles
                .get(role)
                .map(|review| (outcome.as_str(), role.as_str(), review.independence))
        })
    }))
}

fn formal_review_readiness_for_mandate(mandate: &w::Mandate) -> Value {
    formal_review_readiness(mandate.outcomes.iter().flat_map(|(outcome, spec)| {
        spec.required_reviews.iter().filter_map(move |role| {
            mandate
                .review_roles
                .get(role)
                .map(|review| (outcome.0.as_str(), role.0.as_str(), review.independence))
        })
    }))
}

fn formal_review_readiness<'a>(
    requirements: impl Iterator<Item = (&'a str, &'a str, w::Independence)>,
) -> Value {
    let mut outcomes = BTreeMap::<&str, BTreeMap<&str, w::Independence>>::new();
    for (outcome, role, independence) in requirements {
        if independence != w::Independence::NotRequired {
            outcomes
                .entry(outcome)
                .or_default()
                .insert(role, independence);
        }
    }
    if outcomes.is_empty() {
        return Value::Null;
    }
    json!({
        "scope":"ordinary_runtime_assess_independence_only",
        "unsupported_required_reviews":outcomes,
        "reason":"Ordinary Runtime Assess supplies no verified separation attestation. SelfAssessment and Unknown cannot satisfy these mandated independence policies.",
        "consequence":"Ordinary Runtime Assess cannot discharge these required reviews. The mandate remains unchanged; a recorded assessment is not necessarily qualified.",
        "optional_critique":"Permitted attributed critique may still use assets, messages or replies. It does not satisfy these formal independent review requirements.",
        "limits":"Only affected required-review bindings are listed. This projection validates no artifact, evidence, acceptance, review, completion or authority; absence is not readiness. This is a capability limitation, not a list of unmet reviews; existing qualified reviews and other authorized attestation paths are not assessed."
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkMeta {
    pub original: NeedInput,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) amendments: Vec<launch::task_amendment::Record>,
    pub intake_operator: String,
    pub attempts_left: u64,
    pub navigation_left: f::NavigationLimits,
    /// Missing historical fields mean disabled, never a newly granted allowance.
    #[serde(default)]
    pub repair_attempts_left: u64,
    /// A separately authorized lifetime repair suballowance for this work.
    /// None retains the intake configuration and enables no foreground fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_attempts_declared: Option<u64>,
    pub artifact_sources: BTreeMap<String, p::ExactRef>,
    pub human_evidence: BTreeMap<String, Value>,
    /// Attributed primary judgments of actually supplied exact artifact bodies.
    /// These are neither operator testimony nor independently verified facts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_evidence: BTreeMap<String, Value>,
    /// Immutable provenance for exact completion authorship, captured only by
    /// its adopting response. Later work lineage never backfills legacy records.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub completion_exposures: BTreeMap<String, Exposure>,
    /// Immutable exact arrangement event origins, captured only at adoption.
    /// Missing historical entries grant no lineage or later backfill.
    #[serde(default, skip_serializing_if = "arrangements::Origins::is_empty")]
    pub(crate) arrangement_origins: arrangements::Origins,
    #[serde(default)]
    pub local_dependencies: BTreeMap<String, LocalDependency>,
    /// Persona-authored, bounded local waits; historical absence grants no watch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub message_waits: BTreeMap<String, MessageWait>,
    /// Shared clarification survives consumption of its one-time notifications.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) questions: BTreeMap<String, questions::Question>,
    #[serde(default)]
    pub exposure: Option<Exposure>,
    #[serde(default)]
    pub authored_origin: Option<Value>,
}

impl WorkMeta {
    pub(crate) fn declared_repair_attempts(&self, config: &Config) -> u64 {
        self.repair_attempts_declared.unwrap_or(config.max_repair_attempts)
    }
}

#[derive(Clone, Debug)]
pub struct State {
    pub format: u32,
    pub config: Config,
    pub personas: BTreeMap<String, Persona>,
    pub sources: RetainedRecords<Source>,
    pub(crate) work_guides: Option<work_guides::Catalog>,
    pub accepted_bindings: Vec<f::AcceptedBinding>,
    /// Immutable warning authorship and append-only resolution history. The
    /// active files binding snapshot is a separately enforced projection.
    pub semantic_warnings: BTreeMap<String, warnings::SemanticWarning>,
    pub board: w::WorkBoard,
    pub work_meta: BTreeMap<String, WorkMeta>,
    pub observations: RetainedRecords<Observation>,
    /// Immutable bytes captured by the corresponding native image observation.
    /// Permission and provenance remain on that observation, not on a host path.
    pub(crate) image_captures: BTreeMap<String, std::sync::Arc<image_input::Capture>>,
    pub messages: RetainedRecords<Message>,
    pub local_deliveries: BTreeMap<String, Value>,
    pub interpretations: BTreeMap<String, Value>,
    /// Absent legacy bridge state grants no registration or ingestion authority.
    pub local_evidence: LocalEvidenceBridge,
    /// Missing state binds no work to an intake episode. Native foreground runs
    /// select a source automatically; charges survive unsuccessful responses.
    pub(crate) intake_episodes: BTreeMap<String, need_proposals::IntakeEpisode>,
    /// Current sources are separate from the episodes retaining work ancestry.
    /// An absent entry uses the work's sole retained episode.
    pub(crate) intake_episode_selections: BTreeMap<String, String>,
    pub computation_grants: BTreeMap<String, tools::Grant>,
    pub computation_jobs: BTreeMap<String, tools::JobMarker>,
    pub http_fetch_grants: BTreeMap<String, http_tools::Grant>,
    pub http_fetch_jobs: BTreeMap<String, http_tools::JobMarker>,
    pub host_command_jobs: BTreeMap<String, tools::JobMarker>,
    pub(crate) optional_activities: BTreeMap<String, optional_activity::Opportunity>,
    pub(crate) persona_creations: BTreeMap<String, launch::persona_birth::Pending>,
    pub operator_events: Vec<Value>,
}

/// Host-retained restrictions on exact supplied material. This manifest is not
/// an inventory to be exposed to the persona and is not an authorization token.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedPolicyValue {
    pub source: String,
    pub revision: String,
    pub policy: f::Policy,
}

/// Sharing preserves the complete record and does not imply current permission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ScopedPolicy(std::sync::Arc<ScopedPolicyValue>);

static SCOPED_POLICIES: std::sync::OnceLock<std::sync::Mutex<crate::shared_values::Pool<ScopedPolicyValue>>>
    = std::sync::OnceLock::new();

const SHARED_SCOPED_POLICY: &str = "ai-personas::complete_scoped_policy";

impl ScopedPolicy {
    pub fn new(value: ScopedPolicyValue) -> Self {
        Self(crate::shared_values::intern(&SCOPED_POLICIES, value))
    }
}

impl<'de> Deserialize<'de> for ScopedPolicy {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        crate::shared_values::deserialize(&SCOPED_POLICIES, SHARED_SCOPED_POLICY, deserializer).map(Self)
    }
}

impl std::ops::Deref for ScopedPolicy {
    type Target = ScopedPolicyValue;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ScopedPolicy {
    fn deref_mut(&mut self) -> &mut Self::Target {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

// Failure diagnostics are derived output too. Keep their complete private
// provenance independently of candidate State so rollback cannot erase it.
#[derive(Clone)]
struct PlanningExposure {
    // The complete original request is already durably retained. Refer to its
    // exact bytes instead of copying that potentially large manifest into the
    // failure record. Retain every newly consulted source and policy once.
    admitted: Option<Exposure>,
    exposure: Option<Exposure>,
}

impl PlanningExposure {
    fn new(exposure: Option<&Exposure>) -> Self {
        Self {
            admitted: exposure.cloned(),
            exposure: exposure.map(|_| Exposure::default()),
        }
    }
    fn include(&mut self, exposure: &Exposure) {
        let Some(retained) = self.exposure.as_mut() else {
            return;
        };
        // Keep each distinct component once. Overlapping consulted views do not
        // duplicate the retained union or serialize it before persistence.
        for source in &exposure.sources {
            if !self.admitted.as_ref().is_some_and(|base| base.sources.contains(source))
                && !retained.sources.contains(source) {
                retained.sources.push(source.clone());
            }
        }
        for policy in &exposure.policies {
            if !self.admitted.as_ref().is_some_and(|base| base.policies.contains(policy))
                && !retained.policies.contains(policy) {
                retained.policies.push(policy.clone());
            }
        }
    }
    fn unknown(&mut self) {
        self.exposure = None;
    }
    fn context(
        &self,
        terminal_sha256: &str,
        invocation: &s::InvocationRecord,
        prepared: &Prepared,
        diagnostic: Option<ContextFitFailure>,
    ) -> Value {
        let Some(additional_exposure) = &self.exposure else {
            return json!({"kind":"unknown"});
        };
        if self.admitted.is_none() || self.admitted != prepared.exposure {
            return json!({"kind":"unknown"});
        }
        let Some(request_sha256) = invocation.request.as_ref().and_then(|request| digest(request).ok()) else {
            return json!({"kind":"unknown"});
        };
        json!({"kind":"known_admitted_v1", "terminal_sha256":terminal_sha256,
            "request_sha256":request_sha256,"additional_exposure":additional_exposure,
            "diagnostic":diagnostic})
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleRoots {
    pub mandatory: Vec<f::Reference>,
    pub fragments: Vec<f::Reference>,
    pub assets: Vec<f::Reference>,
    pub observations: Vec<Vec<f::Reference>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Synthetic,
    Strict,
    /// Retained only to decode historical requests and terminal receipts.
    NonconformantResearch,
    Direct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Ordinary,
    /// Historical admission/receipt decoding only. Fresh calls use Ordinary.
    SelectionRepair,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareRequest {
    pub id: String,
    pub persona: String,
    pub work: String,
    pub profile: Profile,
    pub mode: Mode,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prepared {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub computation_interfaces: Vec<ComputationInterface>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub http_fetch_interfaces: Vec<HttpFetchInterface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_command_interface: Option<HostCommandInterface>,
    pub request: PrepareRequest,
    /// Actual saved-launch debit at this admission, absent for an unbound
    /// Runtime request. Historical inputs do not acquire current accounting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_step_allowance: Option<LaunchStepAllowance>,
    pub epoch: u64,
    /// Host-sealed dependencies; absence retains the historical global fence.
    /// The response still echoes epoch exactly and cannot supply this scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_scope: Option<decision_scope::Snapshot>,
    /// Exact control-history boundary of this admission, before dispatch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) runtime_control_event_cursor: Option<usize>,
    pub owner_epoch: u64,
    pub work_version: w::Version,
    pub character_revision: Option<String>,
    /// Host-sealed explicit resume awaiting an accepted ordinary decision. An
    /// ordinary character change carries it to the required fresh decision;
    /// absence cannot reconstruct permission from a historical resume event.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explicit_resume_at_admission: bool,
    pub admission_serial: u64,
    /// This work's sealed admission sequence, used for optional context expiry.
    pub work_admission_serial: u64,
    pub at_unix: i64,
    pub destination: String,
    pub audience: BTreeSet<String>,
    pub requested_model: String,
    pub requested_effort: String,
    pub prompt: String,
    pub prompt_sha256: String,
    /// Host-rendered instruction/schema prefix, sent as a separate message.
    /// Full text remains sealed by prompt_sha256; absence keeps one message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reusable_prefix_bytes: Option<usize>,
    /// Complete provider history explicitly selected for this exact admission.
    /// Never render these opaque bodies into CONTROL or ordinary receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_history: Option<provider::InputHistory>,
    /// Ordered image content parts, sealed separately from the text prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<provider::ImageInput>,
    /// Present only when qualified text is shared within this exact prompt.
    /// Older readers must refuse the unfamiliar admitted format, not silently
    /// reinterpret a text reference as missing body evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_encoding: Option<String>,
    pub output_schema: Value,
    /// Sealed admission capability; legacy absence never offers the new timed route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconsideration_interface: Option<String>,
    /// A legacy admission never gains access to retained-record operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_records_interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_interface: Option<WorkInterface>,
    /// Admission-bound shortcuts for exact file references actually offered in
    /// CONTROL. Legacy absence cannot resolve a handle from another input.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input_file_choices: BTreeMap<String, p::ExactRef>,
    /// Exact history references already named in this admission's metadata.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input_history_choices: BTreeMap<String, p::HistoryRecordReference>,
    /// Separate sealed capability. Legacy absence grants no ProposeNeed right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub need_interface: Option<NeedInterface>,
    /// Present even when this episode admission offers no proposal operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intake_episode: Option<p::need::GrantReference>,
    pub assembled_bytes_with_reserve: usize,
    pub sources: Vec<f::Reference>,
    pub supplied_observations: Vec<String>,
    /// Host-sealed inbox boundary for reconciling peer messages deferred during
    /// this decision with a newly authored message wait. This is not body supply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pending_observations_at_admission: Option<BTreeSet<String>>,
    pub navigation: f::NavigationLimits,
    #[serde(default)]
    pub repair_read_references: Vec<f::Reference>,
    pub provider_preparation: Option<Value>,
    /// Requires a durable one-shot planning claim. Legacy absence cannot prove
    /// that an unadopted response's planning envelope remains unused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub planning_once: bool,
    /// Exact complete-body bound prepaid at admission. Legacy absence grants
    /// no larger slot and does not establish that any body was retained.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_response_bytes: Option<usize>,
    #[serde(default)]
    pub exposure: Option<Exposure>,
    #[serde(default)]
    pub bundle_roots: Option<BundleRoots>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdoptionStatus {
    Adopted,
    CharacterOnly,
    Held,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptionReport {
    pub status: AdoptionStatus,
    pub invocation_id: String,
    pub accepted_epoch: Option<u64>,
    pub applied: Vec<String>,
    pub fenced: Vec<String>,
    pub reason: Option<String>,
    pub synthetic: bool,
    pub usage_is_unknown: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptedResponse {
    pub actor: String,
    pub work: String,
    pub response_hash: String,
    pub response: p::Decision,
    pub report: AdoptionReport,
    pub provider_observation: Option<Value>,
    #[serde(default)]
    pub authored_json: Option<String>,
    #[serde(default)]
    pub exposure: Option<Exposure>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactKey {
    #[schemars(length(min = 1))]
    pub id: String,
    #[schemars(range(min = 1))]
    pub revision: u64,
    #[schemars(length(equal = 64), regex(pattern = "^[0-9a-f]{64}$"))]
    pub digest: String,
}

impl ArtifactKey {
    fn native(&self) -> Result<w::ArtifactRef> {
        p::check_id(&self.id, "artifact.id")?;
        let bytes = hex::decode(&self.digest).map_err(|_| invalid("artifact digest"))?;
        let digest: [u8; 32] = bytes
            .try_into()
            .map_err(|_| invalid("artifact digest length"))?;
        require(
            self.revision > 0 && hex::encode(digest) == self.digest,
            "artifact identity",
        )?;
        Ok(w::ArtifactRef {
            id: w::ArtifactId(self.id.clone()),
            revision: self.revision,
            digest,
        })
    }
    fn from_native(a: &w::ArtifactRef) -> Self {
        Self {
            id: a.id.0.clone(),
            revision: a.revision,
            digest: hex::encode(a.digest),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Commitment {
    pub mandate_revision: u64,
    pub exact_terms: String,
    pub outcomes: BTreeSet<String>,
    pub review_roles: BTreeSet<String>,
}

impl Commitment {
    fn native(&self) -> w::CommitmentTerms {
        w::CommitmentTerms {
            mandate_revision: self.mandate_revision,
            exact_terms: self.exact_terms.clone(),
            outcomes: self.outcomes.iter().cloned().map(w::OutcomeId).collect(),
            review_roles: self.review_roles.iter().cloned().map(w::RoleId).collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimInput {
    pub met: bool,
    pub explanation: String,
    /// Exact formal work EvidenceRecord.id values, not observation/message or outer operation IDs.
    /// met=false allows []; all IDs must resolve. met=true needs nonempty available
    /// records bound to the exact artifact and criterion.
    pub evidence: BTreeSet<String>,
}

/// The one exposed local capability. It cannot choose actor, work, authority,
/// model, observation provenance, separation attestation, or execution context.
/// Only the variants below belong in work_command.inputs. Read, search and
/// communicate are top-level operations from APPLICATION_DECISION_SCHEMA;
/// never wrap them in work_command.inputs.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorkAction {
    /// Publish a shared question in your current work without accepting responsibility.
    /// You retain authorship and assess later replies.
    /// Address any known persona or local inbox, including a requester on another
    /// work. Asking creates no participation, blocking dependency or wake.
    /// State why it matters, affected claims, needed evidence and any conditional
    /// interpretation; human_input_required explains an actual human-only need.
    AskQuestion(QuestionInput),
    /// Request one question's complete current thread in the next input.
    /// Copy these fields from a shared_questions metadata item's read_command.
    /// This selects context only; it does not answer, conclude, join or resume work.
    ReadQuestion {
        question_work: String,
        question: String,
    },
    /// Reply to an exact question actually supplied in CONTROL.shared_questions.
    /// Copy question_work to answer a thread from your current work without joining it.
    /// Include your attributed basis. A peer cannot provide human consent or
    /// confirm a private preference by inference. Later replies remain reviewable
    /// even after an earlier conclusion; they do not automatically settle anything.
    AnswerQuestion(QuestionReplyInput),
    /// The original owner records a separate conclusion and an explicit used,
    /// declined or unresolved account for every current reply. Copy review_revision
    /// from a complete supplied CONTROL.shared_questions item. question_work
    /// identifies its original thread even when you now work elsewhere. Original
    /// question and reply bodies remain attributed separately.
    /// This changes no mandate, dependency, authority, consent or verified fact.
    ConcludeQuestion(QuestionConclusionInput),
    /// Explicitly account for one pending requester feedback item whose complete
    /// body was supplied in this admission's actual_observations. Copy its exact
    /// observation ID from CONTROL.requester_feedback.pending. Use handled only
    /// when you have addressed the direction; use declined with an explanation
    /// when you will not do so. Unresolved requester feedback stays pending
    /// automatically across reads/waits: omit this action until resolved.
    /// Unlike AccountPeerFeedback, this action does not accept pending.
    /// This records your account, not requester acceptance, compliance or success.
    /// A pending record alone does not block closure or retirement. Actual
    /// accepted outcomes, delivery and unresolved execution remain separate.
    ResolveRequesterFeedback {
        /// Copy CONTROL.requester_feedback.pending[].observation exactly,
        /// including its full prefix. The requester input label in
        /// actual_observations[].payload.id is NOT an observation reference.
        observation: String,
        disposition: RequesterFeedbackDisposition,
        reason: String,
    },
    /// Optionally account for consequential feedback from another persona.
    /// Copy the exact ID of a received_local_persona_message in actual_observations;
    /// its complete permitted body must be supplied now, not just in nested history.
    /// Choose pending when further work is needed: the full message and your reason
    /// remain current across reads, waits and stops until handled or declined.
    /// Leave pending feedback unchanged without repeating this operation. Handled
    /// and declined may also account directly for a newly received message.
    /// Ordinary conversation needs no feedback record. This records your judgment,
    /// not a sender commitment, mandate change, agreement, acceptance or compliance.
    /// Use a separate communicate operation for an actual reply.
    /// It creates no wake or funding. Message bodies and dispositions are retained
    /// without an application count or byte quota.
    /// Pending records alone do not block closure or retirement. Final
    /// dispositions cannot be reopened.
    AccountPeerFeedback {
        /// Exact top-level id of a supplied local peer or child-work message.
        /// Pending items also expose it as CONTROL.peer_feedback.pending[].observation.
        observation: String,
        disposition: PeerFeedbackDisposition,
        reason: String,
    },
    /// Register one future local message from a named existing persona, or
    /// new feedback/question-answer input from this work's local requester.
    /// A Decision may register multiple waits. Choose continuation.kind=wait,
    /// include every new inputs.id in dependency_ids, and supply a future
    /// deadline_unix. Other listed IDs must be current permitted dependencies.
    /// Any one arrival permits a fresh decision; it does not establish all replies.
    /// Registration with an immediate, stop, pause or reconsider_at
    /// continuation is invalid; register only when choosing to wait now.
    /// A child reply can satisfy its requester's wait in the immediate parent
    /// work, even when its sender is not a parent participant. An ordinary peer
    /// message arriving during this decision can satisfy the accepted wait;
    /// messages already queued at admission cannot. No sender duty or Stop/Pause
    /// wake is created. Requester input is
    /// locally attributed, not independently authenticated or implied consent.
    RegisterMessageWait {
        id: String,
        from: String,
    },
    Invite {
        offer: String,
        to: String,
        terms: Commitment,
    },
    Handoff {
        offer: String,
        to: String,
    },
    /// Propose exact voluntary duty/authority changes within the current mandate.
    /// consent_own explicitly controls the author's own consent; wakes no peer.
    /// decision_rule chooses who may decide; it does not assign outcome ownership.
    /// Assigning an outcome also requires the affected persona's changed commitment
    /// in terms.changes, with that outcome ID in terms.outcomes, and exact consent.
    ProposeArrangement {
        #[schemars(length(min = 1))]
        id: String,
        terms: ArrangementTermsInput,
        /// true explicitly consents as the proposer; false only records terms.
        consent_own: bool,
    },
    /// Consent only for yourself to the exact proposal supplied in this CONTROL.
    /// An omitted or same-response proposal cannot satisfy actual supply.
    /// Use kind=accept_arrangement with proposal and exact. A pending arrangement
    /// proposal is not an invitation offer; accept_arranged_offer is different.
    AcceptArrangement {
        #[schemars(length(min = 1))]
        proposal: String,
        exact: WorkExactRef,
    },
    /// Decline only for yourself, with the exact currently supplied proposal.
    DeclineArrangement {
        #[schemars(length(min = 1))]
        proposal: String,
        exact: WorkExactRef,
        #[schemars(length(min = 1))]
        reason: String,
    },
    /// Register a complete saved asset as an artifact candidate. For a new
    /// artifact identity, use base:null. Only the existing artifact's owner may
    /// revise that identity, using its exact current base. A peer's registered
    /// artifact is already a candidate: use its exact artifact reference in
    /// assessment or shared selection without re-registering it. Registration
    /// does not establish result ownership, evidence, release or delivery.
    PutArtifact {
        artifact: String,
        base: Option<ArtifactKey>,
        subject: p::ExactRef,
    },
    /// Voluntarily accept an exact supplied offer under the supplied current arrangement.
    /// Existing Responsibility acceptance does not imply assent to a later arrangement.
    /// This requires offer, terms_revision and arrangement. For consent to a
    /// pending arrangement proposal, use accept_arrangement with proposal and exact.
    AcceptArrangedOffer {
        #[schemars(length(min = 1))]
        offer: String,
        #[schemars(length(equal = 64), regex(pattern = "^[0-9a-f]{64}$"))]
        terms_revision: String,
        arrangement: WorkExactRef,
    },
    /// Retain an attributed model judgment of a current artifact whose exact
    /// text or byte-metadata view was supplied to this invocation. The receipt
    /// distinguishes full-body supply from metadata. Neither establishes
    /// measurement, substantive inspection or independent assurance.
    /// Judge the cited artifact against the actual outcome criterion. Its exact
    /// supplied view and current qualifications are required; every peer candidate and the entire work history
    /// are not implicit prerequisites. Additional reviews or comparisons remain
    /// required only where the criterion or current mandate actually requires them.
    /// A later Judge command in this same Decision may cite this evidence's inner
    /// id. That local judgment needs no extra read or admission. CloseGoal still
    /// needs release and delivery receipts supplied in a fresh admission.
    RecordModelEvidence {
        /// A new evidence identifier, not the judgment text.
        #[schemars(length(min = 1))]
        id: String,
        artifact: ArtifactKey,
        /// Copy an exact outcome ID from the keys of CONTROL.mandate.outcomes.
        /// Do not put a description, criterion text, or judgment in this field.
        /// Put the reasoned judgment in explanation instead.
        #[schemars(length(min = 1), regex(pattern = "^\\S+$"))]
        outcome: String,
        explanation: String,
        limitations: Vec<String>,
    },
    Assess {
        id: String,
        artifact: ArtifactKey,
        /// Copy an exact outcome ID from the keys of CONTROL.mandate.outcomes.
        #[schemars(length(min = 1), regex(pattern = "^\\S+$"))]
        outcome: String,
        role: String,
        /// Exact formal work EvidenceRecord.id values, not observation/message or outer operation IDs.
        /// Nonempty available records bound to the exact artifact and criterion
        /// are required even when passes=false.
        evidence: BTreeSet<String>,
        passes: bool,
        explanation: String,
        limitations: Vec<String>,
    },
    /// Judge the exact candidate using available formal evidence, including an
    /// earlier RecordModelEvidence command in this same Decision. Evidence IDs
    /// refer to that command's inputs.id, not its outer operation id.
    /// This creates a persistent judgment and supersedes your earlier judgment
    /// of this exact candidate, even if you reach the same conclusion. It can
    /// invalidate an existing shared decision and release supported by that
    /// earlier judgment. Assessing fulfillment before CloseGoal does not require
    /// another Judge command; explain that assessment in Decision.work instead.
    /// If you intentionally replace a supporting judgment, the affected shared
    /// decision/release must be renewed and fresh delivery receipts supplied
    /// before closure of the new release.
    Judge {
        id: String,
        artifacts: BTreeMap<String, ArtifactKey>,
        sufficient: bool,
        claims: BTreeMap<String, ClaimInput>,
        explanation: String,
    },
    /// Select a sufficient candidate under the current decision rule. Each required
    /// outcome must also have one accepted owner; a designated decider alone does
    /// not satisfy ownership. The adopted rule must be supported by current formal
    /// Judge records for this exact candidate, arrangement and accepted commitments,
    /// with evidence-backed claims for every required outcome. Decision.work,
    /// messages and accepted ownership do not create those judgment records.
    /// An earlier Judge command in this same Decision may supply a supporting
    /// judgment. Actual mandate review requirements still apply.
    DecideShared {
        id: String,
        artifacts: BTreeMap<String, ArtifactKey>,
    },
    Release {
        id: String,
        shared: String,
    },
    DeliverRelease {
        release: String,
        recipients: BTreeSet<String>,
    },
    /// Propose closure only when this admitted request's
    /// CONTROL.closure_readiness.records already supplies the matching release
    /// and required exact receipts. An absent key or missing record cannot
    /// satisfy this gate. Newly created release/delivery receipts require
    /// acceptance and supply in a fresh admission; earlier commands in this
    /// same Decision cannot supply them. Fulfillment remains a persona judgment,
    /// and all current authorization and closure checks still apply.
    /// Explain your current fulfillment assessment in Decision.work. A new
    /// persisted Judge command is not a prerequisite and can supersede a vote
    /// supporting this release, making its old shared decision stale even when
    /// the new judgment reaches the same conclusion.
    /// completion-record-v1: record this release as completed without ending
    /// work or peers; the independently authored continuation still governs.
    /// After adoption, CONTROL.recorded_completion identifies the accepted
    /// CloseGoal by release and by.invocation. This record can coexist with an
    /// Open CONTROL.work_phase. Its historical_only flag scopes the claim to
    /// that release; it does not mean the command was unaccepted. Current
    /// support and continuation remain separate.
    CloseGoal {
        release: String,
    },
}

pub struct Runtime {
    store: s::Store,
    root: PathBuf,
    synthetic_owner: Option<(String, s::ExecutionOwner)>,
    host_command_background: Option<host_tools::Background>,
    decoded_state: Option<DecodedState>,
    retained_records: state_storage::RecordCache,
}

/// One successfully decoded current record. Reuse requires a fresh Store read
/// of identical complete bytes; revision or configuration matches alone do not suffice.
struct DecodedState {
    read: s::ObjectReadIdentity,
    object: std::sync::Arc<s::StoredObject>,
    state: State,
}

/// Reuse only complete, byte-verified retained records between operator reads.
/// Each new head still decodes its changing fields and validates current state.
#[derive(Default)]
pub(crate) struct InspectionStateDecoder {
    records: state_storage::RecordCache,
}

impl InspectionStateDecoder {
    pub(crate) fn decode(&mut self, object: &s::StoredObject) -> Result<State> {
        Self::decode_with_records(object, &mut self.records)
    }

    fn decode_with_records(
        object: &s::StoredObject,
        records: &mut state_storage::RecordCache,
    ) -> Result<State> {
        let state = state_storage::decode_cached(&object.body, records)?;
        need_proposals::validate_state(&state)?;
        state.config.validate()?;
        require(state.format == 1, "unsupported runtime state version")?;
        Ok(state)
    }
}

// Shared constructor; bootstrap inserts the same ordinary creation seeds before
// the initial state, control plan and launch metadata commit atomically.
fn initial_state(config: Config, operator: &str) -> State {
    State {
        format: 1,
        config,
        personas: BTreeMap::new(),
        sources: RetainedRecords::new(),
        work_guides: None,
        accepted_bindings: Vec::new(),
        semantic_warnings: BTreeMap::new(),
        board: w::WorkBoard::default(),
        work_meta: BTreeMap::new(),
        observations: RetainedRecords::new(),
        image_captures: BTreeMap::new(),
        messages: RetainedRecords::new(),
        local_deliveries: BTreeMap::new(),
        interpretations: BTreeMap::new(),
        local_evidence: LocalEvidenceBridge::default(),
        intake_episodes: BTreeMap::new(),
        intake_episode_selections: BTreeMap::new(),
        computation_grants: BTreeMap::new(),
        computation_jobs: BTreeMap::new(),
        http_fetch_grants: BTreeMap::new(),
        http_fetch_jobs: BTreeMap::new(),
        host_command_jobs: BTreeMap::new(),
        optional_activities: BTreeMap::new(),
        persona_creations: BTreeMap::new(),
        operator_events: vec![json!({"kind":"initialization","operator":operator})],
    }
}

impl Runtime {
    pub fn create(root: &Path, config: Config, operator: &str) -> Result<Self> {
        identity(operator)?;
        config.validate()?;
        let root = canonical_state_root(root, true)?;
        let mut store = s::Store::open(&root.join("state.sqlite3"), storage_limits())?;
        if store.read(STATE_ID)?.is_some() {
            return Err(invalid("state already initialized"));
        }
        let body = state_storage::to_value(&initial_state(config, operator))?;
        store.trusted_host().initialize_runtime_state(
            s::StoredObject {
                id: STATE_ID.into(),
                revision: 1,
                kind: "runtime-state".into(),
                body,
            },
            operator,
        )?;
        Ok(Self {
            store,
            root,
            synthetic_owner: None,
            host_command_background: None,
            decoded_state: None,
            retained_records: state_storage::RecordCache::default(),
        })
    }
    pub fn open(root: &Path) -> Result<Self> {
        Self::open_in_class(root, s::BudgetClass::Ordinary)
    }
    /// Existing-root inspection connection only. No recovery or state export.
    pub(crate) fn inspection_store(root: &Path) -> Result<s::Store> {
        let root = canonical_state_root(root, false)?;
        require(root.join("state.sqlite3").is_file(), "state database is missing")?;
        Ok(s::Store::open_runtime(&root.join("state.sqlite3"), storage_limits(), false)?)
    }
    pub(crate) fn decode_inspection_state(object: &s::StoredObject) -> Result<State> {
        InspectionStateDecoder::default().decode(object)
    }
    /// Private launcher connection path. Existing protected state only; unlike
    /// ordinary open, neither this open nor its validation recovers an owner.
    /// Reads still spend the existing Ordinary Store navigation allowance.
    pub(crate) fn open_for_launch_inspection(root: &Path) -> Result<Self> {
        Ok(Self::open_for_launch_snapshot(root)?.0)
    }
    /// Return the state already read for connection validation. Read-only
    /// projections may reuse it within this one view, checking the returned
    /// epoch before disclosure. Mutations still load their own current state.
    pub(crate) fn open_for_launch_snapshot(
        root: &Path,
    ) -> Result<(Self, std::sync::Arc<s::StoredObject>, State, u64)> {
        let root = canonical_state_root(root, false)?;
        require(
            root.join("state.sqlite3").is_file(),
            "state database is missing",
        )?;
        let mut app = Self {
            store: s::Store::open_runtime(&root.join("state.sqlite3"), storage_limits(), false)?,
            root,
            synthetic_owner: None,
            host_command_background: None,
            decoded_state: None,
            retained_records: state_storage::RecordCache::default(),
        };
        let epoch = app.store.epoch()?;
        let (head, state) = app.load()?;
        state.config.validate()?;
        require(state.format == 1, "unsupported runtime state version")?;
        Ok((app, head, state, epoch))
    }
    /// Select only after the trusted host authorizes terminal inspection,
    /// complete-response rejection, pause, or ending. This cannot initialize a
    /// missing database or grant ordinary work access to protected capacity.
    pub fn open_for_closeout(root: &Path) -> Result<CloseoutRuntime> {
        Ok(CloseoutRuntime {
            runtime: Self::open_in_class(root, s::BudgetClass::Closeout)?,
        })
    }
    fn open_in_class(root: &Path, class: s::BudgetClass) -> Result<Self> {
        let root = canonical_state_root(root, false)?;
        require(
            root.join("state.sqlite3").is_file(),
            "state database is missing",
        )?;
        let mut runtime = Self {
            store: s::Store::open_runtime(&root.join("state.sqlite3"), storage_limits(), true)?,
            root,
            synthetic_owner: None,
            host_command_background: None,
            decoded_state: None,
            retained_records: state_storage::RecordCache::default(),
        };
        let (_, state) = runtime.load_in_class(class)?;
        state.config.validate()?;
        require(state.format == 1, "unsupported runtime state version")?;
        Ok(runtime)
    }
    pub fn state_root(&self) -> &Path {
        &self.root
    }
    /// Explicitly provision legacy control capacity from the existing account.
    /// This grants no work, resets no funding and cannot replenish used slots.
    pub fn provision_closeout(&mut self, operator: &str) -> Result<()> {
        identity(operator)?;
        if self.store.ledger()?.frozen {
            return Err(s::StoreError::Frozen.into());
        }
        let (old, _) = self.load()?;
        self.store
            .trusted_host()
            .provision_runtime_control(&old.exact_ref()?, operator)?;
        Ok(())
    }
    fn load(&mut self) -> Result<(std::sync::Arc<s::StoredObject>, State)> {
        self.load_in_class(s::BudgetClass::Ordinary)
    }
    // Release the changing control snapshot while idle. The immutable record
    // cache keeps one shared decoded copy, so the next changed head need decode
    // only changed records. Reuse still checks each complete encoded record.
    fn release_decoded_state(&mut self) {
        self.decoded_state = None;
    }
    fn load_in_class(&mut self, class: s::BudgetClass) -> Result<(std::sync::Arc<s::StoredObject>, State)> {
        phase_timing::measure("runtime.load", || {
            if class == s::BudgetClass::Ordinary {
                let current = self.current_decoded_state()?;
                return phase_timing::measure("runtime.clone_loaded_state", || {
                    Ok((current.object.clone(), current.state.clone()))
                });
            }
            let object = self.read_state_in_class(class)?;
            let state = self.decode_loaded_state(&object)?;
            Ok((std::sync::Arc::new(object), state))
        })
    }
    fn current_decoded_state(&mut self) -> Result<&DecodedState> {
        let observed = match self.store.read_observed_object(
            STATE_ID, self.decoded_state.as_ref().map(|known| &known.read),
        ) {
            Ok(observed) => observed,
            Err(error) => {
                self.decoded_state = None;
                return Err(error.into());
            }
        };
        match observed {
            s::ObjectRead::Absent => {
                self.decoded_state = None;
                return Err(held("state missing"));
            }
            s::ObjectRead::Unchanged => phase_timing::measure("runtime.reuse_decoded_state", || {
                Ok::<_, RuntimeError>(())
            })?,
            s::ObjectRead::Present { object, identity } => {
                // Release the previous tree before decoding a changed head. A
                // failed decode must not leave an older snapshot available.
                self.decoded_state = None;
                let state = phase_timing::measure("runtime.decode_current_state", || {
                    self.decode_loaded_state(&object)
                })?;
                self.decoded_state = Some(DecodedState {
                    read: identity, object: std::sync::Arc::new(object), state,
                });
            }
        }
        self.decoded_state.as_ref().ok_or_else(|| held("decoded runtime state absent"))
    }
    fn read_state_in_class(&mut self, class: s::BudgetClass) -> Result<s::StoredObject> {
        phase_timing::measure("runtime.read_state", || match class {
            s::BudgetClass::Ordinary => self.store.read(STATE_ID),
            s::BudgetClass::Closeout => self.store.trusted_host().read(STATE_ID),
        })?
        .ok_or_else(|| held("state missing"))
    }
    fn decode_loaded_state(&mut self, object: &s::StoredObject) -> Result<State> {
        let state = state_storage::decode_cached(&object.body, &mut self.retained_records)?;
        phase_timing::measure("runtime.validate_intake_state", || {
            need_proposals::validate_state(&state)
        })?;
        Ok(state)
    }
    fn runtime_configuration_matches(&mut self, expected: &Value) -> Result<bool> {
        phase_timing::measure("runtime.check_configuration", || {
            Ok(self.current_decoded_state()?.object.body["config"] == *expected)
        })
    }
    fn save(&mut self, old: &s::StoredObject, state: &State) -> Result<s::BatchReceipt> {
        self.save_in_class(old, state, s::BudgetClass::Ordinary)
    }
    // General saves retain normal admission and immutable revision allocation.
    // Store also enforces the prepaid control snapshot bound on every state save,
    // including the separate atomic preparation and adoption entry points.
    // Frozen pause/ending uses only commit_runtime_control below.
    fn save_in_class(
        &mut self,
        old: &s::StoredObject,
        state: &State,
        class: s::BudgetClass,
    ) -> Result<s::BatchReceipt> {
        phase_timing::measure("runtime.save", || {
            let object = state_object(old, state)?;
            phase_timing::measure("runtime.commit_state", || {
                self.store.compare_and_swap_batch_in_class(
                    vec![s::Change {
                        expected_revision: Some(old.revision),
                        object,
                        depends_on: Vec::new(),
                    }],
                    class,
                )
                .map_err(Into::into)
            })
        })
    }
    /// Operator inspection only. Do not expose this API as a persona tool.
    pub fn snapshot(&mut self) -> Result<State> {
        Ok(self.load()?.1)
    }
    pub fn ledger(&self) -> Result<s::LedgerReport> {
        Ok(self.store.ledger()?)
    }
    pub fn epoch(&self) -> Result<u64> {
        Ok(self.store.epoch()?)
    }
    pub fn invocation(&mut self, id: &str) -> Result<s::InvocationRecord> {
        Ok(self.store.invocation(id)?)
    }
    pub fn adopted(&mut self, id: &str) -> Result<AdoptedResponse> {
        let object = self
            .store
            .read(&archive_id(id))?
            .ok_or_else(|| held("adoption record unavailable"))?;
        Ok(serde_json::from_value(object.body)?)
    }
    /// Operator-only diagnostic. Current completion support checks Board facts
    /// and exact qualified delivery/consent evidence under the recorded closer's
    /// current admission; it is not a semantic quality judgment or permission view.
    pub fn status(&mut self) -> Result<Value> {
        let state = self.snapshot()?;
        let now = unix_now()?;
        let personas: Vec<Value> = state.personas.values().map(|p| json!({
            "id":p.seed.id,"character":p.character.as_ref().map(|c| &c.revision),
            "owner_epoch":p.owner_epoch,"active_invocation":p.active_invocation,"failed_attempt_hold":p.failed_attempt_hold,"focus":p.focus,
            "requested_model":p.seed.requested_model,"requested_effort":p.seed.requested_effort,
            "model_confirmed":p.seed.model_confirmed
        })).collect();
        let works: Vec<Value> = state.board.works().iter().map(|(id, work)| json!({
            "id":id,"version":work.version,"phase":work.phase,"participants":work.participants,
            "completion_supported":delivery_evidence::completion_supported(&state, id, now)
        })).collect();
        Ok(
            json!({"personas":personas,"works":works,"ledger":self.store.ledger()?,
            "footprint":self.store.footprint()?,"bounds":self.store.bound_support(),
            "readiness":readiness(),"automatic_scheduler":false,
            "completion_support_checked_at_unix":now,
            "completion_support_scope":"current Board prerequisites and exact qualified delivery/consent evidence under the recorded closer admission; no semantic quality attestation"}),
        )
    }
    pub fn add_persona_seed(&mut self, operator: &str, seed: Seed) -> Result<()> {
        identity(operator)?;
        validate_seed(&seed)?;
        let (old, mut state) = self.load()?;
        insert_seed(&mut state, operator, seed)?;
        self.save(&old, &state)?;
        Ok(())
    }
    pub fn import_persona(
        &mut self,
        operator: &str,
        import: PersonaImport,
        now: i64,
    ) -> Result<()> {
        identity(operator)?;
        validate_seed(&import.seed)?;
        validate_profile(&import.ocean, &import.vad)?;
        check_import_references(&import.voice, "import.voice")?;
        require(
            import.voice.scope == f::Scope::Fragments && !import.voice.retired,
            "imported voice must be an active fragment",
        )?;
        let (old, mut state) = self.load()?;
        let actor = import.seed.id.clone();
        insert_seed(&mut state, operator, import.seed)?;
        require(
            !state.sources.contains_key(&import.voice.source),
            "import source identity already exists",
        )?;
        let reference = wire_reference(&import.voice.reference(f::Representation::Utf8));
        state.sources.insert(
            import.voice.source.clone(),
            Source {
                owner: actor.clone(),
                protected: true,
                retired: false,
                head: import.voice.revision.clone(),
                imported_by: Some(operator.into()),
                revisions: vec![ManagedRevision {
                    record: import.voice.into(),
                    lineage: Vec::new(),
                    qualification_sources: None,
                    exposure: Some(Exposure::default()),
                    origin: Some(RevisionOrigin::OperatorImport {
                        operator: operator.into(),
                        event_index: state.operator_events.len(),
                    }),
                }],
            },
        );
        let mut character = make_character(
            import.ocean,
            import.vad,
            vec![reference],
            format!("operator-import:{operator}"),
        )?;
        let voice = file_reference(&character.own_voice[0])?;
        character.exposure = Some(Exposure::new(
            vec![voice.clone()],
            vec![scoped_policy(
                "operator-profile",
                &actor,
                &character.revision,
                &record(&state, &voice)?.record.policy,
            )],
        ));
        state.personas.get_mut(&actor).unwrap().character = Some(character);
        // Imports must satisfy the same all-retained corpus bound as file writes,
        // before a permission-filtered view can hide an over-limit peer source.
        validate_inventory(&state)?;
        let a = admission(&state.personas[&actor], now);
        let corpus = corpus(&state, &a)?;
        let refs = character_refs(&state.personas[&actor])?;
        f::assemble(
            &corpus,
            &refs,
            &[],
            &[],
            &a,
            state.config.context_bytes,
            DUTIES.len() + serde_json::to_vec(&state.personas[&actor])?.len() + PROMPT_MARGIN,
            state.config.output_reserve_bytes,
        )?;
        state.operator_events.push(json!({"kind":"persona_import","operator":operator,"persona":actor,
            "provenance":"operator supplied; source author assertion retained; no generation call claimed"}));
        self.save(&old, &state)?;
        Ok(())
    }
    /// Import exact externally supplied records as operator-attributed imports.
    /// Import does not select, create a character, or register executable tools.
    pub fn import_files(
        &mut self,
        operator: &str,
        owner: &str,
        records: Vec<f::FileRevision>,
        protected: bool,
        now: i64,
    ) -> Result<()> {
        identity(operator)?;
        let (old, mut state) = self.load()?;
        require(state.personas.contains_key(owner), "unknown import owner")?;
        for record in records {
            check_import_references(&record, "import.source")?;
            require(
                !state.sources.contains_key(&record.source),
                "import source identity conflict",
            )?;
            state.sources.insert(
                record.source.clone(),
                Source {
                    owner: owner.into(),
                    protected,
                    retired: record.retired,
                    head: record.revision.clone(),
                    imported_by: Some(operator.into()),
                    revisions: vec![ManagedRevision {
                        record: record.into(),
                        lineage: Vec::new(),
                        qualification_sources: None,
                        exposure: Some(Exposure::default()),
                        origin: Some(RevisionOrigin::OperatorImport {
                            operator: operator.into(),
                            event_index: state.operator_events.len(),
                        }),
                    }],
                },
            );
        }
        validate_inventory(&state)?;
        corpus(&state, &admission(&state.personas[owner], now))?;
        state
            .operator_events
            .push(json!({"kind":"file_import","operator":operator,"owner":owner}));
        self.save(&old, &state)?;
        Ok(())
    }
    pub fn withdraw_source(&mut self, operator: &str, source: &str, reason: &str) -> Result<()> {
        identity(operator)?;
        text(reason, 4096)?;
        let (old, mut state) = self.load()?;
        state
            .sources
            .get_mut(source)
            .ok_or_else(|| held("source absent"))?
            .retired = true;
        state.operator_events.push(
            json!({"kind":"source_withdrawal","operator":operator,"source":source,"reason":reason}),
        );
        self.save(&old, &state)?;
        Ok(())
    }
    /// Revocation is monotonic here. Arbitrary policy replacement/rollback is not exposed.
    pub fn revoke_policy(
        &mut self,
        operator: &str,
        identity: f::PolicyIdentity,
        reason: &str,
    ) -> Result<()> {
        crate::runtime::identity(operator)?;
        text(reason, 4096)?;
        let (old, mut state) = self.load()?;
        require(
            state
                .config
                .policies
                .active_policies
                .iter()
                .any(|p| p.identity() == identity),
            "unknown policy identity",
        )?;
        state
            .config
            .policies
            .revoked_policies
            .insert(identity.clone());
        state.operator_events.push(json!({"kind":"policy_revocation","operator":operator,"policy":identity,"reason":reason}));
        self.save(&old, &state)?;
        Ok(())
    }
    pub fn add_need(&mut self, operator: &str, input: NeedInput) -> Result<()> {
        self.add_need_allocated(operator, input, None)
    }
    /// Host creation with an explicit suballowance of the existing configured
    /// need ceilings. This reserves no Store capacity, extends no global cap,
    /// transfers no parent balance and grants no persona-delegated creation.
    /// Human and exact adopted PersonaResponse origin checks are unchanged.
    pub fn add_need_with_allocation(
        &mut self,
        operator: &str,
        input: NeedInput,
        allocation: WorkAllocation,
    ) -> Result<()> {
        allocation.validate()?;
        self.add_need_allocated(operator, input, Some(allocation))
    }
    fn add_need_allocated(
        &mut self,
        operator: &str,
        input: NeedInput,
        requested_allocation: Option<WorkAllocation>,
    ) -> Result<()> {
        intake::validate_input(operator, &input)?;
        let (old, mut state) = self.load()?;
        let allocation = match requested_allocation {
            Some(allocation) => {
                allocation.require_within_config(&state.config)?;
                allocation
            }
            None => WorkAllocation::configured(&state.config),
        };
        let policy = current_policy(&state, &input.policy_id)?.clone();
        let mut need_exposure = Exposure::new(
            Vec::new(),
            vec![scoped_policy(
                "work-need",
                &input.id,
                &digest(&input)?,
                &policy,
            )],
        );
        let mut authored_origin = None;
        let origin = match &input.origin {
            NeedOrigin::Human => w::Origin::Human(operator.into()),
            NeedOrigin::OptionalOpportunity { .. } => {
                return Err(held("optional opportunities require the dedicated bounded episode admission"));
            }
            NeedOrigin::PersonaResponse {
                invocation_id,
                operation_id,
            } => {
                let adopted = self.adopted(invocation_id)?;
                let authored = if let Some(id) = operation_id {
                    require(
                        adopted.report.applied.contains(id),
                        "need source operation was fenced",
                    )?;
                    adopted
                        .response
                        .operations
                        .iter()
                        .find_map(|o| match o {
                            p::Operation::Communicate {
                                id: found, text, ..
                            } if found == id => Some(text.clone()),
                            _ => None,
                        })
                        .ok_or_else(|| held("need source must be an adopted communication"))?
                } else {
                    require(
                        adopted.report.status == AdoptionStatus::Adopted,
                        "need reply was not adopted",
                    )?;
                    match &adopted.response.reply {
                        p::ReplyDisposition::Authored { text, .. } => text.clone(),
                        _ => return Err(held("no adopted authored reply")),
                    }
                };
                require(
                    authored == input.request,
                    "persona-origin need must preserve the exact adopted request",
                )?;
                let inherited = adopted
                    .exposure
                    .as_ref()
                    .ok_or_else(|| held("authored need source has unknown exposure lineage"))?;
                require(
                    adopted.authored_json.as_ref().is_some_and(|bytes| {
                        s::sha256_bytes(bytes.as_bytes()) == adopted.response_hash
                    }),
                    "exact authored source bytes unavailable",
                )?;
                let source_persona = state
                    .personas
                    .get(&adopted.actor)
                    .ok_or_else(|| held("need source persona absent"))?;
                check_output_policy(
                    &state,
                    &policy,
                    inherited,
                    &admission(source_persona, unix_now()?),
                )?;
                extend_exposure(&mut need_exposure, inherited);
                authored_origin = Some(
                    json!({"invocation_id":invocation_id,"operation_id":operation_id,
                    "actor":adopted.actor,"response_sha256":adopted.response_hash,
                    "request_sha256":s::sha256_bytes(authored.as_bytes()),
                    "intake_operator":operator,"attribution":"exact adopted persona authorship; operator performed intake"}),
                );
                w::Origin::Persona(w::PersonaId(adopted.actor))
            }
        };
        state = intake::construct_host_need(
            &state,
            operator,
            &input,
            allocation,
            origin,
            need_exposure,
            authored_origin,
            None,
        )?;
        self.save(&old, &state)?;
        Ok(())
    }
}

fn state_object(old: &s::StoredObject, state: &State) -> Result<s::StoredObject> {
    Ok(s::StoredObject {
        id: STATE_ID.into(),
        revision: increment(old.revision)?,
        kind: "runtime-state".into(),
        body: state_storage::to_value(state)?,
    })
}

fn decode_prepared(inv: &s::InvocationRecord) -> Result<Prepared> {
    Ok(serde_json::from_value(inv.request.clone().ok_or_else(
        || held("prepared request history unavailable"),
    )?)?)
}

fn validate_seed(seed: &Seed) -> Result<()> {
    for id in [
        &seed.id,
        &seed.requested_model,
        &seed.requested_effort,
        &seed.destination,
    ] {
        identity(id)?;
    }
    text(&seed.label, 256)?;
    text(&seed.text, 16_384)?;
    text(&seed.provenance, 4096)?;
    require(
        !seed.audience.is_empty(),
        "explicit nonempty audience required",
    )?;
    for id in seed
        .audience
        .iter()
        .chain(&seed.grants.write_policies)
        .chain(&seed.grants.communicate_with)
    {
        identity(id)?;
    }
    Ok(())
}

fn insert_seed(state: &mut State, operator: &str, seed: Seed) -> Result<()> {
    require(
        !state.personas.contains_key(&seed.id),
        "persona creation identity conflict",
    )?;
    state
        .board
        .register_persona(w::PersonaId(seed.id.clone()))?;
    state.personas.insert(
        seed.id.clone(),
        Persona {
            seed,
            created_by: operator.into(),
            birth: None,
            lifecycle: None,
            character: None,
            character_development: None,
            transient_affect: None,
            owner_epoch: 0,
            admission_serial: 0,
            active_invocation: None,
            fragment_inventory_after: None,
            failed_attempt_hold: None,
            focus: BTreeMap::new(),
        },
    );
    Ok(())
}

fn validate_profile(
    ocean: &BTreeMap<String, String>,
    vad: &BTreeMap<String, String>,
) -> Result<()> {
    for (map, names) in [
        (ocean, p::OCEAN_DIMENSIONS),
        (vad, p::VAD_DIMENSIONS),
    ] {
        require(
            map.len() == names.len() && names.iter().all(|n| map.contains_key(*n)),
            "exact profile dimensions required",
        )?;
        for value in map.values() {
            text(value, 4096)?;
        }
    }
    Ok(())
}

fn make_character(
    ocean: BTreeMap<String, String>,
    vad: BTreeMap<String, String>,
    own_voice: Vec<p::ExactRef>,
    attribution: String,
) -> Result<Character> {
    validate_profile(&ocean, &vad)?;
    require(!own_voice.is_empty(), "own voice required")?;
    let revision = digest(&("character-v1", &ocean, &vad, &own_voice))?;
    Ok(Character {
        revision,
        ocean,
        vad,
        own_voice,
        attribution,
        exposure: None,
    })
}

pub type DirectProviderSettings = provider::DirectSettings;

/// Source-name compatibility only. The legacy serialized CLI shape is rejected.
pub type ResearchSettings = DirectProviderSettings;

impl provider::DirectSettings {
    fn build(&self, _config: &Config) -> Result<provider::DirectProvider> {
        self.validate()?;

        Ok(self.connect()?)
    }
}

pub fn readiness() -> Value {
    // Operator-facing implementation diagnostics. Persona inputs carry their
    // actual admitted interfaces, authority, counters and evidence instead of
    // this catalogue of all transport profiles and implementation limitations.
    json!({"strict_live_ready":false,"full_contract_conformance":false,"supported_profile":"transactional persona runtime with direct-provider inference and default full host access",
        "ordinary_scheduling":"explicit foreground and retained-session runs launch direct-provider inference; independent accepted participants may overlap under one execution owner; fresh admissions and sequential adoption; no unattended timer service",
        "events":"exact-file and admitted pending-mock one-shot local dependencies; verified applied evidence ingestion, complete retained observations and receipt-only replay; no external subscriptions or independent event authentication",
        "mock_effects":"sealed local Store fixture harness only; no external effects",
        "host_commands":"full host access by default through host.command.v1; install and run tools with the host account and inherited environment; no per-tool grant, approval, allowlist, sandbox, or default timeout; actual command output and exit status are retained",
        "computation":"available by default without grant, guide or application resource quota; compute.wasm.v1 runs exact WAT after durable adoption and dispatch; embedded memory/run ABI; exact result observations and no uncertain replay",
        "https_retrieval":"available by default without grant, guide, origin, address, size or duration quotas; https.get.v1 supports HTTP(S), redirects and environment proxies; durable receipts and no uncertain replay",
        "optional_activity":"explicit opportunities support voluntary engagement and stopping without allocation, expiry, recurrence or foreground-priority quotas; no assigned artifact, timer, automatic inference or nested optional intake",
        "protected_closeout":"per-work control snapshots retain explicit pause and ending; application quotas do not freeze admission and physical storage failures remain possible",
        "qualification_bindings":"immutable file identities sealed before coherent exact-version bindings; persisted atomically",
        "synthetic":"explicit fixture transport only; no provider/model evidence",
        "direct_provider":"exact route/account/model/effort/schema; one HTTPS inference request without application transport quotas; runtime executes admitted native tools locally; ordinary OpenAI Platform calls also offer optional read-only provider web research with retained action and usage reports; no automatic transport retry or model fallback",
        "limits":["hard remote model context bounds unsupported","strict live guarantees are not established",
            "exact model availability requires verified operator configuration; no implicit model substitution","logical retention only; no physical hard bound",
            "tokens, billing, hidden provider inputs, remote retention and remote stop remain unverified",
            "new admissions use ordinary mode; restricted selection-repair entry points are retired; historical repair receipts and triggers do not restrict current work",
            "runtime admission, work debit, ownership, invocation and terminal capacity commit atomically; prior navigation preparation remains charged",
            "persisted per-work foreground rotation without scan quotas; lower-level scheduler preparation alone launches no provider; foreground and session coordinators launch direct calls",
            "scheduler progress requires successful persistence and continuing eligibility; one current invocation per persona; independent Direct calls may overlap across work and delegated descendants; unknown outcomes remain retained",
            "exact-file and admitted pending-mock dependencies; local evidence requires explicit host lineage/policy attestation and applied Store terminal proof; no external subscriptions or independent authentication",
            "event observations cannot adopt or resolve applicability warnings",
            "external effects and exports remain unsupported by this scheduler/event interface",
            "formal independence is Unknown unless self-assessment; no attestation is fabricated",
            "accepted deferrals remain protected; their semantic closeout is separate from explicit primary warning adoption and resolution",
            "warning targets cover all representations of exact revisions, including peer, protected, retired and current-character sources; annotations do not block access",
            "warning resolution records its actual author and requires a supplied exact current warning revision and evidence; release retains its exact resolution receipt",
            "warning history and receipts have no application count, traversal or byte quota; no automatic warning, repair or semantic correctness claim",
            "local delivery means exact atomic local inbox deposit, not external delivery or human acceptance",
            "same-OS-account control-state integrity and cross-persona confidentiality require external enforcement",
            "file navigation observations are staged before atomic adoption; failed persistence withholds their bodies and retains conservative charges" ]})
}

pub fn unix_now() -> Result<i64> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| invalid("clock before epoch"))?
        .as_secs();
    i64::try_from(seconds).map_err(|_| invalid("clock overflow"))
}

/// Complete unique-key JSON for operator file input.
pub fn read_json_file<T: DeserializeOwned>(path: &Path, _historical_maximum: usize) -> Result<T> {
    let bytes = read_regular_file(path)?;
    let value = f::parse_json_unique(&bytes)
        .map_err(|e| invalid(e.to_string()))?;
    Ok(serde_json::from_value(value)?)
}

/// Read a complete regular input file without an application byte ceiling.
pub fn read_regular_file(path: &Path) -> Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    require(file.metadata()?.is_file(), "input must be a regular file")?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn canonical_state_root(path: &Path, create: bool) -> Result<PathBuf> {
    if create {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(path)?;
    }
    // Resolve the actual directory once so all aliases select the same Store
    // and execution lock. Placement, ownership and permission bits are not
    // application gates; the host filesystem determines access.
    let root = fs::canonicalize(path)?;
    require(fs::metadata(&root)?.is_dir(), "state root must be a directory")?;
    Ok(root)
}

