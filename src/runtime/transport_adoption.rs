//! Invocation preparation, response adoption, transport completion, and provider steps.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectKind {
    Http,
    Host,
    Compute,
}

impl Runtime {
    pub fn prepare(&mut self, request: PrepareRequest, now: i64) -> Result<Prepared> {
        self.prepare_with(request, now, |_| Ok(None))
    }
    fn prepare_with(
        &mut self,
        request: PrepareRequest,
        now: i64,
        hook: impl FnOnce(&Prepared) -> Result<Option<Value>>,
    ) -> Result<Prepared> {
        self.prepare_with_scheduler(request, now, hook, None)
    }
    pub(super) fn prepare_with_scheduler(
        &mut self,
        request: PrepareRequest,
        now: i64,
        hook: impl FnOnce(&Prepared) -> Result<Option<Value>>,
        scheduler: Option<SchedulerAdmission>,
    ) -> Result<Prepared> {
        self.prepare_with_scheduler_and_intake(request, now, hook, scheduler, None, &BTreeSet::new(), None)
    }
    pub(super) fn prepare_with_scheduler_and_intake(
        &mut self,
        request: PrepareRequest,
        now: i64,
        hook: impl FnOnce(&Prepared) -> Result<Option<Value>>,
        scheduler: Option<SchedulerAdmission>,
        intake_selection: Option<p::need::GrantReference>,
        owned: &BTreeSet<String>,
        transport_profile: Option<&str>,
    ) -> Result<Prepared> {
        require(
            request.mode == Mode::Ordinary,
            "selection-repair mode is retired; use an ordinary decision with its chosen context",
        )?;
        if let Some(selection) = &intake_selection {
            selection.validate()?;
        }
        identity(&request.id)?;
        identity(&request.persona)?;
        identity(&request.work)?;
        if self.store.ledger()?.frozen {
            return Err(s::StoreError::Frozen.into());
        }
        if request.profile == Profile::Strict {
            return Err(RuntimeError::NotReady(
                "strict remote context, token and cost guarantees are not established".into(),
            ));
        }
        if request.profile == Profile::NonconformantResearch {
            return Err(RuntimeError::NotReady(
                "legacy CLI research dispatch was removed; explicitly configure the direct profile without resetting retained state".into(),
            ));
        }
        match self.store.invocation(&request.id) {
            Ok(existing) => {
                require(
                    scheduler.is_none(),
                    "scheduler cannot replay an existing invocation",
                )?;
                let prepared = decode_prepared(&existing)?;
                require(
                    prepared.request == request
                        && intake_selection.as_ref().is_none_or(|selection| {
                            prepared.intake_episode.as_ref() == Some(selection)
                        }),
                    "invocation identity/content conflict",
                )?;
                return Ok(prepared);
            }
            Err(s::StoreError::Missing(_)) => (),
            Err(e) => return Err(e.into()),
        }
        let mut start_epoch = self.store.epoch()?;
        let (mut old, mut state) = self.load()?;
        lifecycle::require_active(&state, &request.persona)?;
        if let Some(admission) = &scheduler {
            require(
                old.exact_ref()? == admission.expected_state,
                "runtime state changed after scheduler consideration",
            )?;
            require(
                active_invocations(&state).is_empty(),
                "scheduler requires an available global invocation slot",
            )?;
            require(
                request.profile == Profile::Synthetic && request.mode == Mode::Ordinary,
                "scheduler supports local ordinary synthetic preparation only",
            )?;
            require(
                runtime_opportunity(
                    &state,
                    &w::WorkId(request.work.clone()),
                    &w::PersonaId(request.persona.clone()),
                    u64::try_from(now).map_err(|_| invalid("negative scheduler time"))?,
                )
                .is_some(),
                "scheduler opportunity is no longer eligible",
            )?;
        }
        optional_activity::require_current(&state, &request.work, &request.persona, now)?;
        tools::require_settled(&state, &request.persona, &request.work)?;
        http_tools::require_settled(&state, &request.persona, &request.work)?;
        host_tools::require_settled(&state, &request.persona, &request.work)?;
        require(state.work_meta.contains_key(&request.work), "work metadata absent")?;
        let persona = state
            .personas
            .get(&request.persona)
            .ok_or_else(|| held("persona absent"))?;
        require(
            persona.active_invocation.is_none() && persona.failed_attempt_hold.is_none(),
            "persona has a current invocation or an acknowledged failed-attempt hold",
        )?;
        require(
            continuation_permit(&state, &request.persona, &request.work, now)
                || ordinary_opportunity(&state, &request.persona, &request.work, now),
            "explicit resume or currently eligible accepted ordinary continuation required",
        )?;
        let work = state.board.work(&w::WorkId(request.work.clone()))?;
        require(matches!(work.phase, w::Phase::Open), "work is not open")?;
        require(
            work.participants
                .contains_key(&w::PersonaId(request.persona.clone())),
            "no work invitation or accepted responsibility",
        )?;
        let work_version = work.version;
        // Capture this admission's trigger before episode debits or continuation
        // consumption can make the next admission ineligible.
        let admitted_opportunity = runtime_opportunity(
            &state,
            &w::WorkId(request.work.clone()),
            &w::PersonaId(request.persona.clone()),
            u64::try_from(now).map_err(|_| invalid("negative work time"))?,
        );
        let episode_admission =
            need_proposals::attach(self, &mut state, &request, intake_selection.as_ref(), now)?;
        let navigation = if episode_admission {
            require(
                self.invocation_leases_owned(&state, owned)?,
                "unfinished invocation requires its episode coordinator",
            )?;
            let navigation = need_proposals::debit_preparation(&mut state, &request, now)?;
            // Account the aggregate episode and work, and register the launch
            // step, before rendering or provider preparation. Later failure
            // does not erase that actual charge. The actual
            // invocation still receives exactly one ordinary Store reservation.
            let (receipt, charged_object) = launch::intake_delegation::commit_episode_preparation(
                self, &old, &state, &request, now, owned,
            )?;
            require(
                receipt.epoch == increment(start_epoch)?,
                "concurrent episode preparation transition",
            )?;
            old = std::sync::Arc::new(charged_object);
            start_epoch = receipt.epoch;
            navigation
        } else {
            allocate_navigation(
                &mut state
                    .work_meta
                    .get_mut(&request.work)
                    .unwrap()
                    .navigation_left,
                state.config.navigation_per_call,
            )
        };
        let unadmitted = state.clone();
        // The previous admitted call consumed next_call lifetimes even if its
        // response was rejected. Derive a witness only for that exact expiry
        // subset before rendering the prospective call on the same work.
        // Keep unadmitted unchanged: failed preparation may record its existing
        // overflow diagnostic, but cannot commit a fit or ownership transition.
        let persona = state.personas.get_mut(&request.persona).unwrap();
        launch::persona_birth::charge_initialization(persona)?;
        let focus = persona.focus.get_mut(&request.work).unwrap();
        carry_expiry_witness(focus, persona.character.as_ref().map(|c| c.revision.as_str()))?;
        focus.work_admission_serial = increment(focus.work_admission_serial)?;
        let work_admission_serial = focus.work_admission_serial;
        persona.owner_epoch = increment(persona.owner_epoch)?;
        persona.admission_serial = increment(persona.admission_serial)?;
        persona.active_invocation = Some(request.id.clone());
        let focus = persona.focus.get_mut(&request.work).unwrap();
        let explicit_resume_at_admission = focus.permit && focus.explicit_resume_permit;
        // An invitation or explicit reconsideration remains pending until a decision is
        // accepted. The active invocation still owns the only admission slot;
        // a definite local rejection may retire it without losing that route.
        // A failed attempt must not restore an older authored Stop while the
        // requester is still waiting for the resumed persona's actual judgment.
        focus.permit = explicit_resume_at_admission || (focus.permit
            && focus.continuation.is_none() && focus.authored_continuation.is_none());
        focus.explicit_resume_permit = explicit_resume_at_admission;
        // A timed reconsideration remains pending until an ordinary decision
        // adopts its replacement continuation. The active invocation owns the
        // only slot while inference is unresolved. A bound rejected response
        // can then retire without losing this unfinished authored opportunity;
        // it neither repeats an adopted decision nor rearms an expired permit.
        let owner_epoch = persona.owner_epoch;
        let admission_serial = persona.admission_serial;
        let character_revision = persona.character.as_ref().map(|c| c.revision.clone());
        if !episode_admission {
            let meta = state.work_meta.get_mut(&request.work).unwrap();
            meta.attempts_left = meta.attempts_left.saturating_sub(1);
        }
        optional_activity::record_admission(&mut state, &request, now)?;
        let epoch = increment(start_epoch)?;
        let launch_step_allowance = launch::step_accounting::capture(self, &request)?;
        let history_material = history::records::Material::pending(
            &mut self.store,
            &state,
            &request.persona,
            &request.work,
            now,
        );
        let rendering = phase_timing::measure("runtime.render_preparation", || render_with_history(
            &state,
            &history_material,
            &request.persona,
            &request.work,
            &request.id,
            epoch,
            now,
            true,
            Some(navigation),
            launch_step_allowance.as_ref(),
            transport_profile,
        ));
        let rendered = match rendering {
            Ok(rendered) => rendered,
            Err(error) => {
                // Retain the actual host diagnostic and allocated navigation,
                // never the tentative ownership or attempt deductions.
                let mut failed = unadmitted;
                let focus = failed
                    .personas
                    .get_mut(&request.persona)
                    .unwrap()
                    .focus
                    .get_mut(&request.work)
                    .unwrap();
                focus.repair_trigger = overflow_trigger(
                    &state.personas[&request.persona].focus[&request.work],
                    &error,
                );
                self.save(&old, &failed)?;
                return Err(error);
            }
        };
        state
            .personas
            .get_mut(&request.persona)
            .unwrap()
            .focus
            .get_mut(&request.work)
            .unwrap()
            .repair_trigger = None;
        if let Some(w::Opportunity {
            cause: w::OpportunityCause::Event(key),
            ..
        }) = admitted_opportunity
        {
            require(
                event_observation_id(&state, &request.work, &request.persona, &key)
                    .is_some_and(|id| rendered.observations.contains(id)),
                "event opportunity lacks an actually supplied permitted payload",
            )?;
        }
        let persona = &state.personas[&request.persona];
        let mut prepared = Prepared {
            computation_interfaces: rendered.computation_interfaces,
            http_fetch_interfaces: rendered.http_fetch_interfaces,
            host_command_interface: rendered.host_command_interface,
            request: request.clone(),
            launch_step_allowance,
            epoch,
            decision_scope: None,
            runtime_control_event_cursor: Some(state.operator_events.len()),
            owner_epoch,
            work_version,
            character_revision,
            explicit_resume_at_admission,
            admission_serial,
            work_admission_serial,
            at_unix: now,
            destination: persona.seed.destination.clone(),
            audience: persona.seed.audience.clone(),
            requested_model: persona.seed.requested_model.clone(),
            requested_effort: persona.seed.requested_effort.clone(),
            prompt_sha256: s::sha256_bytes(rendered.prompt.as_bytes()),
            prompt: rendered.prompt,
            reusable_prefix_bytes: Some(rendered.reusable_prefix_bytes),
            input_history: rendered.input_history,
            images: rendered.images,
            prompt_encoding: rendered.prompt_encoding,
            output_schema: persona_output_schema(persona.character.is_none(), rendered.need_interface.is_some()),
            reconsideration_interface: persona.character.is_some()
                .then(|| RECONSIDERATION_INTERFACE.into()),
            history_records_interface: persona.character.is_some()
                .then(|| history::records::INTERFACE.into()),
            work_interface: rendered.work_interface,
            input_file_choices: rendered.input_file_choices,
            input_history_choices: rendered.input_history_choices,
            need_interface: rendered.need_interface,
            intake_episode: need_proposals::reference(&state, &request.work),
            assembled_bytes_with_reserve: rendered.total,
            sources: rendered.sources,
            supplied_observations: rendered.observations,
            pending_observations_at_admission: (request.profile == Profile::Direct
                && request.mode == Mode::Ordinary)
                .then(|| {
                    persona.focus[&request.work]
                        .pending_observations
                        .iter()
                        .cloned()
                        .collect()
                }),
            navigation,
            repair_read_references: rendered.repair_reads,
            provider_preparation: None,
            planning_once: true,
            terminal_response_bytes: Some(state.config.response_bytes),
            exposure: Some(rendered.exposure),
            bundle_roots: Some(rendered.roots),
        };
        // Verify the complete shared-body representation before reserving or
        // dispatching it. Validation and inspection must recover the same text.
        if prepared.prompt_encoding.is_some() || !prepared.input_file_choices.is_empty()
            || !prepared.input_history_choices.is_empty() {
            let decoded = request_context::decode(&prepared)?;
            input_files::validate_control(&prepared, &decoded.control)?;
            history::input::validate_control(&prepared, &decoded.control)?;
        }
        optional_activity::seal_admission(&mut state, &prepared)?;
        prepared.decision_scope = decision_scope::seal(&state, &prepared)?;
        prepared.provider_preparation = hook(&prepared)?;
        let request_value = serde_json::to_value(&prepared)?;
        let input_bytes = (serde_json::to_vec(&request_value)?.len() as u64)
            .checked_mul(2)
            .ok_or_else(|| invalid("input reservation overflow"))?;
        let navigation_bytes = (navigation.scanned_bytes as u64)
            .checked_add(navigation.result_bytes as u64)
            .ok_or_else(|| invalid("navigation reservation overflow"))?;
        // The budget debit, ownership lease, invocation reservation, terminal
        // evidence capacity and successful scheduler consideration commit together.
        let mut changes = vec![s::Change {
            expected_revision: Some(old.revision),
            object: state_object(&old, &state)?,
            depends_on: prepared.launch_step_allowance.as_ref()
                .map(|allowance| allowance.launch.clone()).into_iter().collect(),
        }];
        if let Some(admission) = scheduler {
            changes.push(admission.change);
        }
        self.store.prepare_invocation_with_changes(
            start_epoch,
            changes,
            s::InvocationSpec {
                id: request.id.clone(),
                expected_epoch: epoch,
                request: request_value,
                reservation: s::Resources {
                    attempts: 1,
                    input_bytes,
                    output_bytes: state.config.transport_output_reserve_bytes,
                    navigation_bytes,
                    retained_bytes: 0,
                },
                class: s::BudgetClass::Ordinary,
            },
            vec![s::TerminalEvidenceReservation {
                id: terminal_id(&request.id),
                max_object_bytes: terminal_evidence_capacity(state.config.response_bytes)?,
                class: s::BudgetClass::Ordinary,
            }],
        )?;
        Ok(prepared)
    }
    /// Explicit synthetic transport boundary. This makes no model request. The same
    /// Runtime must retain ownership until adoption finishes or it is dropped.
    pub fn dispatch_synthetic(&mut self, id: &str, now: i64) -> Result<s::Receipt> {
        require(
            self.synthetic_owner.is_none(),
            "runtime already owns a synthetic dispatch",
        )?;
        let owner = self.store.acquire_execution_owner()?;
        let receipt = self.dispatch_synthetic_owned(id, now)?;
        self.synthetic_owner = Some((id.to_owned(), owner));
        Ok(receipt)
    }
    fn dispatch_synthetic_owned(&mut self, id: &str, now: i64) -> Result<s::Receipt> {
        let inv = self.store.invocation(id)?;
        let prepared = decode_prepared(&inv)?;
        require(
            prepared.request.profile == Profile::Synthetic,
            "synthetic dispatch cannot dispatch a live profile",
        )?;
        require(
            inv.state == s::InvocationState::Prepared,
            "synthetic dispatch requires a prepared invocation",
        )?;
        let (_, state) = self.load()?;
        self.current(&state, &prepared, now, None)?;
        optional_activity::require_current(&state, &prepared.request.work, &prepared.request.persona, now)?;
        Ok(self.store.dispatch_invocation(id)?)
    }
    /// Validate complete raw fixture bytes first, then dispatch and adopt under
    /// one execution owner. An existing dispatch or uncertain call is not replayed.
    pub fn submit_synthetic(&mut self, id: &str, bytes: &[u8], now: i64) -> Result<AdoptionReport> {
        let decision = p::parse_decision(bytes)?;
        let _owner = self.store.acquire_execution_owner()?;
        let invocation = self.store.invocation(id)?;
        let prepared = decode_prepared(&invocation)?;
        require(
            prepared.request.profile == Profile::Synthetic,
            "synthetic submission cannot supply provider evidence",
        )?;
        require(
            invocation.state == s::InvocationState::Prepared,
            "synthetic submission requires a prepared invocation; no replay",
        )?;
        require(
            decision.invocation_id == id,
            "response invocation identity mismatch",
        )?;
        require(decision.epoch == prepared.epoch, "response epoch mismatch")?;
        if prepared.request.mode == Mode::SelectionRepair {
            validate_selection_repair(&prepared, &decision)?;
        }
        self.dispatch_synthetic_owned(id, now)?;
        self.adopt_parsed(id, bytes, decision, now, None)
    }
    /// Untrusted bytes enter through the strict parser before ANY Store read,
    /// mutation, discovery, read, or communication initiated by this method.
    /// Raw bytes are synthetic input, never authentication of a provider result.
    pub fn adopt_response(&mut self, id: &str, bytes: &[u8], now: i64) -> Result<AdoptionReport> {
        let decision = p::parse_decision(bytes)?;
        // Complete-response authentication is a terminal duty. It may consume
        // finite protected reads, but must not require remaining ordinary reads.
        let invocation = self.store.trusted_host().invocation(id)?;
        let prepared = decode_prepared(&invocation)?;
        require(
            prepared.request.profile == Profile::Synthetic,
            "response-only adoption cannot supply provider evidence",
        )?;
        let owns_dispatch = self
            .synthetic_owner
            .as_ref()
            .is_some_and(|(owned, _)| owned == id);
        let _recovery_owner = match invocation.state {
            s::InvocationState::Dispatched => {
                require(
                    owns_dispatch,
                    "synthetic dispatch belongs to another execution lifecycle",
                )?;
                None
            }
            s::InvocationState::Responded if !owns_dispatch => {
                Some(self.store.acquire_execution_owner()?)
            }
            s::InvocationState::Responded | s::InvocationState::Adopted => None,
            s::InvocationState::Uncertain => {
                return Err(s::StoreError::ReconciliationRequired.into());
            }
            _ => return Err(s::StoreError::InvalidState(id.into()).into()),
        };
        let result = self.adopt_parsed(id, bytes, decision, now, None);
        if owns_dispatch && result.is_ok() {
            self.synthetic_owner = None;
        }
        // A failed local persistence operation retains same-instance ownership
        // for exact response handling. Dropping the Runtime ends that ownership.
        result
    }
    fn adopt_parsed(
        &mut self,
        id: &str,
        bytes: &[u8],
        decision: p::Decision,
        now: i64,
        provider_observation: Option<Value>,
    ) -> Result<AdoptionReport> {
        let response_hash = s::sha256_bytes(bytes);
        // Complete-response authentication is a terminal duty. It may consume
        // finite protected reads, but must not require remaining ordinary reads.
        let invocation = self.store.trusted_host().invocation(id)?;
        let prepared = decode_prepared(&invocation)?;
        require(
            match &provider_observation {
                None => prepared.request.profile == Profile::Synthetic,
                Some(_) => matches!(prepared.request.profile, Profile::Direct | Profile::NonconformantResearch),
            },
            "raw adopt_response is fixture-only; provider completion requires an actual host transport receipt",
        )?;

        let mut receipt = provider_observation.unwrap_or_else(|| {
            json!({"kind":"synthetic_complete",
            "synthetic":true,"inner_sha256":response_hash,"transport_sha256":response_hash,
            "response_bytes":bytes.len(),"provider_usage":"unknown"})
        });
        // State/digest validation, authentication, slot filling, and the response
        // receipt commit together. Rejected ingress cannot occupy the slot.
        let terminal_ref = self
            .complete_transport(
                &invocation,
                &prepared,
                &response_hash,
                receipt.clone(),
                Some(std::str::from_utf8(bytes).map_err(|_| invalid("response UTF-8"))?),
            )
            .map_err(attribute_terminal_persistence)?;
        // The full items already occupy the private terminal slot. Only their
        // metadata belongs in adoption archives and ordinary observations.
        take_private_provider_output_items(&mut receipt)?;
        if invocation.state == s::InvocationState::Adopted {
            let accepted = self.adopted(id)?;
            require(
                accepted.response_hash == response_hash,
                "conflicting response under an adopted invocation identity",
            )?;
            self.store
                .finish_runtime_adoption_usage(id, &response_hash)?;
            return Ok(accepted.report);
        }
        // Claim before any current-state rendering or response planning. This
        // observation-only transaction survives a planning/adoption failure and
        // does not advance the admitted semantic epoch or allocate another call.
        if !self.store.trusted_host().begin_runtime_planning(
            id,
            &invocation.prepare_hash,
            &response_hash,
            &terminal_ref,
        )? {
            return self.hold_response(
                &prepared,
                &invocation,
                held("planning was already started or its unused envelope cannot be established; no plan was replayed and no adoption is inferred; explicit recovery and fresh funded admission are required"),
                &terminal_ref,
                &PlanningExposure::new(None),
            );
        }
        let provider_observation =
            Some(json!({"terminal_evidence":terminal_ref,"receipt":receipt}));
        // Authenticated transport is already durable before this metered state
        // read or any current-authority/adoption checks can fail.
        let (old, state) = self.load()?;
        let commit_epoch = self.store.epoch()?;
        let accepted_epoch = increment(commit_epoch)?;
        let mut planning_exposure = PlanningExposure::new(prepared.exposure.as_ref());
        let plan = (|| {
            require(
                decision.invocation_id == id,
                "response invocation identity mismatch",
            )?;
            require(decision.epoch == prepared.epoch, "response epoch mismatch")?;
            check_supplied_operation_inputs(&prepared, &decision)?;
            check_supplied_citation_namespace(&prepared, &decision)?;

            check_supplied_closure_record(&prepared, &decision)?;
            if prepared.request.mode == Mode::SelectionRepair {
                validate_selection_repair(&prepared, &decision)?;
            }
            planning_exposure.unknown();
            self.current(&state, &prepared, now, Some(&decision))?;
            optional_activity::require_response(&state, &prepared, &decision, now)?;
            planning_exposure = PlanningExposure::new(prepared.exposure.as_ref());
            let mut state = state;
            observability::model_call_receipt(
                &mut state, &prepared, &terminal_ref, &receipt, now,
            )?;
            let (mut next, report, accepted_writes, intents) = phase_timing::measure("runtime.plan_response", || plan_response(
                state,
                &prepared,
                &decision,
                now,
                accepted_epoch,
                &mut planning_exposure,
                &mut self.store,
            ))?;
            // Proposal validation may consult current source restrictions beyond
            // the original request. Its failure remains conservatively private.
            let before_proposal = planning_exposure.clone();
            planning_exposure.unknown();
            let pending = need_proposals::stage_pending(
                &mut next,
                &prepared,
                &decision,
                &report,
                &accepted_writes,
                &response_hash,
                now,
                accepted_epoch,
            )?;
            launch::persona_birth::stage_pending(
                &mut next, &prepared, &decision, &report, &accepted_writes,
                &response_hash, now,
            )?;
            planning_exposure = before_proposal;
            if matches!(report.status, AdoptionStatus::Adopted)
                && prepared.request.mode == Mode::Ordinary
                && matches!(decision.continuation, p::Continuation::Stop { .. })
            {
                planning_exposure.unknown();
                optional_activity::finish_if_stopped(&mut next, &prepared, now)?;
            }
            Ok((next, report, pending, intents))
        })();
        let (next, mut report, pending_changes, mut intents) = match plan {
            Ok(value) => value,
            Err(error) => {
                return self.hold_response_at(
                    &prepared,
                    &invocation,
                    error,
                    &terminal_ref,
                    &planning_exposure,
                    Some(AdoptionFailureStage::Planning),
                )
            }
        };
        if let Err(error) = decision_scope::seal_intents(&next, &prepared, &decision, &mut intents) {
            return self.hold_response_at(
                &prepared, &invocation, error, &terminal_ref,
                &PlanningExposure::new(None), Some(AdoptionFailureStage::Planning),
            );
        }
        report.accepted_epoch = Some(accepted_epoch);
        let navigation_bytes = known_navigation_bytes(&next, &prepared, &report)?;
        let archive = AdoptedResponse {
            actor: prepared.request.persona.clone(),
            work: prepared.request.work.clone(),
            response_hash: response_hash.clone(),
            response: decision,
            report: report.clone(),
            provider_observation,
            authored_json: Some(
                std::str::from_utf8(bytes)
                    .map_err(|_| invalid("response UTF-8"))?
                    .to_owned(),
            ),
            exposure: Some(prepared_exposure(&prepared)?.clone()),
        };
        let mut changes = vec![
            s::Change {
                expected_revision: Some(old.revision),
                object: state_object(&old, &next)?,
                depends_on: Vec::new(),
            },
            s::Change {
                expected_revision: None,
                object: s::StoredObject {
                    id: archive_id(id),
                    revision: 1,
                    kind: "adopted-persona-response".into(),
                    body: serde_json::to_value(archive)?,
                },
                depends_on: Vec::new(),
            },
        ];
        let target_state = changes[0].object.exact_ref()?;
        let accepted_response = changes[1].object.exact_ref()?;
        for intent in &mut intents {
            intent.depends_on.extend([target_state.clone(), accepted_response.clone()]);
        }
        let execution_ids: Vec<(String, EffectKind)> = intents
            .iter()
            .map(|i| {
                let kind = if next.host_command_jobs.contains_key(&i.id) {
                    EffectKind::Host
                } else if next.http_fetch_jobs.contains_key(&i.id) {
                    EffectKind::Http
                } else {
                    EffectKind::Compute
                };
                (i.id.clone(), kind)
            })
            .collect();
        for mut pending in pending_changes {
            pending.depends_on.push(target_state.clone());
            pending.depends_on.push(accepted_response.clone());
            changes.push(pending);
        }
        let scoped_state = prepared.decision_scope.as_ref().map(|_| old.exact_ref()).transpose()?;
        match self.store.commit_runtime_decision(s::Decision {
            expected_epoch: commit_epoch,
            invocation_id: id.into(),
            response_hash,
            changes,
            intents,
        }, scoped_state, navigation_bytes) {
            Ok(receipt) => {
                require(
                    Some(receipt.accepted_epoch) == report.accepted_epoch,
                    "unexpected adoption epoch",
                )?;
                // Dispatch follows complete atomic adoption, in authored order.
                // Under a foreground owner, the final host command can overlap
                // a peer's decision. Earlier commands retain terminal evidence
                // before the next starts. All dispatches precede publication.
                // Errors cannot undo adoption or authorize replay; retained
                // pending jobs still require explicit host recovery.
                for phase in [tools::ExecutionPhase::Execute, tools::ExecutionPhase::Settle] {
                    for (index, (id, kind)) in execution_ids.iter().enumerate() {
                        match kind {
                            EffectKind::Host
                                if phase == tools::ExecutionPhase::Execute
                                    && index + 1 == execution_ids.len()
                                    && self.host_command_background.is_some() =>
                            {
                                self.advance_host_command_in_background(id, now)?;
                            }
                            EffectKind::Host => self.advance_host_command(id, now, phase)?,
                            EffectKind::Http => self.advance_http_fetch(id, now, phase)?,
                            EffectKind::Compute => self.advance_computation(id, now, phase)?,
                        }
                    }
                }
                Ok(report)
            }
            // Persistence failure proves neither rejection nor adoption. The
            // complete transport and one-shot planning claim remain retained.
            // Exact Adopted replay is safe if commit succeeded; otherwise an
            // incomplete plan must be retired without repeating its navigation.
            Err(error @ s::StoreError::Sqlite(_)) => Err(error.into()),
            // Store validates the complete candidate state and retained capacity,
            // including unrelated work outside the successful plan's exposure.
            // An untracked commit failure must not inherit that narrower manifest.
            Err(error) => self.hold_response_at(
                &prepared,
                &invocation,
                error.into(),
                &terminal_ref,
                &PlanningExposure::new(None),
                Some(AdoptionFailureStage::Commit),
            ),
        }
    }
    fn hold_response(
        &mut self,
        prepared: &Prepared,
        invocation: &s::InvocationRecord,
        error: RuntimeError,
        terminal_ref: &s::ObjectRef,
        planning_exposure: &PlanningExposure,
    ) -> Result<AdoptionReport> {
        self.hold_response_at(
            prepared, invocation, error, terminal_ref, planning_exposure, None,
        )
    }
    fn hold_response_at(
        &mut self,
        prepared: &Prepared,
        invocation: &s::InvocationRecord,
        error: RuntimeError,
        terminal_ref: &s::ObjectRef,
        planning_exposure: &PlanningExposure,
        stage: Option<AdoptionFailureStage>,
    ) -> Result<AdoptionReport> {
        // Only typed Store byte-bound errors gain a static phase label. Preserve
        // existing rejection, exposure context, settlement and complete history.
        let reason = adoption_failure_reason(&error, stage);
        // The exact terminal reference and complete actual cause survive restart.
        let detail = format!("terminal:{} {}", terminal_ref.sha256, reason);
        let context = if matches!(&error, RuntimeError::ClosureRecordNotSupplied) {
            json!({"kind":"protocol_correction","terminal_sha256":terminal_ref.sha256,
                "code":ProtocolCorrection::CloseGoalRecordNotSupplied})
        } else if let RuntimeError::NativeWriteConflict(conflict) = &error {
            conflict.context(&terminal_ref.sha256, invocation, prepared)
        } else {
            let diagnostic = match &error {
                RuntimeError::SelectionOverflow {
                    required_bytes, mandatory_bytes, limit_bytes, selection_sha256, ..
                } => Some(ContextFitFailure {
                    required_bytes: *required_bytes,
                    mandatory_bytes: *mandatory_bytes,
                    limit_bytes: *limit_bytes,
                    selection_sha256: selection_sha256.clone(),
                }),
                _ => None,
            };
            planning_exposure.context(&terminal_ref.sha256, invocation, prepared, diagnostic)
        };
        self.store.trusted_host().reject_runtime_invocation(
            &prepared.request.id,
            &detail,
            context,
        )?;
        self.store
            .settle(&invocation.reservation, s::Usage::Unknown)?;
        Ok(AdoptionReport {
            status: AdoptionStatus::Held,
            invocation_id: prepared.request.id.clone(),
            accepted_epoch: None,
            applied: Vec::new(),
            fenced: Vec::new(),
            reason: Some(reason),
            synthetic: prepared.request.profile == Profile::Synthetic,
            usage_is_unknown: true,
        })
    }
    fn current(
        &mut self, state: &State, prepared: &Prepared, now: i64,
        decision: Option<&p::Decision>,
    ) -> Result<()> {
        lifecycle::require_active(state, &prepared.request.persona)?;
        require(
            prepared.intake_episode == need_proposals::reference(state, &prepared.request.work),
            "prepared intake episode binding changed",
        )?;
        need_proposals::check_work(self, state, &prepared.request.work, now)?;
        let scoped = decision_scope::require_current(state, prepared, decision)?;
        require(
            scoped || self.store.epoch()? == prepared.epoch,
            "store epoch changed after preparation",
        )?;
        let persona = state
            .personas
            .get(&prepared.request.persona)
            .ok_or_else(|| held("persona absent"))?;
        require(
            persona.active_invocation.as_deref() == Some(prepared.request.id.as_str())
                && persona.owner_epoch == prepared.owner_epoch,
            "stale persona ownership",
        )?;
        require(
            persona.character.as_ref().map(|c| &c.revision) == prepared.character_revision.as_ref(),
            "character changed",
        )?;
        let work = state
            .board
            .work(&w::WorkId(prepared.request.work.clone()))?;
        require(
            (scoped || work.version == prepared.work_version) && matches!(work.phase, w::Phase::Open),
            "work authority or lifecycle changed",
        )?;
        require(
            persona.seed.destination == prepared.destination
                && persona.seed.audience == prepared.audience
                && persona.seed.requested_model == prepared.requested_model
                && persona.seed.requested_effort == prepared.requested_effort,
            "inference or exposure binding changed",
        )?;
        let a = admission(persona, now);
        require(
            policy_permitted(
                state,
                current_policy(
                    state,
                    &state.work_meta[&prepared.request.work].original.policy_id,
                )?,
                &a,
            ),
            "work policy unavailable",
        )?;
        require(
            exposure_permitted(state, prepared_exposure(prepared)?, &a),
            "supplied exposure is no longer permitted",
        )?;
        let roots = prepared
            .bundle_roots
            .as_ref()
            .ok_or_else(|| held("legacy request lacks original bundle roots"))?;
        let corpus = corpus(state, &a)?;
        f::assemble(
            &corpus,
            &roots.mandatory,
            &roots.fragments,
            &roots.assets,
            &a,
            usize::MAX,
            0,
            0,
        )?;
        for observation in &roots.observations {
            f::assemble(&corpus, observation, &[], &[], &a, usize::MAX, 0, 0)?;
        }
        if prepared.request.mode == Mode::SelectionRepair {
            check_repair_projection(state, prepared.navigation)?;
            // Authority, grant expiry, policy and complete supplied exposure
            // were checked above using now. Reconstruct only the request seal
            // at its original rendering time; clock passage is not a mutation.
            let history_material = history::records::Material::pending(
                &mut self.store,
                state,
                &prepared.request.persona,
                &prepared.request.work,
                now,
            );
            let sealed = render_mode_with_history(
                state,
                &history_material,
                &prepared.request.persona,
                &prepared.request.work,
                &prepared.request.id,
                prepared.epoch,
                prepared.at_unix,
                true,
                Some(prepared.navigation),
                Some(prepared.navigation),
                prepared.launch_step_allowance.as_ref(),
                prepared.provider_preparation.as_ref().and_then(|audit| audit["transport_profile"].as_str()),
            )?;
            require(
                s::sha256_bytes(prepared.prompt.as_bytes()) == prepared.prompt_sha256
                    && s::sha256_bytes(sealed.prompt.as_bytes()) == prepared.prompt_sha256
                    && sealed.repair_reads == prepared.repair_read_references,
                "repair policies, bindings, mandatory context, or supplied inventory changed",
            )?;
        }
        Ok(())
    }
    // Private host boundary: receipt comes from the actual local transport result
    // or an already authenticated retained receipt, never a public JSON claim.
    fn complete_transport(
        &mut self,
        invocation: &s::InvocationRecord,
        prepared: &Prepared,
        response_hash: &str,
        receipt: Value,
        body: Option<&str>,
    ) -> Result<s::ObjectRef> {
        require(
            match prepared.request.profile {
                Profile::Synthetic => {
                    receipt["kind"] == "synthetic_complete"
                        && receipt["synthetic"].as_bool() == Some(true)
                }
                Profile::Direct | Profile::NonconformantResearch => {
                    receipt["kind"] == "provider_complete"
                        && receipt["synthetic"].as_bool() == Some(false)
                }
                Profile::Strict => false,
            },
            "complete transport receipt/profile mismatch",
        )?;
        require(
            receipt["inner_sha256"]
                .as_str()
                .or_else(|| receipt["transport_sha256"].as_str())
                == Some(response_hash),
            "complete transport digest mismatch",
        )?;
        if invocation
            .response_hash
            .as_deref()
            .is_some_and(|old| old != response_hash)
        {
            return Err(s::StoreError::Conflict(prepared.request.id.clone()).into());
        }
        let maximum = prepared.terminal_response_bytes.unwrap_or(RESPONSE_LIMIT);
        let supplied_body = if prepared.terminal_response_bytes.is_some() {
            body.map(|text| terminal_response_body(&receipt, response_hash, text, maximum))
                .transpose()?
        } else {
            // Legacy slots prepaid metadata only. Preserve complete transport
            // without expanding their allocation or backfilling missing bytes.
            None
        };
        let base = terminal_object(prepared, receipt)?;
        let subject = s::EntityId::Invocation(prepared.request.id.clone());
        let retained = if invocation.response_hash.is_some() {
            self.store
                .trusted_host()
                .read_terminal_evidence(&subject, &terminal_id(&prepared.request.id))?
        } else {
            // First completion fills the prepaid empty slot atomically with the
            // response hash; no protected recovery read is needed before it.
            None
        };
        let object = if let Some(retained) = retained {
            // Replay the original immutable object. A legacy metadata-only
            // receipt must never acquire a reconstructed or backfilled body.
            let mut expected = base;
            if let Some(recorded) = retained.body.get("response_body") {
                let text = recorded["text"]
                    .as_str()
                    .ok_or_else(|| held("retained terminal body is unavailable"))?;
                let recorded = terminal_response_body(
                    &expected.body["receipt"],
                    response_hash,
                    text,
                    maximum,
                )?;
                if supplied_body.as_ref().is_some_and(|body| body != &recorded) {
                    return Err(s::StoreError::Conflict(prepared.request.id.clone()).into());
                }
                expected.body["response_body"] = recorded;
                expected.body["prepare_hash"] = json!(invocation.prepare_hash);
            }
            if retained != expected {
                return Err(s::StoreError::Conflict(prepared.request.id.clone()).into());
            }
            retained
        } else {
            let mut object = base;
            if let Some(body) = supplied_body {
                object.body["response_body"] = body;
                object.body["prepare_hash"] = json!(invocation.prepare_hash);
            }
            object
        };
        let expected = object.clone();
        let expected_request = serde_json::to_value(prepared)?;
        let completed = self.store.trusted_host().complete_invocation_transport(
            &prepared.request.id,
            &invocation.prepare_hash,
            response_hash,
            object,
            move |bound, value| {
                if bound.request.as_ref() != Some(&expected_request) || value != &expected {
                    return Err(s::StoreError::Invalid(
                        "complete transport admission or host observation mismatch".into(),
                    ));
                }
                Ok(())
            },
        )?;
        completed
            .evidence
            .ok_or_else(|| held("complete transport evidence absent"))
    }
    fn persist_terminal(
        &mut self,
        prepared: &Prepared,
        object: s::StoredObject,
    ) -> Result<s::ObjectRef> {
        let subject = s::EntityId::Invocation(prepared.request.id.clone());
        let expected = object.clone();
        // This private caller constructs the object from the actual local
        // transport result. No deserialized callback or model claim is authority.
        Ok(self
            .store
            .trusted_host()
            .record_terminal_evidence(object, move |owner, value| {
                if owner != &subject || value != &expected {
                    return Err(s::StoreError::Invalid(
                        "terminal transport binding mismatch".into(),
                    ));
                }
                Ok(())
            })?)
    }
    /// Retain a first actual complete provider response before any metered read
    /// for adoption or rejection. The exact admission is checked inside Store's
    /// prepaid transaction; an exhausted read allowance cannot erase transport
    /// knowledge. This path never reconstructs an earlier missing response.
    fn persist_first_provider_completion(
        &mut self,
        prepared: &Prepared,
        response_hash: &str,
        metadata: Value,
        body: Option<&str>,
    ) -> Result<s::ObjectRef> {
        require(
            matches!(prepared.request.profile, Profile::Direct | Profile::NonconformantResearch)
                && metadata["kind"] == "provider_complete"
                && metadata["synthetic"].as_bool() == Some(false)
                && metadata["inner_sha256"].as_str()
                    .or_else(|| metadata["transport_sha256"].as_str()) == Some(response_hash),
            "first provider completion binding mismatch",
        )?;
        let maximum = prepared.terminal_response_bytes
            .ok_or_else(|| held("first provider completion requires prepaid response capacity"))?;
        let response_body = body.map(|text| {
            terminal_response_body(&metadata, response_hash, text, maximum)
        }).transpose()?;
        let mut object = terminal_object(prepared, metadata)?;
        if let Some(body) = response_body {
            object.body["response_body"] = body;
        }
        let expected_request = serde_json::to_value(prepared)?;
        let receipt = self.store.trusted_host().complete_first_runtime_transport(
            &prepared.request.id, response_hash, move |bound| {
                if bound.request.as_ref() != Some(&expected_request) {
                    return Err(s::StoreError::Invalid("provider completion admission mismatch".into()));
                }
                if object.body.get("response_body").is_some() {
                    object.body["prepare_hash"] = json!(bound.prepare_hash);
                }
                Ok(object)
            },
        ).map_err(RuntimeError::from).map_err(attribute_terminal_persistence)?;
        receipt.evidence.ok_or_else(|| held("complete transport evidence absent"))
    }
    /// Inspect one retained transport from an existing root without loading the
    /// runtime state or performing owner-loss recovery. Only terminal evidence
    /// is returned and charged; this entry point cannot resume or execute work.
    pub fn terminal_evidence_at(root: &Path, id: &str) -> Result<s::StoredObject> {
        identity(id)?;
        let root = canonical_state_root(root, false)?;
        require(root.join("state.sqlite3").is_file(), "state database is missing")?;
        let mut app = Self {
            store: s::Store::open_runtime(&root.join("state.sqlite3"), storage_limits(), false)?,
            root,
            synthetic_owner: None,
            host_command_background: None,
            decoded_state: None,
            retained_records: state_storage::RecordCache::default(),
        };
        app.terminal_evidence(id)
    }
    /// Trusted operator inspection, including failed attempts. Never a persona tool.
    pub fn terminal_evidence(&mut self, id: &str) -> Result<s::StoredObject> {
        self.store.trusted_host().invocation_terminal_evidence(
            id,
            &terminal_id(id),
            &archive_id(id),
            |object| {
                let adopted: AdoptedResponse = serde_json::from_value(object.body)?;
                Ok(adopted.provider_observation.as_ref()
                    .and_then(|value| value.get("terminal_evidence"))
                    .map(|value| serde_json::from_value(value.clone()))
                    .transpose()?)
            },
        )?.ok_or_else(|| held("terminal evidence unavailable"))
    }
    /// Acknowledge an actual retained complete response after interruption. This
    /// rejects the local decision, preserves unknown usage, and grants no replay.
    /// An AttemptReceipt with an unknown remote outcome is insufficient.
    pub fn acknowledge_complete_rejection(
        &mut self,
        operator: &str,
        id: &str,
        reference: s::ObjectRef,
    ) -> Result<()> {
        identity(operator)?;
        let inv = self.store.trusted_host().invocation(id)?;
        let prepared = decode_prepared(&inv)?;
        require(
            reference.id == terminal_id(id) && reference.revision == 1,
            "wrong terminal evidence identity",
        )?;
        let object = self
            .store
            .trusted_host()
            .read_terminal_evidence(&s::EntityId::Invocation(id.into()), &terminal_id(id))?
            .ok_or_else(|| held("terminal evidence unavailable"))?;
        require(
            object.exact_ref()? == reference
                && object.kind == "runtime-terminal-transport"
                && object.body["invocation_id"] == id
                && object.body["prepared_epoch"] == prepared.epoch
                && object.body["prompt_sha256"] == prepared.prompt_sha256,
            "terminal evidence does not bind this admitted request",
        )?;
        let receipt = &object.body["receipt"];
        require(
            matches!(
                receipt["kind"].as_str(),
                Some("provider_complete" | "synthetic_complete")
            ),
            "uncertain failed provider requires actual reconciliation, not acknowledgment",
        )?;
        let hash = receipt["inner_sha256"]
            .as_str()
            .or_else(|| receipt["transport_sha256"].as_str())
            .ok_or_else(|| held("complete response digest unavailable"))?
            .to_owned();
        require(
            inv.response_hash.as_ref().is_none_or(|old| old == &hash),
            "terminal response digest conflicts",
        )?;
        match inv.state {
            s::InvocationState::Uncertain => {
                let uncertain = inv
                    .history
                    .last()
                    .ok_or_else(|| held("uncertainty receipt absent"))?;
                self.store.reconcile(s::ReconciliationObservation {
                    id: format!("complete-rejection:{}", s::sha256_bytes(id.as_bytes())),
                    subject: s::EntityId::Invocation(id.into()),
                    uncertain_receipt: uncertain.sequence,
                    evidence: reference.clone(),
                    outcome: s::ReconciledOutcome::InvocationResponded {
                        response_hash: hash,
                    },
                })?;
            }
            s::InvocationState::Dispatched => {
                self.complete_transport(
                    &inv,
                    &prepared,
                    &hash,
                    receipt.clone(),
                    object
                        .body
                        .get("response_body")
                        .and_then(|body| body.get("text"))
                        .and_then(Value::as_str),
                )?;
            }
            s::InvocationState::Responded => (),
            s::InvocationState::Failed => {
                self.store.settle(&inv.reservation, s::Usage::Unknown)?;
                if self
                    .synthetic_owner
                    .as_ref()
                    .is_some_and(|(owned, _)| owned == id)
                {
                    self.synthetic_owner = None;
                }
                return Ok(());
            }
            _ => return Err(held("invocation has no rejectable complete transport")),
        }
        let reason = format!("terminal:{} Operator {} acknowledged complete local rejection; remote usage remains unknown",
            reference.sha256, operator);
        self.store.reject_invocation(id, &reason)?;
        self.store.settle(&inv.reservation, s::Usage::Unknown)?;
        if self
            .synthetic_owner
            .as_ref()
            .is_some_and(|(owned, _)| owned == id)
        {
            self.synthetic_owner = None;
        }
        Ok(())
    }
    /// Explicit direct HTTPS step. The directory argument is compatibility
    /// metadata only and is never consumed by the provider.
    pub async fn step(
        &mut self,
        request: PrepareRequest,
        settings: DirectProviderSettings,
        _working_directory: PathBuf,
        now: i64,
    ) -> Result<AdoptionReport> {
        if request.profile != Profile::Direct {
            return Err(RuntimeError::NotReady(
                "step requires the explicit direct profile".into(),
            ));
        }
        let provider = settings.build(&self.snapshot()?.config)?;
        self.step_with_provider(request, &provider, provider::Cancellation::default(), now)
            .await
    }
    /// Trusted host injection seam for providers and offline fixtures. Serialized
    /// responses cannot select this interface or manufacture a provider receipt.
    pub async fn step_with_provider(
        &mut self,
        request: PrepareRequest,
        provider: &dyn provider::ModelProvider,
        cancellation: provider::Cancellation,
        now: i64,
    ) -> Result<AdoptionReport> {
        if request.profile != Profile::Direct {
            return Err(RuntimeError::NotReady(
                "step requires the explicit direct profile".into(),
            ));
        }
        let execution_owner = self.store.acquire_execution_owner()?;
        let result = self
            .step_with_owned_provider(request, provider, cancellation, &execution_owner, now)
            .await;
        drop(execution_owner);
        result
    }
    /// Explicitly bind one existing ordinary opportunity to an exact grant.
    /// Provider construction and execution use the existing direct-provider path.
    pub async fn step_with_intake_delegation(
        &mut self,
        request: PrepareRequest,
        selection: p::need::GrantReference,
        settings: DirectProviderSettings,
        _working_directory: PathBuf,
        now: i64,
    ) -> Result<AdoptionReport> {
        selection.validate()?;
        if request.profile != Profile::Direct {
            return Err(RuntimeError::NotReady(
                "step requires the explicit direct profile".into(),
            ));
        }
        let provider = settings.build(&self.snapshot()?.config)?;
        let owner = self.store.acquire_execution_owner()?;
        self.step_with_owned_provider_and_intake(
            request,
            &provider,
            provider::Cancellation::default(),
            &owner,
            now,
            Some(selection),
        )
        .await
    }
    /// Crate callers must acquire this guard from this Runtime's Store and
    /// retain it through transport, terminal persistence and adoption.
    pub(crate) async fn step_with_owned_provider(
        &mut self,
        request: PrepareRequest,
        provider: &dyn provider::ModelProvider,
        cancellation: provider::Cancellation,
        execution_owner: &s::ExecutionOwner,
        now: i64,
    ) -> Result<AdoptionReport> {
        self.step_with_owned_provider_and_intake(
            request,
            provider,
            cancellation,
            execution_owner,
            now,
            None,
        )
        .await
    }
    pub(crate) async fn step_with_owned_provider_and_intake(
        &mut self,
        request: PrepareRequest,
        provider: &dyn provider::ModelProvider,
        cancellation: provider::Cancellation,
        execution_owner: &s::ExecutionOwner,
        now: i64,
        intake_selection: Option<p::need::GrantReference>,
    ) -> Result<AdoptionReport> {
        let pending = self.start_owned_provider_call(
            request, provider, cancellation, execution_owner, now, intake_selection,
            &BTreeSet::new(),
        )?;
        self.release_decoded_state();
        let completion = pending.completion.await;
        self.finish_provider_call(completion)
    }
    /// Caller retains this Store's execution owner until every admitted
    /// transport has its actual completion disposition or explicit recovery.
    pub(in crate::runtime) fn start_owned_provider_call(
        &mut self,
        request: PrepareRequest,
        provider: &dyn provider::ModelProvider,
        cancellation: provider::Cancellation,
        _execution_owner: &s::ExecutionOwner,
        now: i64,
        intake_selection: Option<p::need::GrantReference>,
        owned: &BTreeSet<String>,
    ) -> Result<provider_calls::Pending> {
        let (_, state) = self.load()?;
        let persona = state
            .personas
            .get(&request.persona)
            .ok_or_else(|| held("persona absent"))?;

        let intent = provider.intent();
        require(
            intent.model == persona.seed.requested_model
                && intent.effort == persona.seed.requested_effort,
            "provider configuration must retain the exact requested model and effort",
        )?;
        // Preparation loads its own current state. Release this provider-binding
        // snapshot before constructing that request and its admission candidate.
        drop(state);

        match self.store.invocation(&request.id) {
            Err(s::StoreError::Missing(_)) => (),
            Ok(_) => {
                return Err(held(
                    "step identity already exists; no re-preparation or replay",
                ))
            }
            Err(error) => return Err(error.into()),
        }
        let mut native_preparation = None;
        let prepared = self.prepare_with_scheduler_and_intake(
            request,
            now,
            |prepared| {
                let native = provider.prepare(provider::ProviderRequest {
                    prompt: prepared.prompt.clone(),
                    reusable_prefix_bytes: prepared.reusable_prefix_bytes,
                    stable_user_prefix_bytes: None,
                    input_history: prepared.input_history.clone(),
                    images: prepared.images.clone(),
                    output_schema: prepared.output_schema.clone(),
                    invocation_id: prepared.request.id.clone(),
                })?;
                let audit = native.audit();
                require(
                    audit.invocation_id == prepared.request.id
                        && provider.transport_profile().is_none_or(|profile| audit.transport_profile == profile)
                        && audit.prompt_sha256 == prepared.prompt_sha256
                        && audit.prompt_bytes == prepared.prompt.len() as u64
                        && audit.reusable_prefix_bytes == prepared.reusable_prefix_bytes
                        && audit.input_history == prepared.input_history.as_ref()
                            .map(provider::InputHistory::metadata).transpose()
                            .map_err(|_| held("selected provider history metadata unavailable"))?
                        && audit.image_inputs == prepared.images.iter()
                            .map(provider::ImageInput::audit).collect::<Vec<_>>()
                        && audit.schema_sha256
                            == s::sha256_bytes(&serde_json::to_vec(&prepared.output_schema)?)
                        && audit.schema_bytes
                            == serde_json::to_vec(&prepared.output_schema)?.len() as u64,
                    "provider preparation does not bind the exact native request",
                )?;
                let audit = serde_json::to_value(audit)?;
                native_preparation = Some(native);
                Ok(Some(audit))
            },
            None,
            intake_selection,
            owned,
            provider.transport_profile(),
        )?;
        let native = native_preparation
            .ok_or_else(|| held("provider preparation absent"))?;
        let native_audit = native.audit().clone();
        let mut control_monitor = None;
        let mut prelaunch_stop = None;
        let authorization = (|| -> Result<()> {
            let (head, fresh) = self.load()?;
            prelaunch_stop = provider_calls::state_stop(
                &fresh, head.revision,
                prepared.runtime_control_event_cursor
                    .ok_or_else(|| held("prepared runtime control cursor absent"))?,
                &prepared.request,
            )?;
            require(prelaunch_stop.is_none(), "runtime stop preceded provider dispatch")?;
            self.current(&fresh, &prepared, unix_now()?, None)?;
            optional_activity::require_current(&fresh, &prepared.request.work, &prepared.request.persona, unix_now()?)?;
            check_exposure(&fresh, prepared_exposure(&prepared)?)?;
            // Source and episode expiry settings do not impose transport deadlines.
            control_monitor = Some((self.store.runtime_control_monitor()?, fresh.operator_events.len()));
            self.store.dispatch_invocation(&prepared.request.id)?;
            Ok(())
        })();
        if let Err(error) = authorization {
            let cancellation = native.cancel();
            let mut receipt = json!({
                "kind":"provider_prelaunch_rejection","synthetic":false,
                "stage":"runtime_authorization","launched":false,
                "failure":error.to_string(),
                "cancellation":{
                    "succeeded":cancellation.is_ok(),
                    "failure":cancellation.as_ref().err()
                        .map(ToString::to_string)
                },
                "provider_usage":"unknown","replay_authorized":false
            });
            if let Some(observation) = prelaunch_stop {
                receipt["runtime_control_observation"] = observation;
            }
            // This actual no-launch observation and its terminal disposition
            // use prepaid records together, even if navigation is exhausted.
            let object = terminal_object(&prepared, receipt)?;
            let expected = object.clone();
            let expected_request = serde_json::to_value(&prepared)?;
            self.store.trusted_host().reject_runtime_prelaunch(
                &prepared.request.id,
                object,
                move |bound, value| {
                    if bound.request.as_ref() != Some(&expected_request) || value != &expected {
                        return Err(s::StoreError::Invalid(
                            "prelaunch admission or host observation mismatch".into(),
                        ));
                    }
                    Ok(())
                },
            )?;
            cancellation?;
            return Err(error);
        }
        let dispatch = native.dispatch(cancellation.clone());
        let (monitor, event_cursor) = control_monitor.expect("authorized transport control monitor");
        Ok(provider_calls::pending(
            prepared, native_audit, intent, cancellation,
            monitor, event_cursor, dispatch,
        ))
    }
    pub(in crate::runtime) fn finish_provider_call(
        &mut self,
        completion: provider_calls::Completion,
    ) -> Result<AdoptionReport> {
        let provider_calls::Completion {
            prepared, audit: native_audit, intent, cancellation,
            runtime_control_observation, outcome,
        } = completion;
        let output = match outcome
            .and_then(|output| output.bound_to(&native_audit, &intent))
        {
            Ok(output) => output,
            Err(error) => {
                let mut receipt = match &error {
                    provider::ProviderError::Attempt { failure, receipt } => json!({
                        "kind":if receipt.dispatch_may_have_begun { "provider_attempt_failed" } else { "provider_prelaunch_rejection" },
                        "synthetic":false,"failure":failure,"attempt_receipt":receipt,
                        "usage":receipt.usage,
                        "requested_effort":prepared.requested_effort,
                        "reported_effort":receipt.reported_effort,
                        "dispatch_may_have_begun":receipt.dispatch_may_have_begun,
                        "remote_outcome":match receipt.reported_terminal_status {
                            Some(provider::ReportedTerminalStatus::Completed) => "provider_reported_completed",
                            Some(provider::ReportedTerminalStatus::Failed) => "provider_reported_failed",
                            Some(provider::ReportedTerminalStatus::Incomplete) => "provider_reported_incomplete",
                            None if receipt.dispatch_may_have_begun => "unknown",
                            None => "not_dispatched",
                        },
                        "replay_authorized":false}),
                    provider::ProviderError::Rejected(failure) => json!({
                        "kind":"provider_prelaunch_rejection","synthetic":false,
                        "failure":failure,"dispatch_may_have_begun":false,"replay_authorized":false}),
                };
                if let Some(observation) = runtime_control_observation {
                    receipt["runtime_control_observation"] = observation;
                }
                let terminal = terminal_object(&prepared, receipt)?;
                let evidence = self.persist_terminal(&prepared, terminal)?;
                // Failed here means an observed local failure, never proof that
                // a launched attempt had no remote effects. resume checks it.
                self.store
                    .record_invocation_failure(&prepared.request.id, evidence)?;
                let inv = self.store.trusted_host().invocation(&prepared.request.id)?;
                let settlement_usage = match &error {
                    provider::ProviderError::Attempt { receipt, .. }
                        if receipt.usage.input_tokens.is_some()
                            || receipt.usage.output_tokens.is_some()
                            || receipt.usage.total_tokens.is_some()
                            || receipt.usage.actual_cost_microusd.is_some() =>
                    {
                        let navigation_bytes = (prepared.navigation.scanned_bytes as u64)
                            .saturating_add(prepared.navigation.result_bytes as u64);
                        s::Usage::Measured(s::Resources {
                            attempts: 1,
                            input_bytes: receipt.audit.prompt_bytes,
                            output_bytes: receipt.stream_bytes_observed,
                            navigation_bytes,
                            retained_bytes: 0,
                        })
                    }
                    _ => s::Usage::Unknown,
                };
                self.store.settle(&inv.reservation, settlement_usage)?;
                return Err(error.into());
            }
        };
        let transport_hash = s::sha256_bytes(output.response.as_bytes());
        let inner = decode_provider_decision(
            output.response.as_bytes(),
            &prepared.output_schema,
        );
        let inner_hash = inner
            .as_ref()
            .ok()
            .map(|text| s::sha256_bytes(text.as_bytes()));
        let transport_response_bytes = output.response.len();
        // Keep the exact application bytes even when whole-Decision parsing fails.
        // If historical carrier decoding fails, only the complete final response body is
        // eligible here; provider streams, reasoning and stderr never enter it.
        let (bytes, parsed) = match inner {
            Ok(bytes) => {
                let parsed = p::parse_decision(bytes.as_bytes())
                    .map_err(RuntimeError::from);
                (bytes, parsed)
            }
            Err(error) => (output.response, Err(error)),
        };
        // Preserve the provider's disposition, also observing cancellation at
        // the native handoff. A cancelled completion follows the complete-
        // transport persistence path below before any local rejection.
        let disposition = if cancellation.is_cancelled() {
            provider::CompletionDisposition::Cancelled
        } else {
            output.disposition
        };
        let mut metadata = json!({"kind":"provider_complete","synthetic":false,
            "transport_sha256":transport_hash,"inner_sha256":inner_hash,
            "response_encoding":if direct_decision_schema(&prepared.output_schema) {
                "direct_decision_json_v1"
            } else { "decision_json_string_v1" },
            "transport_response_bytes":transport_response_bytes,
            "completion_disposition":disposition,
            "requested_model":output.requested_model,"reported_model":output.reported_model,
            "requested_effort":output.requested_effort,
            "reported_effort":output.attempt.reported_effort,
            "usage":output.usage,"audit":output.audit,"attempt":output.attempt,
            "limitations":["remote stop unconfirmed","actual charges unknown",
                "reported model and effort are provider reports, not independently verified served identity",
                "remote token/context bounds unsupported","provider retention and hidden inputs unobserved"]});
        if let Some(observation) = runtime_control_observation {
            metadata["runtime_control_observation"] = observation;
        }
        let parsed = match disposition {
            provider::CompletionDisposition::Ready => parsed,
            provider::CompletionDisposition::Cancelled => {
                Err(held(provider::Failure::Cancelled.to_string()))
            }
        };
        // Preserve the actual complete transport while its admission and fixed
        // terminal slot are sufficient. Later protected reads, planning and
        // ordinary adoption can still fail without turning it into uncertainty.
        let terminal_ref = self.persist_first_provider_completion(
            &prepared,
            inner_hash.as_deref().unwrap_or(&transport_hash),
            metadata.clone(),
            Some(bytes.as_str()),
        )?;
        match parsed {
            Ok(decision) => self.adopt_parsed(
                &prepared.request.id,
                bytes.as_bytes(),
                decision,
                unix_now()?,
                Some(metadata),
            ),
            Err(error) => {
                let inv = self.store.trusted_host().invocation(&prepared.request.id)?;
                self.hold_response(
                    &prepared,
                    &inv,
                    error,
                    &terminal_ref,
                    &PlanningExposure::new(prepared.exposure.as_ref()),
                )
            }
        }
    }
}

#[derive(Clone, Copy)]
enum AdoptionFailureStage {
    Planning,
    Commit,
}

/// Attribute only known Store byte/capacity errors at the terminal-write
/// boundary. Wrapping retains the original RuntimeError -> StoreError source
/// chain; unrelated errors (especially SQLite errors) pass through unchanged.
pub(crate) fn attribute_terminal_persistence(error: RuntimeError) -> RuntimeError {
    match error {
        RuntimeError::Store(
            error @ (s::StoreError::TooLarge
            | s::StoreError::SerializationByteBound { .. }
            | s::StoreError::RuntimeControlCapacity { .. }),
        ) => RuntimeError::TerminalPersistence {
            source: Box::new(RuntimeError::Store(error)),
        },
        other => other,
    }
}

// Labels identify the catch boundary, not an individual encoder call. Include
// TooLarge because it is the exact historical message reported for this failure.
// Never include candidate object bodies or other private payloads in diagnostics.
fn adoption_failure_reason(error: &RuntimeError, stage: Option<AdoptionFailureStage>) -> String {
    match (stage, error) {
        (
            Some(stage),
            RuntimeError::Store(
                s::StoreError::TooLarge
                | s::StoreError::SerializationByteBound { .. }
                | s::StoreError::RuntimeControlCapacity { .. },
            ),
        ) => {
            let stage = match stage {
                AdoptionFailureStage::Planning => "planning",
                AdoptionFailureStage::Commit => "commit",
            };
            format!("adoption_stage={stage} {error}")
        }
        _ => error.to_string(),
    }
}

fn take_private_provider_output_items(receipt: &mut Value) -> Result<Option<Value>> {
    let mut output_items = None;
    for field in ["attempt", "attempt_receipt"] {
        if let Some(attempt) = receipt.get_mut(field).and_then(Value::as_object_mut) {
            if let Some(items) = attempt.remove("private_output_items") {
                require(output_items.is_none(), "duplicate private provider output")?;
                let metadata = provider::retained_output_metadata(&items)
                    .ok_or_else(|| invalid("private provider output metadata unavailable"))?;
                attempt.insert("output_items".into(), metadata);
                output_items = Some(items);
            }
        }
    }
    Ok(output_items)
}

fn terminal_object(prepared: &Prepared, mut receipt: Value) -> Result<s::StoredObject> {
    let output_items = take_private_provider_output_items(&mut receipt)?;
    let mut object = s::StoredObject {
        id: terminal_id(&prepared.request.id),
        revision: 1,
        kind: "runtime-terminal-transport".into(),
        body: json!({
            "invocation_id":prepared.request.id,"prepared_epoch":prepared.epoch,
            "prompt_sha256":prepared.prompt_sha256,"receipt":receipt}),
    };
    if let Some(items) = output_items {
        object.body["provider_output_items"] = items;
    }
    Ok(object)
}

// The string is exact UTF-8 data, not reserialized Decision fields. Decoding
// response_body.text once recovers the original bytes, including whitespace.
// decision_json identifies application bytes, not protocol validity. The receipt
// distinguishes direct JSON from a decoded historical carrier member.
fn terminal_response_body(
    receipt: &Value,
    response_hash: &str,
    text: &str,
    _historical_maximum: usize,
) -> Result<Value> {
    require(
        s::sha256_bytes(text.as_bytes()) == response_hash,
        "complete terminal body digest mismatch",
    )?;
    Ok(json!({
        "kind":if receipt["inner_sha256"].as_str().is_some() {
            "decision_json"
        } else {
            "provider_body"
        },
        "text":text,"bytes":text.len(),"sha256":response_hash
    }))
}

// Recovery observations are model-facing diagnostics. Project a copy and retain
// the complete original only in its private immutable terminal slot. Missing
// historical bytes mean unavailable, never an empty body or validated content.
pub(super) fn terminal_diagnostic(body: &Value) -> Value {
    let mut diagnostic = body.clone();
    if let Some(object) = diagnostic.as_object_mut() {
        object.remove("provider_output_items");
    }
    if let Some(response) = diagnostic
        .get_mut("response_body")
        .and_then(Value::as_object_mut)
    {
        response.remove("text");
        response.insert("availability".into(), json!("private_terminal_only"));
    } else if matches!(
        diagnostic["receipt"]["kind"].as_str(),
        Some("provider_complete" | "synthetic_complete")
    ) {
        diagnostic["response_body"] = json!({"availability":"unavailable"});
    }
    diagnostic
}

