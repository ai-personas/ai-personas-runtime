//! Failure recovery observations, operator controls, resume, pause, and closeout.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ContextFitFailure {
    pub(super) required_bytes: usize,
    pub(super) mandatory_bytes: usize,
    pub(super) limit_bytes: usize,
    pub(super) selection_sha256: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ProtocolCorrection {
    #[serde(rename = "close_goal_record_not_supplied_v1")]
    CloseGoalRecordNotSupplied,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum RetainedFailureContext {
    Known {
        terminal_sha256: String,
        exposure: Exposure,
    },
    #[serde(rename = "known_admitted_v1")]
    KnownAdmitted {
        terminal_sha256: String,
        request_sha256: String,
        additional_exposure: Exposure,
        diagnostic: Option<ContextFitFailure>,
    },
    #[serde(rename = "native_write_conflict_v1")]
    NativeWriteConflict {
        terminal_sha256: String,
        request_sha256: String,
        additional_exposure: Exposure,
        conflict: write_conflicts::Diagnostic,
    },
    Unknown,
    ProtocolCorrection {
        terminal_sha256: String,
        code: ProtocolCorrection,
    },
}

// Each correction retains its own exact source restrictions. Legacy markers
// grant no historical fit classification. The separate shape check can inspect
// an authenticated rejected body; raw error text is never parsed.
pub(super) fn recovery_correction_observation(
    invocation: &s::InvocationRecord,
    evidence: &s::StoredObject,
    prepared: &Prepared,
    now: i64,
) -> Result<Option<Observation>> {
    if let Some(observation) = write_conflicts::observation(invocation, evidence, prepared, now)? {
        return Ok(Some(observation));
    }
    if let Some(observation) = context_fit_recovery::observation(invocation, evidence, prepared, now)? {
        return Ok(Some(observation));
    }
    let context = invocation
        .runtime_failure_context
        .as_ref()
        .and_then(|value| serde_json::from_value::<RetainedFailureContext>(value.clone()).ok());
    let Some(RetainedFailureContext::ProtocolCorrection {
        terminal_sha256,
        code: ProtocolCorrection::CloseGoalRecordNotSupplied,
    }) = context
    else {
        return shape_recovery_observation(invocation, evidence, prepared, now);
    };
    let terminal = evidence.exact_ref()?;
    let receipt = &evidence.body["receipt"];
    let completed_for_profile = match prepared.request.profile {
        Profile::Synthetic => {
            receipt["kind"] == "synthetic_complete" && receipt["synthetic"].as_bool() == Some(true)
        }
        Profile::Direct | Profile::NonconformantResearch => {
            receipt["kind"] == "provider_complete" && receipt["synthetic"].as_bool() == Some(false)
        }
        Profile::Strict => false,
    };
    let response_bound = invocation.response_hash.as_deref().is_some_and(|hash| {
        receipt["inner_sha256"]
            .as_str()
            .or_else(|| receipt["transport_sha256"].as_str())
            == Some(hash)
    });
    let failed_detail = format!(
        "terminal:{} {}",
        terminal.sha256,
        RuntimeError::ClosureRecordNotSupplied
    );
    let failure_bound = invocation.history.iter().any(|receipt| {
        receipt.subject == s::EntityId::Invocation(invocation.id.clone())
            && receipt.status == s::ReceiptStatus::Failed
            && receipt.detail.as_deref() == Some(failed_detail.as_str())
    });
    if invocation.state != s::InvocationState::Failed
        || invocation.id != prepared.request.id
        || prepared.request.mode != Mode::Ordinary
        || evidence.kind != "runtime-terminal-transport"
        || terminal.id != terminal_id(&invocation.id)
        || terminal.revision != 1
        || terminal.sha256 != terminal_sha256
        || !completed_for_profile
        || !response_bound
        || !failure_bound
        || evidence.body["invocation_id"] != prepared.request.id
        || evidence.body["prepared_epoch"] != prepared.epoch
        || evidence.body["prompt_sha256"] != prepared.prompt_sha256
        || s::sha256_bytes(prepared.prompt.as_bytes()) != prepared.prompt_sha256
        || prepared.exposure.is_none()
    {
        return Ok(None);
    }
    Ok(Some(Observation {
        id: composite_id("protocol-correction", &[&invocation.id]),
        actor: prepared.request.persona.clone(),
        work: prepared.request.work.clone(),
        invocation: Some(invocation.id.clone()),
        kind: "protocol_correction".into(),
        at_unix: now,
        payload: json!({
            "code":ProtocolCorrection::CloseGoalRecordNotSupplied,
            "detail":"The rejected decision requested CloseGoal without its matching record in that admission's CONTROL.closure_readiness.records. No substantive operation from that rejected decision was adopted. Newly created release and delivery receipts require acceptance and supply in a fresh admission before CloseGoal. Independently judge fulfillment against the current request and accepted obligations. There is no application call, navigation or failure-context allowance to replenish. Current state bindings, authored continuation and cancellation still apply. This correction establishes neither closure nor fulfillment.",
            "scope":"static admitted-request protocol correction only",
            "response_body_supplied":false,
            "replay_authorized":false
        }),
        sources: prepared.sources.clone(),
        // Ordinary rendering rechecks this separate observation's original
        // request lineage. The private terminal/error envelope stays withheld.
        exposure: prepared.exposure.clone(),
        qualified_roots: Vec::new(),
        qualification_sources: None,
    }))
}

// A rejected complete response can be checked against the current structural
// contract without consulting private work state or exposing authored values.
// This is a new, attributed check, not a reclassification of the old failure.
fn shape_recovery_observation(
    invocation: &s::InvocationRecord,
    evidence: &s::StoredObject,
    prepared: &Prepared,
    now: i64,
) -> Result<Option<Observation>> {
    let terminal = evidence.exact_ref()?;
    let receipt = &evidence.body["receipt"];
    let Some(text) = evidence.body["response_body"]["text"].as_str() else {
        return Ok(None);
    };
    let completed = match prepared.request.profile {
        Profile::Synthetic => {
            receipt["kind"] == "synthetic_complete"
                && receipt["synthetic"].as_bool() == Some(true)
        }
        Profile::Direct | Profile::NonconformantResearch => {
            receipt["kind"] == "provider_complete"
                && receipt["synthetic"].as_bool() == Some(false)
                && receipt["attempt"]["response_completed"].as_bool() == Some(true)
                && receipt["audit"]["invocation_id"] == prepared.request.id
                && receipt["audit"]["prompt_sha256"] == prepared.prompt_sha256
        }
        Profile::Strict => false,
    };
    let failed_prefix = format!("terminal:{} ", terminal.sha256);
    let failed = invocation.history.iter().any(|record| {
        record.subject == s::EntityId::Invocation(invocation.id.clone())
            && record.status == s::ReceiptStatus::Failed
            && record.detail.as_ref()
                .is_some_and(|detail| detail.starts_with(&failed_prefix))
    });
    let response_bound = invocation.response_hash.as_deref().is_some_and(|hash| {
        receipt["inner_sha256"].as_str()
            .or_else(|| receipt["transport_sha256"].as_str()) == Some(hash)
            && s::sha256_bytes(text.as_bytes()) == hash
    });
    if invocation.state != s::InvocationState::Failed
        || invocation.id != prepared.request.id
        || prepared.request.mode != Mode::Ordinary
        || evidence.kind != "runtime-terminal-transport"
        || terminal.id != terminal_id(&invocation.id)
        || terminal.revision != 1
        || !completed
        || !failed
        || !response_bound
        || evidence.body["invocation_id"] != prepared.request.id
        || evidence.body["prepare_hash"] != invocation.prepare_hash
        || evidence.body["prepared_epoch"] != prepared.epoch
        || evidence.body["prompt_sha256"] != prepared.prompt_sha256
        || s::sha256_bytes(prepared.prompt.as_bytes()) != prepared.prompt_sha256
        || prepared.exposure.is_none()
    {
        return Ok(None);
    }
    let Err(p::ProtocolError::Shape { line, column, rule, hint }) =
        p::parse_decision(text.as_bytes())
    else {
        return Ok(None);
    };
    Ok(Some(Observation {
        id: composite_id("protocol-shape-correction", &[&invocation.id]),
        actor: prepared.request.persona.clone(),
        work: prepared.request.work.clone(),
        invocation: Some(invocation.id.clone()),
        kind: "protocol_correction".into(),
        at_unix: now,
        payload: json!({
            "code":"retained_response_shape_v1",
            "scope":"Current protocol structural check of the exact rejected response; original failure classification is unchanged.",
            "terminal":terminal,
            "shape":{"line":line,"column":column,"rule":rule,"hint":hint},
            "detail":"The retained rejected response does not match the current Decision shape. Use the supplied schema for the named section and exact variant. Allowed fields, when known, come from that schema; rejected names and authored values are not supplied. Return a complete new Decision for the fresh invocation. No operation from the rejected decision was adopted. This observation supplies no work evidence, permission, additional resources, or authorization to replay.",
            "response_body_supplied":false,"replay_authorized":false
        }),
        sources: prepared.sources.clone(),
        exposure: prepared.exposure.clone(),
        qualified_roots: Vec::new(),
        qualification_sources: None,
    }))
}

pub(super) fn failure_recovery_exposure(
    invocation: &s::InvocationRecord,
    evidence: &s::StoredObject,
    prepared: &Prepared,
) -> Result<Option<Exposure>> {
    let terminal = evidence.exact_ref()?;
    // Only local adoption rejection adds this exact terminal-bound detail.
    // Transport failures still derive exclusively from the admitted request.
    let prefix = format!("terminal:{} ", terminal.sha256);
    let adoption_failed = invocation.history.iter().any(|receipt| {
        receipt.subject == s::EntityId::Invocation(invocation.id.clone())
            && receipt.status == s::ReceiptStatus::Failed
            && receipt
                .detail
                .as_deref()
                .is_some_and(|detail| detail.starts_with(&prefix))
    });
    let completed_transport = matches!(
        evidence.body["receipt"]["kind"].as_str(),
        Some("provider_complete" | "synthetic_complete")
    );
    if !adoption_failed && !completed_transport {
        return Ok(prepared.exposure.clone());
    }
    // A historical complete response may lack even the terminal-bound failure
    // detail. Its rejection provenance is still unknown, not merely Prepared.
    Ok(retained_failure_exposure(invocation, &terminal.sha256, prepared))
}

pub(super) fn retained_failure_exposure(
    invocation: &s::InvocationRecord,
    terminal_sha: &str,
    prepared: &Prepared,
) -> Option<Exposure> {
    match invocation.runtime_failure_context.as_ref()
        .and_then(|value| serde_json::from_value::<RetainedFailureContext>(value.clone()).ok())
    {
        Some(RetainedFailureContext::Known {
            terminal_sha256,
            exposure,
        }) if terminal_sha256 == terminal_sha => Some(exposure),
        Some(RetainedFailureContext::KnownAdmitted {
            terminal_sha256, request_sha256, additional_exposure, ..
        }) | Some(RetainedFailureContext::NativeWriteConflict {
            terminal_sha256, request_sha256, additional_exposure, ..
        }) if terminal_sha256 == terminal_sha
            && prepared.request.id == invocation.id
            && invocation.request.as_ref().and_then(|request| digest(request).ok())
                .as_deref() == Some(request_sha256.as_str()) => {
                let mut exposure = prepared.exposure.clone()?;
                extend_exposure(&mut exposure, &additional_exposure);
                Some(exposure)
            },
        // Missing legacy provenance is unknown; never substitute Prepared.
        _ => None,
    }
}

/// Explicit trusted-host closeout access. This handle exposes no preparation,
/// resume, adoption, or general state-inspection API. Authority comes from the
/// host selecting this interface, never from serialized state or model output.
/// Reads spend Closeout navigation. Pause/ending fill finite control journals
/// prepaid from the same controlling account before ordinary work growth.
/// Freeze permits only these exact host transitions and existing terminal duties.
pub struct CloseoutRuntime {
    pub(super) runtime: Runtime,
}

impl CloseoutRuntime {
    pub fn terminal_evidence(&mut self, id: &str) -> Result<s::StoredObject> {
        self.runtime.terminal_evidence(id)
    }
    pub fn acknowledge_complete_rejection(
        &mut self,
        operator: &str,
        id: &str,
        reference: s::ObjectRef,
    ) -> Result<()> {
        self.runtime
            .acknowledge_complete_rejection(operator, id, reference)
    }
    pub fn pause(&mut self, operator: &str, work: &str, reason: &str) -> Result<()> {
        self.runtime
            .pause_in_class(operator, work, reason, s::BudgetClass::Closeout)
    }
    pub fn pause_persona(&mut self, operator: &str, persona: &str, reason: &str) -> Result<()> {
        self.runtime.apply_runtime_control(s::RuntimeControl {
            operator: operator.into(), work: persona.into(), reason: reason.into(),
            action: s::RuntimeControlAction::PersonaPause,
        }, s::BudgetClass::Closeout)
    }
    pub fn quarantine_persona(&mut self, operator: &str, persona: &str, reason: &str) -> Result<()> {
        self.runtime.apply_runtime_control(s::RuntimeControl {
            operator: operator.into(), work: persona.into(), reason: reason.into(),
            action: s::RuntimeControlAction::PersonaQuarantine,
        }, s::BudgetClass::Closeout)
    }
    pub fn closeout(
        &mut self,
        operator: &str,
        work: &str,
        canceled: bool,
        reason: &str,
    ) -> Result<()> {
        self.runtime
            .closeout_in_class(operator, work, canceled, reason, s::BudgetClass::Closeout)
    }
    /// Host accounting diagnostics, with no application-state forwarding.
    pub fn ledger(&self) -> Result<s::LedgerReport> {
        self.runtime.ledger()
    }
}

impl Runtime {
    /// Recovery is an explicit operator action. Uncertain transports cannot be
    /// discarded or replayed through this method. It creates no attempts or budget.
    /// Targeted resumption never lifts a work-wide pause. A supported legacy
    /// completion transition retains history and rechecks finite control capacity;
    /// reopening and stale local decision abandonment are atomic.
    pub fn resume(&mut self, operator: &str, persona: &str, work: &str) -> Result<()> {
        self.resume_with_initial(operator, persona, work, None, None)
    }
    /// Lift an explicitly paused work-wide control without changing persona
    /// permissions, recovering invocations, or supplying resources. Individual
    /// stops still need targeted reconsideration; retained routes are rechecked.
    pub fn resume_work(&mut self, operator: &str, work: &str) -> Result<()> {
        identity(operator)?;
        if self.store.ledger()?.frozen {
            return Err(s::StoreError::Frozen.into());
        }
        let (old, mut state) = self.load()?;
        need_proposals::check_work(self, &state, work, unix_now()?)?;
        resume_work_state(&mut state, operator, work)?;
        self.store.trusted_host().commit_runtime_resume(
            &old.exact_ref()?,
            state_object(&old, &state)?,
            work,
            None,
        )?;
        Ok(())
    }
    pub(super) fn resume_with_initial(
        &mut self,
        operator: &str,
        persona: &str,
        work: &str,
        initial: Option<&str>,
        failed_attempt_ack: Option<&s::ObjectRef>,
    ) -> Result<()> {
        identity(operator)?;
        // Refuse before abandoning any old decision or changing its usage hold.
        if self.store.ledger()?.frozen {
            return Err(s::StoreError::Frozen.into());
        }
        let (old, mut state) = self.load()?;
        if let Err(error) = need_proposals::check_work(self, &state, work, unix_now()?) {
            if initial.is_none()
                && failed_attempt_ack.is_none()
                && need_proposals::bound(&state, work)
            {
                launch::intake_delegation::authorize_episode_inspection(self, &state, operator)?;
                let actor = state
                    .personas
                    .get(persona)
                    .ok_or_else(|| held("persona absent"))?;
                if let Some(id) = actor.active_invocation.as_deref() {
                    let invocation = self.store.invocation(id)?;
                    let prepared = decode_prepared(&invocation)?;
                    require(
                        prepared.request.id == id
                            && prepared.request.persona == persona
                            && prepared.request.work == work
                            && prepared.intake_episode.is_some()
                            && prepared.intake_episode == need_proposals::reference(&state, work),
                        "retirement targets a different admitted episode lease",
                    )?;
                    if matches!(
                        invocation.state,
                        s::InvocationState::Prepared
                            | s::InvocationState::Responded
                            | s::InvocationState::Failed
                    ) {
                        // Store rechecks the exact head, invocation and terminal
                        // disposition. It clears only this pointer and preserves
                        // all board state, authored Stop, holds and route flags.
                        self.store.trusted_host().retire_runtime_episode_lease(
                            &old.exact_ref()?,
                            &invocation,
                            operator,
                        )?;
                        if self
                            .synthetic_owner
                            .as_ref()
                            .is_some_and(|(owned, _)| owned == id)
                        {
                            self.synthetic_owner = None;
                        }
                        // Result<()> must not let the CLI emit successful resume.
                        return Err(RuntimeError::EpisodeLeaseRetired {
                            invocation_id: id.to_owned(),
                        });
                    }
                }
            }
            return Err(error);
        }
        lifecycle::require_active(&state, persona)?;
        require(
            !matches!(
                state.board.work(&w::WorkId(work.into()))?.phase,
                w::Phase::Paused { .. }
            ),
            "targeted resume cannot lift a work-wide pause; explicit resume-work is required first",
        )?;
        let held_recovery =
            self.check_failed_attempt_resume(&state, persona, work, initial, failed_attempt_ack)?;
        if let Some(id) = initial {
            launch::authorize_initial(self, &mut state, persona, work, id)?;
        }
        let active = state
            .personas
            .get(persona)
            .ok_or_else(|| held("persona absent"))?
            .active_invocation
            .clone();
        let mut recovery = held_recovery;
        if let Some(id) = active {
            let invocation = match self.store.invocation(&id) {
                Ok(inv) => Some(inv),
                Err(s::StoreError::Missing(_)) => None,
                Err(error) => return Err(error.into()),
            };
            recovery = Some((id.clone(), invocation.clone()));
            if let Some(inv) = invocation {
                let prepared = decode_prepared(&inv)?;
                require(
                    prepared.request.persona == persona && prepared.request.work == work,
                    "recovery targets a different admitted work",
                )?;
                match inv.state {
                    s::InvocationState::Uncertain | s::InvocationState::Dispatched => return Err(held("unresolved transport requires authenticated reconciliation; resume grants no replay")),
                    s::InvocationState::Failed => {
                        let terminal = self.terminal_evidence(&id);
                        if prepared.request.profile != Profile::Synthetic {
                            let evidence = terminal.as_ref().map_err(|_| held("live failure lacks recoverable terminal evidence"))?;
                            require(matches!(evidence.body["receipt"]["kind"].as_str(),
                                Some("provider_complete" | "provider_prelaunch_rejection")),
                                "provider outcome remains uncertain; resume cannot authorize another attempt")?;
                        }
                        if let Ok(evidence) = terminal {
                            rejected_continuation::record_explicit_recovery(
                                &mut state, operator, &inv, &prepared, &evidence, unix_now()?,
                            )?;
                        }
                    }
                    // Abandonment of Prepared/Responded records is staged in
                    // the final Store transaction, alongside the reopened state.
                    s::InvocationState::Prepared
                    | s::InvocationState::Responded
                    | s::InvocationState::Adopted => (),
                }
            }
        }
        if initial.is_none()
            && matches!(
                state.board.work(&w::WorkId(work.into()))?.phase,
                w::Phase::Completed { .. }
            )
        {
            // Legacy completion ended every board participant. Reopening must
            // not resurrect a peer through old runtime permits/continuations.
            for participant in state.personas.values_mut() {
                if let Some(focus) = participant.focus.get_mut(work) {
                    focus.permit = false;
                    focus.ordinary_continuation = false;
                    focus.explicit_resume_permit = false;
                }
            }
        }
        resume_participant_state(
            &mut state,
            operator,
            persona,
            work,
            initial.is_none(),
            failed_attempt_ack,
        )?;
        let release_synthetic_owner = recovery.as_ref().is_some_and(|(id, invocation)| {
            invocation.is_some()
                && self
                    .synthetic_owner
                    .as_ref()
                    .is_some_and(|(owned, _)| owned == id)
        });
        self.store.trusted_host().commit_runtime_resume(
            &old.exact_ref()?,
            state_object(&old, &state)?,
            work,
            recovery,
        )?;
        // Release only the matching owner after the complete recovery commits.
        if release_synthetic_owner {
            self.synthetic_owner = None;
        }
        Ok(())
    }
    pub fn closeout(
        &mut self,
        operator: &str,
        work: &str,
        canceled: bool,
        reason: &str,
    ) -> Result<()> {
        self.closeout_in_class(operator, work, canceled, reason, s::BudgetClass::Ordinary)
    }
    pub(super) fn closeout_in_class(
        &mut self,
        operator: &str,
        work: &str,
        canceled: bool,
        reason: &str,
        class: s::BudgetClass,
    ) -> Result<()> {
        identity(operator)?;
        text(reason, 4096)?;
        self.apply_runtime_control(
            s::RuntimeControl {
                operator: operator.into(),
                work: work.into(),
                reason: reason.into(),
                action: if canceled {
                    s::RuntimeControlAction::Canceled
                } else {
                    s::RuntimeControlAction::Unfinished
                },
            },
            class,
        )
    }
    pub fn pause(&mut self, operator: &str, work: &str, reason: &str) -> Result<()> {
        self.pause_in_class(operator, work, reason, s::BudgetClass::Ordinary)
    }
    pub(super) fn pause_in_class(
        &mut self,
        operator: &str,
        work: &str,
        reason: &str,
        class: s::BudgetClass,
    ) -> Result<()> {
        identity(operator)?;
        text(reason, 4096)?;
        self.apply_runtime_control(
            s::RuntimeControl {
                operator: operator.into(),
                work: work.into(),
                reason: reason.into(),
                action: s::RuntimeControlAction::Pause,
            },
            class,
        )
    }
    pub(super) fn apply_runtime_control(
        &mut self,
        control: s::RuntimeControl,
        class: s::BudgetClass,
    ) -> Result<()> {
        identity(&control.operator)?;
        identity(&control.work)?;
        text(&control.reason, 4096)?;
        if class == s::BudgetClass::Closeout {
            let request = self
                .store
                .trusted_host()
                .current_runtime_control_request(control)?;
            self.store
                .trusted_host()
                .commit_current_runtime_control(request)?;
        } else {
            let (old, _) = self.load()?;
            let next = runtime_control_object(&old, &control)?;
            self.store.compare_and_swap(Some(old.revision), next)?;
        }
        Ok(())
    }
    /// Human testimony is explicitly HumanJudgment, never an invented check result.
    pub fn record_human_evidence(
        &mut self,
        operator: &str,
        work: &str,
        id: &str,
        body: &str,
        artifacts: Vec<ArtifactKey>,
        outcomes: BTreeSet<String>,
    ) -> Result<()> {
        identity(operator)?;
        identity(id)?;
        text(body, 16_384)?;
        let (old, mut state) = self.load()?;
        let native = artifacts
            .iter()
            .map(ArtifactKey::native)
            .collect::<Result<BTreeSet<_>>>()?;
        let mut evidence_exposure = work_exposure(&state, work)?;
        let meta = state
            .work_meta
            .get(work)
            .ok_or_else(|| held("work metadata absent"))?;
        require(
            !meta.human_evidence.contains_key(id),
            "human evidence identity conflict",
        )?;
        for artifact in &artifacts {
            let subject = meta
                .artifact_sources
                .get(&digest(artifact)?)
                .ok_or_else(|| held("human evidence artifact binding absent"))?;
            evidence_exposure.sources.push(file_reference(subject)?);
        }
        let current = state.board.work(&w::WorkId(work.into()))?;
        let criteria = outcomes
            .iter()
            .map(|id| {
                current
                    .mandate()
                    .outcomes
                    .get(&w::OutcomeId(id.clone()))
                    .map(|o| o.criterion.clone())
                    .ok_or_else(|| held("unknown evidence criterion"))
            })
            .collect::<Result<_>>()?;
        let evidence = json!({"operator":operator,"text":body,"artifacts":artifacts,"outcomes":outcomes,
            "source":"human_judgment","semantic_truth_verified_by_runtime":false});
        let exact = w::ExactRef::new(
            format!("human-evidence/{work}/{id}"),
            1,
            &serde_json::to_vec(&evidence)?,
        );
        observe(
            &mut state,
            operator,
            work,
            w::RuntimeRight::Observation,
            w::RuntimeOperation::Evidence(w::EvidenceRecord {
                id: w::RecordId(id.into()),
                exact,
                source: w::SourceKind::HumanJudgment,
                availability: w::Availability::Available,
                artifacts: native,
                criteria,
            }),
        )?;
        let meta = state
            .work_meta
            .get_mut(work)
            .ok_or_else(|| held("work metadata absent"))?;
        meta.human_evidence.insert(id.into(), evidence);
        meta.exposure = Some(evidence_exposure);
        self.save(&old, &state)?;
        Ok(())
    }
    pub fn inbox(&mut self, recipient: &str, work: &str) -> Result<Vec<Message>> {
        Ok(self
            .snapshot()?
            .messages
            .into_values()
            .filter(|m| m.recipient == recipient && m.work == work)
            .collect())
    }
}

/// New commands bind the actual target work version, independently of changes
/// to the global head caused by other works. Existing requests retain their IDs.
pub(crate) fn runtime_control_id(
    current: &s::StoredObject,
    control: &s::RuntimeControl,
) -> s::Result<String> {
    if control.is_persona() {
        return lifecycle::control_id(current, control)
            .map_err(|error| s::StoreError::Invalid(error.to_string()));
    }
    let version: w::Version = serde_json::from_value(
        current.body["board"]["works"][control.work.as_str()]["version"].clone(),
    )?;
    Ok(format!(
        "control:{}",
        s::sha256_bytes(&serde_json::to_vec(&(
            "runtime-control-v2",
            control,
            version
        ),)?)
    ))
}

/// Phase attribution retains the exact version at which this control happened.
/// Other observations may advance a work or global revision without replacing
/// that phase. Resume or a later pause cannot match the old attributed phase.
pub(crate) fn runtime_control_is_current(
    current: &s::StoredObject,
    recorded: &s::StoredObject,
    control: &s::RuntimeControl,
) -> s::Result<bool> {
    if control.is_persona() {
        return lifecycle::control_is_current(current, recorded, control)
            .map_err(|error| s::StoreError::Invalid(error.to_string()));
    }
    let phase: w::Phase = serde_json::from_value(
        current.body["board"]["works"][control.work.as_str()]["phase"].clone(),
    )?;
    let recorded_phase: w::Phase = serde_json::from_value(
        recorded.body["board"]["works"][control.work.as_str()]["phase"].clone(),
    )?;
    Ok(matches!(
        (&phase, control.action),
        (w::Phase::Paused { .. }, s::RuntimeControlAction::Pause)
            | (
                w::Phase::Ended {
                    kind: w::EndingKind::Canceled,
                    ..
                },
                s::RuntimeControlAction::Canceled
            )
            | (
                w::Phase::Ended {
                    kind: w::EndingKind::Unfinished,
                    ..
                },
                s::RuntimeControlAction::Unfinished
            )
    ) && phase == recorded_phase)
}

/// Stop authorization needs current configuration and work authority, not a
/// decoded history of sources, messages or observations. This narrow read grants
/// no inference, resume or repair capability; the control transition validates
/// its own work fields and preserves the complete remaining stored body.
pub(crate) fn runtime_control_configuration(object: &s::StoredObject) -> Result<Config> {
    require(
        object.id == STATE_ID && object.kind == "runtime-state" && object.body["format"] == 1,
        "runtime control subject",
    )?;
    let config = Config::deserialize(&object.body["config"])?;
    config.validate()?;
    Ok(config)
}

/// Structural control requirements, not semantic judgment. Both controls are
/// required for open work; paused work still needs an ending.
pub(crate) fn runtime_control_requirements(
    object: &s::StoredObject,
) -> s::Result<Vec<s::RuntimeControlRequirement>> {
    let result = (|| -> Result<_> {
        require(
            object.id == STATE_ID && object.kind == "runtime-state" && object.body["format"] == 1,
            "runtime control subject",
        )?;
        let works = object
            .body
            .pointer("/board/works")
            .and_then(Value::as_object)
            .ok_or_else(|| held("work board unavailable"))?;
        require(
            object.body["personas"].is_object(),
            "persona state unavailable",
        )?;
        let metadata = object.body["work_meta"]
            .as_object()
            .ok_or_else(|| held("work metadata unavailable"))?;
        require(
            object.body["operator_events"].is_array(),
            "operator history unavailable",
        )?;
        let mut requirements = works
            .iter()
            .map(|(id, work)| {
                identity(id)?;
                require(
                    metadata.contains_key(id),
                    "work resource account unavailable",
                )?;
                let phase: w::Phase = serde_json::from_value(work["phase"].clone())?;
                let pause = matches!(phase, w::Phase::Open);
                let ending = matches!(phase, w::Phase::Open | w::Phase::Paused { .. });
                require(
                    work["participants"].is_object(),
                    "participant state unavailable",
                )?;
                if ending {
                    let revision = work["current_mandate"]
                        .as_u64()
                        .ok_or_else(|| held("current mandate unavailable"))?;
                    require(
                        work["mandates"]
                            .get(revision.to_string())
                            .and_then(|mandate| mandate.get("authority"))
                            .is_some(),
                        "current authority unavailable",
                    )?;
                }
                Ok(s::RuntimeControlRequirement {
                    work: id.clone(),
                    pause,
                    ending,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        requirements.extend(lifecycle::requirements(object)?);
        Ok(requirements)
    })();
    result.map_err(|error| s::StoreError::Invalid(error.to_string()))
}

/// Construct the entire allowed host delta from current state. In particular,
/// preserve unknown extension fields byte-for-value rather than reserializing a
/// partial State inventory. No request, allowance, source, receipt, selection,
/// observation, accepted responsibility or unrelated work is rewritten.
pub(crate) fn runtime_control_object(
    old: &s::StoredObject,
    control: &s::RuntimeControl,
) -> s::Result<s::StoredObject> {
    let result = (|| -> Result<_> {
        runtime_control_requirements(old)?;
        if control.is_persona() {
            return lifecycle::control_object(old, control);
        }
        identity(&control.operator)?;
        identity(&control.work)?;
        text(&control.reason, 4096)?;
        let mut board: w::WorkBoard = serde_json::from_value(old.body["board"].clone())?;
        let wid = w::WorkId(control.work.clone());
        let current = board.work(&wid)?.clone();
        let context = w::RuntimeContext::from_runtime(
            wid.clone(),
            current.version,
            current.mandate().authority.clone(),
            w::Origin::Human(control.operator.clone()),
            w::RuntimeRight::Governance,
        );
        let ending = control.action != s::RuntimeControlAction::Pause;
        let operation = match control.action {
            s::RuntimeControlAction::Pause => w::RuntimeOperation::Pause {
                reason: control.reason.clone(),
            },
            s::RuntimeControlAction::Canceled | s::RuntimeControlAction::Unfinished => {
                w::RuntimeOperation::End {
                    kind: if control.action == s::RuntimeControlAction::Canceled {
                        w::EndingKind::Canceled
                    } else {
                        w::EndingKind::Unfinished
                    },
                    reason: control.reason.clone(),
                }
            }
            s::RuntimeControlAction::PersonaPause | s::RuntimeControlAction::PersonaQuarantine => {
                return Err(held("persona control cannot change work phase"));
            }
        };
        board.observe(&context, operation)?;
        let changed = board.work(&wid)?;
        let mut next = old.clone();
        next.revision = increment(old.revision)?;
        let work = &mut next.body["board"]["works"][control.work.as_str()];
        work["phase"] = serde_json::to_value(&changed.phase)?;
        work["version"] = serde_json::to_value(changed.version)?;
        if ending {
            for (id, participant) in &changed.participants {
                work["participants"][id.0.as_str()]["continuation"] =
                    serde_json::to_value(&participant.continuation)?;
                work["participants"][id.0.as_str()]["wake"] =
                    serde_json::to_value(&participant.wake)?;
            }
        }
        for persona in next.body["personas"]
            .as_object_mut()
            .ok_or_else(|| held("persona state unavailable"))?
            .values_mut()
        {
            if let Some(focus) = persona
                .get_mut("focus")
                .and_then(Value::as_object_mut)
                .and_then(|focus| focus.get_mut(&control.work))
            {
                require(
                    focus.get("permit").is_some_and(Value::is_boolean),
                    "focus permit unavailable",
                )?;
                focus["permit"] = json!(false);
                focus
                    .as_object_mut()
                    .unwrap()
                    .remove("explicit_resume_permit");
            }
        }
        next.body["operator_events"]
            .as_array_mut()
            .ok_or_else(|| held("operator history unavailable"))?
            .push(json!({
                "kind":if ending { "closeout" } else { "pause" },
                "operator":control.operator,"work":control.work,"reason":control.reason,
                "disposition":control.action,"prior_work_version":current.version,
                "authority":current.mandate().authority,"goal_completed":false,
                "remaining_maintenance":if ending { "unresolved_at_work_end" } else { "unchanged" },
                "resolves_maintenance":false,"persona_judgment_inferred":false
            }));
        Ok(next)
    })();
    result.map_err(|error| s::StoreError::Invalid(error.to_string()))
}

/// Common targeted-resume transition after the caller has checked current
/// authority, work controls, invocation disposition and any recovery evidence.
pub(super) fn resume_participant_state(
    state: &mut State,
    operator: &str,
    persona: &str,
    work: &str,
    explicit: bool,
    failed_attempt_ack: Option<&s::ObjectRef>,
) -> Result<()> {
    lifecycle::require_active(state, persona)?;
    observe(
        state,
        operator,
        work,
        w::RuntimeRight::Governance,
        w::RuntimeOperation::ResumeParticipant {
            persona: w::PersonaId(persona.into()),
        },
    )?;
    let persona_state = state
        .personas
        .get_mut(persona)
        .ok_or_else(|| held("persona absent"))?;
    if failed_attempt_ack.is_some() {
        failed_attempt::halt_routes(persona_state);
        persona_state.failed_attempt_hold = None;
    }
    persona_state.active_invocation = None;
    persona_state.owner_epoch = increment(persona_state.owner_epoch)?;
    let focus = persona_state
        .focus
        .get_mut(work)
        .ok_or_else(|| held("work focus absent"))?;
    focus.permit = true;
    // Initial-character handover grants no ended-participant exception.
    focus.explicit_resume_permit = explicit;
    state.operator_events.push(
        json!({"kind":"explicit_resume","operator":operator,"persona":persona,"work":work,
            "failed_attempt_acknowledgment":failed_attempt_ack,"remote_outcome_reconciled":false}),
    );
    Ok(())
}

pub(super) fn resume_work_state(state: &mut State, operator: &str, work: &str) -> Result<()> {
    require(matches!(state.board.work(&w::WorkId(work.into()))?.phase, w::Phase::Paused { .. }),
        "work-wide resume requires an explicitly paused work")?;
    observe(state, operator, work, w::RuntimeRight::Governance, w::RuntimeOperation::Resume)?;
    state.operator_events.push(json!({
        "kind":"explicit_work_resume","operator":operator,"work":work,
        "persona_permissions_changed":false,"invocations_recovered":false,"budget_reset":false
    }));
    Ok(())
}

