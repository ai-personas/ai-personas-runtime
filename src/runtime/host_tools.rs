//! Default host execution, available without an operator grant or selected guide.
use super::*;
use crate::host_command as h;
mod background;
mod context;
mod input;
mod own_commands;
pub(super) use background::Background;
pub(super) use context::pending_projection;
pub(super) use context::historical_recovery_projection;
pub(super) use context::supplied_fields;

const RESULT_CAPACITY: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostCommandInterface {
    pub capability_id: String,
    pub binding_revision: String,
    pub runner_revision: String,
    pub inputs_schema: Value,
    pub default_working_directory: String,
    pub shell: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    interface: HostCommandInterface,
    actor: String,
    work: String,
    invocation: String,
    operation: String,
    input: h::Inputs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result_context: Option<context::ResultContext>,
    stdin_asset: Option<input::Receipt>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    context_sources: Vec<input::Receipt>,
    directory: PathBuf,
    exposure: Exposure,
    qualification_sources: Vec<f::Reference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dispatch_scope: Option<decision_scope::Snapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Terminal {
    intent: String,
    request_sha256: String,
    runner_revision: String,
    outcome: h::Outcome,
}

pub(crate) fn inputs_schema() -> Result<Value> {
    Ok(serde_json::to_value(schemars::schema_for!(input::Inputs))?)
}

pub(super) fn interface(working_directory: Option<&Path>) -> Result<HostCommandInterface> {
    let schema = inputs_schema()?;
    let runner_revision = h::revision();
    let directory = match working_directory {
        Some(directory) => directory.to_path_buf(),
        None => std::env::current_dir()?,
    }.to_string_lossy().into_owned();
    Ok(HostCommandInterface {
        capability_id: h::PROFILE.into(),
        binding_revision: digest(&(h::PROFILE, &runner_revision, &schema, &directory, h::SHELL))?,
        runner_revision,
        inputs_schema: schema,
        default_working_directory: directory,
        shell: h::SHELL.into(),
    })
}

pub(super) fn is_host_command(operation: &p::Operation) -> bool {
    matches!(operation, p::Operation::Effect { capability_id, .. } if capability_id == h::PROFILE)
}

fn current_interface<'a>(
    prepared: &'a Prepared,
    operation: &p::Operation,
) -> Result<&'a HostCommandInterface> {
    let p::Operation::Effect { capability_id, .. } = operation
    else {
        return Err(held("host command absent"));
    };
    let offered = effect_interfaces::supplied(
        prepared.host_command_interface.iter()
            .filter(|interface| &interface.capability_id == capability_id),
        capability_id,
    )?;
    require(
        *offered == interface(prepared.launch_step_allowance.as_ref()
            .and_then(|launch| launch.working_directory.as_deref()))?,
        "host command interface changed",
    )?;
    Ok(offered)
}

fn checked_inputs(
    prepared: &Prepared,
    decision: &p::Decision,
    operation: &p::Operation,
) -> Result<input::Inputs> {
    let p::Operation::Effect { id, capability_id, inputs, depends_on } = operation else {
        return Err(held("host command absent"));
    };
    require(prepared.request.mode == Mode::Ordinary, "host command unavailable in this mode")?;
    let offered = effect_interfaces::supplied(
        prepared.host_command_interface.iter()
            .filter(|interface| &interface.capability_id == capability_id),
        capability_id,
    )?;
    let input: input::Inputs = effect_interfaces::inputs(&offered.inputs_schema, inputs)?;
    require(
        !input.command.is_empty() && !input.command.contains('\0'),
        "host command is empty or contains NUL",
    )?;
    for dependency in depends_on {
        require(decision.operations.iter().any(|o| o.id() == dependency && o.file_save().is_some()),
            "host command dependencies name accepted local saves; combine shell steps in one script")?;
    }
    input.validate(prepared, decision, id, depends_on)?;
    Ok(input)
}

/// Request-only validation; native stdin asset materialization remains in stage.
pub(super) fn validate_inputs(
    prepared: &Prepared,
    decision: &p::Decision,
    operation: &p::Operation,
) -> Result<()> {
    checked_inputs(prepared, decision, operation).map(|_| ())
}

pub(super) fn validate(
    prepared: &Prepared,
    decision: &p::Decision,
    operation: &p::Operation,
) -> Result<()> {
    current_interface(prepared, operation)?;
    validate_inputs(prepared, decision, operation)
}

// The entire job is prepared from one immutable candidate state. The caller
// ends read reuse before inserting the job marker or preparing another command.
fn prepare_job(
    state: &State,
    prepared: &Prepared,
    decision: &p::Decision,
    operation: &p::Operation,
    proposals: &BTreeMap<String, String>,
    now: i64,
) -> Result<(String, tools::JobMarker, Job)> {
    let offered = current_interface(prepared, operation)?.clone();
    let authored = checked_inputs(prepared, decision, operation)?;
    let p::Operation::Effect { id, .. } = operation else {
        unreachable!()
    };
    let result_context = Some(authored.result_context);
    let context_sources = authored.context_receipts(state, prepared, proposals, now)?;
    let (input, stdin_asset) = authored.materialize(state, prepared, proposals, now)?;
    let requested = input
        .working_directory
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(&offered.default_working_directory));
    let directory = if requested.is_absolute() {
        requested
    } else {
        PathBuf::from(&offered.default_working_directory).join(requested)
    };
    let mut input_sources = stdin_asset.iter().chain(&context_sources)
        .map(|receipt| file_reference(&receipt.reference)).collect::<Result<Vec<_>>>()?;
    input_sources.sort();
    input_sources.dedup();
    let mut exposure = prepared_exposure(prepared)?.clone();
    exposure.sources.extend(input_sources.iter().cloned());
    let exposure = expanded_exposure(state, &exposure)?;
    require(exposure_permitted(state, &exposure,
        &admission(&state.personas[&prepared.request.persona], now)),
        "host command input lineage unavailable")?;
    let intent_id = composite_id("host-command", &[&prepared.request.id, id]);
    let marker = tools::JobMarker {
        actor: prepared.request.persona.clone(),
        work: prepared.request.work.clone(),
        invocation: prepared.request.id.clone(),
        operation: id.clone(),
        host_working_directory: Some(directory.clone()),
        state: s::IntentState::Admitted,
        observation: None,
        result_source: None,
        exposure: exposure.clone(),
    };
    let job = Job {
        interface: offered,
        actor: marker.actor.clone(),
        work: marker.work.clone(),
        invocation: marker.invocation.clone(),
        operation: id.clone(),
        input,
        result_context,
        stdin_asset,
        context_sources,
        directory,
        exposure,
        // Preserve the complete call exposure above as provenance. Raw
        // execution results inherit operative inputs and authored context
        // dependencies, not every unrelated file the persona had read.
        qualification_sources: input_sources,
        dispatch_scope: None,
    };
    Ok((intent_id, marker, job))
}

pub(super) fn stage(
    state: &mut State,
    prepared: &Prepared,
    decision: &p::Decision,
    allowed: &BTreeSet<String>,
    proposals: &BTreeMap<String, String>,
    now: i64,
) -> Result<Vec<s::Intent>> {
    let mut intents = Vec::new();
    for operation in decision
        .operations
        .iter()
        .filter(|o| allowed.contains(o.id()) && is_host_command(o))
    {
        let (intent_id, marker, job) = with_read_validation(state, ||
            prepare_job(state, prepared, decision, operation, proposals, now))?;
        require(
            state
                .host_command_jobs
                .insert(intent_id.clone(), marker)
                .is_none(),
            "host command identity conflict",
        )?;
        intents.push(s::Intent {
            id: intent_id,
            reservation: s::Resources {
                input_bytes: serde_json::to_vec(&job.input)?.len() as u64,
                output_bytes: (h::OUTPUT_ESTIMATE_BYTES * 6) as u64,
                ..Default::default()
            },
            body: serde_json::to_value(job)?,
            depends_on: Vec::new(),
            class: s::BudgetClass::Ordinary,
        });
    }
    Ok(intents)
}

impl Runtime {
    /// Publish durable results and cancellations at a quiescent boundary. An
    /// undispatched command invalidated by current authority is canceled; a
    /// still-valid admission remains staged. Never dispatch through this path
    /// or infer an execution outcome without evidence.
    pub(in crate::runtime) fn publish_retained_host_command_results(
        &mut self,
        state: &State,
        works: &[String],
        now: i64,
    ) -> Result<usize> {
        let pending = state.host_command_jobs.iter()
            .filter(|(_, job)| works.contains(&job.work)
                && (job.observation.is_none() || job.result_source.is_none()))
            .map(|(id, job)| (id.clone(), job.clone())).collect();
        let ids = tools::pending_job_ids(self, &pending)?;
        let mut published = 0;
        for id in ids {
            if self.host_command_background.as_ref().is_some_and(|jobs| jobs.contains(&id)) {
                continue;
            }
            let retained = self.store.trusted_host().intent(&id)?;
            let subject = s::EntityId::Intent(id.clone());
            let slot = composite_id("host-command-result", &[&id]);
            if !matches!(retained.state, s::IntentState::Admitted | s::IntentState::Canceled)
                && self.store.trusted_host().read_terminal_evidence(&subject, &slot)?.is_none()
            {
                continue;
            }
            self.advance_host_command(&id, now, tools::ExecutionPhase::Settle)?;
            if self.store.trusted_host().intent(&id)?.state != s::IntentState::Admitted {
                published += 1;
            }
        }
        Ok(published)
    }

    /// Settle retained execution records. A dispatched command is never rerun.
    pub fn recover_host_commands(&mut self, now: i64) -> Result<usize> {
        let _owner = self.store.acquire_execution_owner()?;
        let state = self.snapshot()?;
        let ids = tools::pending_job_ids(self, &state.host_command_jobs)?;
        for phase in [tools::ExecutionPhase::Execute, tools::ExecutionPhase::Settle] {
            for id in &ids {
                self.advance_host_command(id, now, phase)?;
            }
        }
        Ok(ids.len())
    }

    pub(super) fn advance_host_command(
        &mut self,
        id: &str,
        now: i64,
        phase: tools::ExecutionPhase,
    ) -> Result<()> {
        self.advance_host_command_mode(id, now, phase, false)
    }

    pub(super) fn advance_host_command_in_background(&mut self, id: &str, now: i64) -> Result<()> {
        self.advance_host_command_mode(id, now, tools::ExecutionPhase::Execute, true)
    }

    fn advance_host_command_mode(
        &mut self,
        id: &str,
        now: i64,
        phase: tools::ExecutionPhase,
        background: bool,
    ) -> Result<()> {
        // A live worker has not lost its outcome. Only the owning coordinator
        // may publish it; recovery must not classify it as an orphan.
        if self.host_command_background.as_ref().is_some_and(|jobs| jobs.contains(id)) {
            return Ok(());
        }
        let mut retained = self.store.trusted_host().intent(id)?;
        let job: Job = serde_json::from_value(retained.intent.body.clone())?;
        let (head, state) = self.load()?;
        let marker = state
            .host_command_jobs
            .get(id)
            .ok_or_else(|| held("host command admission absent"))?;
        if marker.observation.is_some() && marker.result_source.is_some() {
            return Ok(());
        }
        require(
            marker.invocation == retained.invocation_id
                && marker.invocation == job.invocation
                && marker.actor == job.actor
                && marker.work == job.work
                && marker.operation == job.operation
                && marker.host_working_directory.as_ref().is_none_or(|directory| directory == &job.directory),
            "host command admission mismatch",
        )?;
        let prepared = decode_prepared(&self.store.trusted_host().invocation(&job.invocation)?)?;
        let subject = s::EntityId::Intent(id.into());
        let slot_id = composite_id("host-command-result", &[id]);
        if retained.state == s::IntentState::Admitted {
            if job.interface.runner_revision != h::revision() {
                self.store
                    .cancel_intent(id, "host runner changed before dispatch")?;
            } else if input::require_current(&state, &job, now).is_err() {
                self.store.cancel_intent(id, "native input source changed before dispatch; command never dispatched")?;
            } else if decision_scope::require_intent_current(
                &state, &prepared, job.dispatch_scope.as_ref(), &retained, &head,
            ).is_err() {
                self.store.cancel_intent(id, "accepted action authority or prerequisites changed; command never dispatched")?;
            } else if phase == tools::ExecutionPhase::Execute {
                let mut monitor = self.store.runtime_control_monitor()?;
                let mut event_cursor = state.operator_events.len();
                let request = prepared.request.clone();
                self.store.trusted_host().reserve_terminal_evidence(
                    &subject,
                    &slot_id,
                    RESULT_CAPACITY,
                    s::BudgetClass::Ordinary,
                )?;
                self.dispatch_effect_intent(&retained, &head)?;
                let request_sha256 = digest(&retained.intent.body)?;
                let intent_id = id.to_owned();
                let runner_revision = h::revision();
                let input = job.input.clone();
                let directory = job.directory.clone();
                let execute = move || Terminal {
                    intent: intent_id,
                    request_sha256,
                    runner_revision,
                    outcome: h::execute(&input, &directory, || {
                        provider_calls::observe_stop(&mut monitor, &mut event_cursor, &request)
                            .unwrap_or_else(|_| Some(json!({
                                "kind":"runtime_control_monitor_unavailable",
                                "local_cancellation_requested":true,
                                "remote_stop_confirmed":false
                            })))
                    }),
                };
                if background {
                    self.host_command_background.as_mut()
                        .ok_or_else(|| held("host command execution scope absent"))?
                        .spawn(id, execute)?;
                    return Ok(());
                }
                self.record_host_command_terminal(&execute())?;
            }
            retained = self.store.trusted_host().intent(id)?;
        }
        // Settlement may cancel an invalidated admission, but cannot execute a
        // still-valid command. Keep that command pending for explicit recovery.
        if phase == tools::ExecutionPhase::Execute || retained.state == s::IntentState::Admitted {
            return Ok(());
        }
        let evidence = if retained.state == s::IntentState::Canceled {
            None
        } else {
            self.store
                .trusted_host()
                .read_terminal_evidence(&subject, &slot_id)?
        };
        let mut outcome = None;
        let mut evidence_ref = None;
        if let Some(object) = evidence {
            let terminal: Terminal = serde_json::from_value(object.body.clone())?;
            require(
                object.kind == "host-command-terminal"
                    && terminal.intent == id
                    && terminal.request_sha256 == digest(&retained.intent.body)?
                    && terminal.runner_revision == job.interface.runner_revision,
                "host command terminal binding mismatch",
            )?;
            let exact = object.exact_ref()?;
            let exit_unknown = terminal.outcome.process_started
                && terminal.outcome.exit_code.is_none()
                && terminal.outcome.signal.is_none();
            if exit_unknown {
                if retained.state == s::IntentState::Dispatched {
                    self.store.mark_intent_uncertain(
                        id,
                        "host observation failed before a process exit was observed",
                    )?;
                }
            } else if retained.state == s::IntentState::Uncertain {
                let receipt = retained
                    .history
                    .iter()
                    .rev()
                    .find(|r| r.status == s::ReceiptStatus::Uncertain)
                    .ok_or_else(|| held("host command uncertainty receipt absent"))?;
                self.store.reconcile(s::ReconciliationObservation {
                    id: composite_id("host-command-reconcile", &[id]),
                    subject: subject.clone(),
                    uncertain_receipt: receipt.sequence,
                    evidence: exact.clone(),
                    outcome: if terminal.outcome.succeeded {
                        s::ReconciledOutcome::IntentSucceeded
                    } else {
                        s::ReconciledOutcome::IntentFailed
                    },
                })?;
            } else {
                self.store.complete_intent(
                    id,
                    if terminal.outcome.succeeded {
                        s::ObservedIntentOutcome::Succeeded
                    } else {
                        s::ObservedIntentOutcome::Failed
                    },
                    exact.clone(),
                )?;
            }
            evidence_ref = Some(exact);
            outcome = Some(terminal.outcome);
        } else if retained.state == s::IntentState::Dispatched {
            self.store.mark_intent_uncertain(
                id,
                "host command outcome unavailable; command was not repeated",
            )?;
        }
        retained = self.store.trusted_host().intent(id)?;
        if let Some(result) = outcome.as_ref().filter(|_| {
            matches!(
                retained.state,
                s::IntentState::Succeeded | s::IntentState::Failed
            )
        }) {
            self.store.settle(
                &retained.reservation,
                s::Usage::Measured(s::Resources {
                    input_bytes: serde_json::to_vec(&job.input)?.len() as u64,
                    output_bytes: (result.stdout.retained_text_bytes()
                        + result.stderr.retained_text_bytes()) as u64,
                    ..Default::default()
                }),
            )?;
        } else if retained.state == s::IntentState::Canceled {
            self.store.settle(
                &retained.reservation,
                s::Usage::Measured(s::Resources::default()),
            )?;
        }
        let (old, mut state) = self.load()?;
        let payload = json!({"intent":id,"operation":job.operation,"capability":job.interface,
            "inputs":input::observed(&job)?,"state":retained.state,"result":outcome,
            "terminal_evidence":evidence_ref,"automatic_retry":false});
        let observation_id = observation_id(&job.invocation, "host_command_result", &job.operation);
        let existing_observation = state
            .host_command_jobs
            .get(id)
            .ok_or_else(|| held("host command admission absent after reload"))?
            .observation
            .clone();
        if let Some(existing) = existing_observation.as_ref() {
            require(
                existing == &observation_id
                    && state
                        .observations
                        .get(existing)
                        .is_some_and(|o| o.payload == payload),
                "retained host command observation changed",
            )?;
        } else {
            let qualifications = tools::qualifications(&state, &job.qualification_sources);
            add_observation(
                &mut state,
                &prepared,
                &job.operation,
                "host_command_result",
                payload.clone(),
                job.exposure.sources.clone(),
                qualifications,
                now,
            )?;
            let observation = state
                .observations
                .get_mut(&observation_id)
                .ok_or_else(|| held("host command observation absent after recording"))?;
            observation.qualification_sources = Some(job.qualification_sources.clone());
            let exposure = observation
                .exposure
                .as_mut()
                .ok_or_else(|| held("host command observation exposure absent"))?;
            extend_exposure(exposure, &job.exposure);
        }
        let result_source = retain_result(&mut state, id, &job, &payload)?;
        let marker = state
            .host_command_jobs
            .get_mut(id)
            .ok_or_else(|| held("host command admission absent after reload"))?;
        marker.state = retained.state;
        marker.observation = Some(observation_id);
        marker.result_source = Some(result_source);
        optional_activity::finish_if_stopped(&mut state, &prepared, now)?;
        self.save(&old, &state)?;
        Ok(())
    }

    fn record_host_command_terminal(&mut self, terminal: &Terminal) -> Result<()> {
        let id = &terminal.intent;
        let subject = s::EntityId::Intent(id.clone());
        let object = s::StoredObject {
            id: composite_id("host-command-result", &[id]),
            revision: 1,
            kind: "host-command-terminal".into(),
            body: serde_json::to_value(terminal)?,
        };
        let exact = object.clone();
        self.store.trusted_host().record_terminal_evidence(object, |owner, value| {
            if owner == &subject && value == &exact {
                Ok(())
            } else {
                Err(s::StoreError::Conflict(id.clone()))
            }
        })?;
        Ok(())
    }
}

fn retain_result(state: &mut State, id: &str, job: &Job, payload: &Value) -> Result<p::ExactRef> {
    let hash = s::sha256_bytes(id.as_bytes());
    let source = format!("host-command-result:{hash}");
    let path = format!("tools/results/host-{hash}.json");
    require(
        !state.sources.contains_key(&source),
        "host command result source conflict",
    )?;
    let policy = current_policy(state, &state.work_meta[&job.work].original.policy_id)?.clone();
    let mut body = payload.clone();
    if let Some(capability) = body.get_mut("capability").and_then(Value::as_object_mut) {
        capability.remove("inputs_schema");
    }
    body["record_kind"] = json!("host_command_result_v1");
    body["actor"] = json!(job.actor);
    body["work"] = json!(job.work);
    body["invocation"] = json!(job.invocation);
    let file = f::FileRevision {
        source: source.clone(),
        revision: String::new(),
        path,
        scope: f::Scope::Assets,
        bytes: serde_json::to_vec(&body)?,
        author: "runtime-host-command".into(),
        policy,
        qualifications: tools::qualifications(state, &job.qualification_sources),
        retired: false,
        save_context: None,
    }
    .seal()?;
    let reference = wire_reference(&file.reference(f::Representation::Utf8));
    state.sources.insert(
        source,
        Source {
            owner: job.actor.clone(),
            protected: true,
            retired: false,
            head: file.revision.clone(),
            imported_by: None,
            revisions: vec![ManagedRevision {
                record: file.into(),
                lineage: job.exposure.sources.clone(),
                exposure: Some(job.exposure.clone()),
                qualification_sources: Some(job.qualification_sources.clone()),
                origin: Some(RevisionOrigin::HostCommandResult {
                    actor: job.actor.clone(),
                    work: job.work.clone(),
                    invocation_id: job.invocation.clone(),
                    intent_id: id.into(),
                    terminal_evidence: serde_json::from_value(
                        payload["terminal_evidence"].clone(),
                    )?,
                }),
            }],
        },
    );
    validate_inventory(state)?;
    Ok(reference)
}

pub(super) fn require_settled(state: &State, actor: &str, work: &str) -> Result<()> {
    require(
        state
            .host_command_jobs
            .values()
            .all(|job| job.actor != actor || job.work != work || job.observation.is_some()),
        "host command needs settlement before another persona decision",
    )
}

pub(super) fn control(
    state: &State,
    actor: &str,
    work: &str,
    a: &f::Admission,
    exposure: &mut Exposure,
    context: &observability::ResourceContext<'_>,
) -> Value {
    let mut results = Vec::new();
    let mut unresolved = Vec::new();
    let mut unresolved_omitted = false;
    for (id, metadata) in own_commands::unresolved(state, actor, work) {
        let job = &state.host_command_jobs[&id];
        if !exposure_permitted(state, &job.exposure, a) {
            unresolved_omitted = true;
            continue;
        }
        extend_exposure(exposure, &job.exposure);
        unresolved.push(metadata);
    }
    let mut jobs: Vec<_> = state
        .host_command_jobs
        .iter()
        .filter(|(_, job)| {
            job.result_source.as_ref().is_some_and(|reference| {
                context.includes_result(reference, job.observation.as_deref())
            })
        })
        .collect();
    jobs.sort_by_key(|(id, job)| {
        (
            job.observation
                .as_ref()
                .and_then(|id| state.observations.get(id))
                .map_or(i64::MIN, |observation| observation.at_unix),
            *id,
        )
    });
    for (id, job) in jobs.into_iter().rev() {
        if !exposure_permitted(state, &job.exposure, a) {
            continue;
        }
        // Referenced result provenance can come from another actor or work.
        if let Some(reference) = &job.result_source {
            if !context.includes_result(reference, job.observation.as_deref()) {
                continue;
            }
            if let Ok(file) = file_reference(reference) {
                if lineage_permitted(state, std::slice::from_ref(&file), a) {
                    extend_exposure(exposure, &job.exposure);
                    exposure.sources.push(file);
                    let observation = job.observation.as_ref()
                        .and_then(|id| state.observations.get(id));
                    results.push(
                        json!({"intent":id,"invocation":job.invocation,"operation":job.operation,
                        "actor":job.actor,"work":job.work,
                        "observation":observation.map(|value| &value.id),
                        "recorded_at_unix":observation.map(|value| value.at_unix),
                        "state":job.state,"source":reference,"metadata_only":true}),
                    );
                }
            }
        }
    }
    if results.is_empty() && unresolved.is_empty() && !unresolved_omitted {
        Value::Null
    } else {
        json!({"retained_results":results,"retained_results_limit":null,
            "retained_results_included":true,
            "retained_results_truncated":false,"unresolved":unresolved,
            "unresolved_omitted":unresolved_omitted,
            "scope":"Result provenance covers exact revisions already referenced in this input, not a historical result catalogue. Recorded times identify outcome publication, not a new inspection of host files. Retained output remains an earlier capture even when selected alongside a newer result. Use native file discovery or retained-history queries for other results. Unresolved commands are your accepted operations across all work whose complete result has not been published or remains uncertain. current_work identifies this focus; switching work does not settle another command. state is the retained marker and can lag dispatch; status does not prove a live process. Working directories are recorded launch locations, not path restrictions or file ownership. Use the exact invocation to retrieve an authored command when useful; these entries supply no command or result body. Unresolved omissions identify unavailable lineage, not absence of activity. Metadata grants no replay, reservation or extra authority."})
    }
}

pub(super) fn inspect(
    records: &s::RuntimeInspection<'_, '_>,
    state: &State,
    audience: &f::Admission,
    proof: &s::DecisionRecord,
) -> Result<Value> {
    let mut results = Vec::new();
    for id in proof
        .intent_ids
        .iter()
        .filter(|id| state.host_command_jobs.contains_key(*id))
    {
        let retained = records.intent(id)?;
        let job: Job = serde_json::from_value(retained.intent.body.clone())?;
        require(
            retained.invocation_id == proof.invocation_id
                && retained.admitted_epoch == proof.accepted_epoch,
            "host command decision proof mismatch",
        )?;
        if !exposure_permitted(state, &job.exposure, audience) {
            return Ok(
                json!({"available":false,"reason":"Host command evidence is unavailable to this audience."}),
            );
        }
        let terminal = if matches!(
            retained.state,
            s::IntentState::Admitted | s::IntentState::Canceled
        ) {
            None
        } else {
            records.terminal_evidence(
                &s::EntityId::Intent(id.clone()),
                &composite_id("host-command-result", &[id]),
            )?
        };
        let roots = tools::qualifications(state, &job.qualification_sources);
        let accompaniment = if roots.is_empty() {
            None
        } else {
            let bundle = f::assemble(
                corpus(state, audience)?.as_ref(),
                &roots,
                &[],
                &[],
                audience,
                state.config.context_bytes,
                0,
                0,
            )?;
            Some(serde_json::from_str::<Value>(&attributed_context(
                state,
                &bundle.rendered_context,
                &bundle
                    .entries
                    .iter()
                    .map(|entry| entry.reference.clone())
                    .collect::<Vec<_>>(),
            )?)?)
        };
        results.push(
            json!({"intent":id,"state":retained.state,"operation":job.operation,
            "inputs":input::observed(&job)?,"directory":job.directory,"binding":job.interface,
            "result_source":state.host_command_jobs[id].result_source,"receipts":retained.history,
            "terminal":terminal,"current_required_qualifications":accompaniment,
            "reservation":records.reservation(&retained.reservation)?}),
        );
    }
    Ok(json!({"available":true,"executions":results}))
}
