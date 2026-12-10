//! Work interface binding, observations, messaging, and work-action execution.
use super::*;

pub fn work_schema() -> Value {
    serde_json::to_value(schemars::schema_for!(WorkAction)).expect("serializable schema")
}

pub const WORK_INVOCATION_CONTRACT: &str = "unrestricted-native-work-command-v1";

pub fn work_binding() -> String {
    s::sha256_bytes(&serde_json::to_vec(&(WORK_INVOCATION_CONTRACT, work_schema()))
        .expect("serializable work contract"))
}

/// The exact work interface rendered into one admitted request. Absence in a
/// historical request is unknown, never permission to reconstruct a snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkInterface {
    pub capability_id: String,
    pub binding_revision: String,
    /// The invocation contract covers all implemented commands independently
    /// of which definitions were actually supplied. Absence is historical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation_contract: Option<String>,
    /// Only the selected definitions; null means none were supplied.
    pub inputs_schema: Value,
    /// Definition supply, not an invocation allowlist. Historical records keep
    /// the original meaning of their separately retained invocation contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_commands: Option<BTreeSet<String>>,
}

impl WorkInterface {
    pub(super) fn selected(commands: BTreeSet<String>) -> Result<Self> {
        let inputs_schema = work_guides::selected_schema(&commands)?;
        Ok(Self {
            capability_id: "work.command.v1".into(),
            binding_revision: work_binding(),
            invocation_contract: Some(WORK_INVOCATION_CONTRACT.into()),
            inputs_schema,
            selected_commands: Some(commands),
        })
    }
}

// Both operation encodings bind semantics to the immutable admitted interface.
// Neither asks the model to repeat its revision digest.
fn require_current_work_interface(prepared: &Prepared) -> Result<()> {
    let stale = || {
        RuntimeError::NotReady(
            "unknown, unimplemented, or stale capability; no intent admitted".into(),
        )
    };
    let retained = prepared.work_interface.as_ref().ok_or_else(stale)?;
    let commands = retained.selected_commands.as_ref().ok_or_else(stale)?;
    let current = WorkInterface::selected(commands.clone())?;
    let retained_schema = serde_json::to_vec(&retained.inputs_schema)?;
    require(
        prepared.request.mode == Mode::Ordinary
            && retained.capability_id == current.capability_id
            && retained.invocation_contract == current.invocation_contract
            && retained.binding_revision == current.binding_revision
            && retained_schema == serde_json::to_vec(&current.inputs_schema)?,
        "admitted work interface is stale or unavailable",
    )
}

// Resolving this selector grants no authority. Both consumers still apply their
// existing request-only diagnostic or full current-state authorization checks.
pub(super) fn resolved_work_operation<'a>(
    prepared: &Prepared,
    operation: &'a p::Operation,
) -> Result<Option<(&'a str, &'a Value, &'a [String])>> {
    let stale = || {
        RuntimeError::NotReady(
            "unknown, unimplemented, or stale capability; no intent admitted".into(),
        )
    };
    match operation {
        p::Operation::Effect {
            id,
            capability_id,
            inputs,
            depends_on,
        } => {
            if capability_id == crate::computation::PROFILE || capability_id == crate::http_fetch::PROFILE || capability_id == crate::host_command::PROFILE {
                return Ok(None);
            }
            if capability_id != "work.command.v1" {
                return Err(stale());
            }
            require_current_work_interface(prepared)?;
            Ok(Some((id, inputs, depends_on)))
        }
        p::Operation::WorkCommand {
            id,
            inputs,
            depends_on,
        } => {
            require_current_work_interface(prepared)?;
            Ok(Some((id, inputs, depends_on)))
        }
        _ => Ok(None),
    }
}

// This preflight reads only the exact admitted prompt and authored response. It
// must run before current-state checks: arbitrary Board failures still have
// unknown provenance and must never inherit this request-only diagnostic scope.
pub(super) fn check_supplied_operation_inputs(prepared: &Prepared, decision: &p::Decision) -> Result<()> {
    if prepared.request.mode != Mode::Ordinary
        || decision
            .operations
            .iter()
            .any(|operation| matches!(operation, p::Operation::CharacterAdopt { .. }))
    {
        // Character adoption must establish its fence before considering other
        // actions. Malformed fenced inputs cannot reject that character unit.
        return Ok(());
    }
    for (index, operation) in decision.operations.iter().enumerate() {
        if host_tools::is_host_command(operation) {
            host_tools::validate_inputs(prepared, decision, operation)?;
        } else if http_tools::is_http_fetch(operation) {
            http_tools::validate_inputs(prepared, operation)?;
        } else if tools::is_computation(operation) {
            tools::validate_inputs(prepared, decision, operation)?;
        } else if let Some((_, inputs, _)) = resolved_work_operation(prepared, operation)? {
            // Parsing and input validation consult no current Board or source
            // state. Keep their rejection bound to the admitted request, so an
            // existing continuation can receive it without an operator resume.
            action_at(inputs, &format!("operations[{index}].inputs"))?;
        }
    }
    Ok(())
}

// Citation identities also depend only on the exact admitted input and response.
pub(super) fn check_supplied_citation_namespace(prepared: &Prepared, decision: &p::Decision) -> Result<()> {
    let mismatch = (|| -> Option<bool> {
        let control = request_context::decode(prepared).ok()?.control;
        if prepared.request.mode != Mode::Ordinary
            || control["invocation_id"] != prepared.request.id
            || control["actor"] != prepared.request.persona
            || control["work_id"] != prepared.request.work
            || control["mode"] != "ordinary"
        {
            return None;
        }
        let mut formal = control["human_evidence"]
            .as_object()?
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        if let Some(model) = control.get("model_evidence") {
            formal.extend(model.as_object()?.keys().cloned());
        }
        // Cross-check the retained supply list against bodies actually projected
        // into this prompt. Legacy/malformed material grants no new diagnostic.
        let supplied = control["actual_observations"]
            .as_array()?
            .iter()
            .filter_map(|observation| observation["id"].as_str())
            .filter(|id| {
                prepared
                    .supplied_observations
                    .iter()
                    .any(|value| value == id)
            })
            .collect::<BTreeSet<_>>();
        for operation in &decision.operations {
            let Ok(Some((_, inputs, _))) = resolved_work_operation(prepared, operation) else {
                continue;
            };
            match action(inputs).ok()? {
                WorkAction::RecordModelEvidence { id, .. } => {
                    // This exempts an earlier authored inner ID; it does not
                    // accept the record or prove its evidence is available.
                    formal.insert(id);
                }
                WorkAction::Judge { claims, .. }
                    if claims.values().any(|claim| {
                        claim
                            .evidence
                            .iter()
                            .any(|id| supplied.contains(id.as_str()) && !formal.contains(id))
                    }) =>
                {
                    return Some(true)
                }
                WorkAction::Assess { evidence, .. }
                    if evidence
                        .iter()
                        .any(|id| supplied.contains(id.as_str()) && !formal.contains(id)) =>
                {
                    return Some(true)
                }
                _ => (),
            }
        }
        Some(false)
    })();
    require(
        mismatch != Some(true),
        "claim evidence identities: supplied observation reference not supplied as formal work evidence",
    )
}

// Like the citation preflight, this reads only the admitted request and authored
// response. Current release, delivery, consent and authority checks remain in
// require_supplied and WorkBoard; their diagnostics keep their original scope.
pub(super) fn check_supplied_closure_record(prepared: &Prepared, decision: &p::Decision) -> Result<()> {
    if prepared.request.mode != Mode::Ordinary
        || decision
            .operations
            .iter()
            .any(|operation| matches!(operation, p::Operation::CharacterAdopt { .. }))
    {
        // An effective character change fences work commands. Without consulting
        // current state, do not reject its character unit for a fenced CloseGoal.
        return Ok(());
    }
    let missing = (|| -> Option<bool> {
        let control = request_context::decode(prepared).ok()?.control;
        if control["invocation_id"] != prepared.request.id
            || control["actor"] != prepared.request.persona
            || control["work_id"] != prepared.request.work
            || control["mode"] != "ordinary"
        {
            return None;
        }
        let mut supplied_releases = BTreeSet::new();
        if let Some(readiness) = control.get("closure_readiness") {
            // Omission is the documented absence of supplied records. Present
            // but malformed metadata is unknown, never a typed missing record.
            let records = readiness.as_object()?.get("records")?.as_array()?;
            for record in records {
                let record = record.as_object()?;
                let release = record.get("release")?.as_str()?;
                p::check_id(release, "closure_readiness.release").ok()?;
                serde_json::from_value::<Vec<w::Delivery>>(
                    record.get("delivery_receipts")?.clone(),
                )
                .ok()?;
                serde_json::from_value::<Vec<w::StakeholderDecision>>(
                    record.get("stakeholder_decisions")?.clone(),
                )
                .ok()?;
                if !supplied_releases.insert(release.to_owned()) {
                    return None;
                }
            }
        }
        for operation in &decision.operations {
            let Ok(Some((_, inputs, _))) = resolved_work_operation(prepared, operation) else {
                continue;
            };
            let Ok(WorkAction::CloseGoal { release }) = action(inputs) else {
                continue;
            };
            if !supplied_releases.contains(&release) {
                return Some(true);
            }
        }
        Some(false)
    })();
    if missing == Some(true) {
        Err(RuntimeError::ClosureRecordNotSupplied)
    } else {
        Ok(())
    }
}

pub(super) fn action(value: &Value) -> Result<WorkAction> {
    action_at(value, "inputs")
}

pub(super) fn action_at(value: &Value, section: &str) -> Result<WorkAction> {
    let object = |value: &Value| -> Result<()> {
        require(
            value.is_object(),
            "work input requires an object at each typed object boundary",
        )
    };
    let artifact_map = |value: &Value| -> Result<()> {
        object(value)?;
        for artifact in value.as_object().expect("checked object").values() {
            object(artifact)?;
        }
        Ok(())
    };
    object(value)?;
    arrangements::validate_objects(value)?;
    match value["kind"].as_str() {
        Some("invite") => object(&value["terms"])?,
        Some("put_artifact") => {
            object(&value["subject"])?;
            if !value["base"].is_null() {
                object(&value["base"])?;
            }
        }
        Some("assess" | "record_model_evidence") => object(&value["artifact"])?,
        Some("judge") => {
            artifact_map(&value["artifacts"])?;
            object(&value["claims"])?;
            for claim in value["claims"]
                .as_object()
                .expect("checked object")
                .values()
            {
                object(claim)?;
            }
        }
        Some("decide_shared") => artifact_map(&value["artifacts"])?,
        _ => {}
    }
    // Every input type denies unknown fields. Optional fields follow the schema's
    // absent/null equivalence. BTreeSet deserialization alone would silently
    // remove duplicates; check raw cardinality while allowing any unique order.
    let parsed: WorkAction = serde_json::from_value(value.clone())
        .map_err(|error| work_input_diagnostics::enrich(value, error, section))?;
    arrangements::validate_action(value, &parsed)?;
    questions::validate(&parsed)?;
    let unique = |raw: &Value, count: usize| -> Result<()> {
        require(
            raw.as_array().is_some_and(|items| items.len() == count),
            "work input set members must be unique",
        )
    };
    match &parsed {
        WorkAction::ResolveRequesterFeedback { observation, reason, .. } => {
            p::check_id(observation, "resolve_requester_feedback.observation")?;
            text(reason, 4096)?;
        }
        WorkAction::AccountPeerFeedback { observation, reason, .. } => {
            p::check_id(observation, "account_peer_feedback.observation")?;
            text(reason, 4096)?;
        }
        WorkAction::RegisterMessageWait { id, from } => {
            p::check_id(id, "message_wait.id")?;
            identity(from)?;
        }
        WorkAction::Handoff { offer, .. } => p::check_id(offer, "handoff.offer")?,
        WorkAction::PutArtifact {
            artifact, subject, ..
        } => {
            p::check_id(artifact, "put_artifact.artifact")?;
            p::check_reference(subject, "put_artifact.subject")?;
        }
        WorkAction::Invite { offer, terms, .. } => {
            p::check_id(offer, "invite.offer")?;
            unique(&value["terms"]["outcomes"], terms.outcomes.len())?;
            unique(&value["terms"]["review_roles"], terms.review_roles.len())?;
        }
        WorkAction::RecordModelEvidence {
            id,
            artifact,
            outcome,
            explanation,
            limitations,
        } => {
            p::check_id(id, "record_model_evidence.id")?;
            p::check_id(outcome, "record_model_evidence.outcome")?;
            artifact.native()?;
            text(explanation, 16_384)?;
            for limitation in limitations {
                text(limitation, 4096)?;
            }
        }
        WorkAction::Assess { evidence, .. } => unique(&value["evidence"], evidence.len())?,
        WorkAction::Judge { claims, .. } => {
            for (id, claim) in claims {
                unique(&value["claims"][id]["evidence"], claim.evidence.len())?;
            }
        }
        WorkAction::DeliverRelease { recipients, .. } => {
            unique(&value["recipients"], recipients.len())?;
        }
        _ => {}
    }
    Ok(parsed)
}

#[allow(clippy::too_many_arguments)] // Exact observation payload and its separate qualified roots.
pub(super) fn add_observation(
    state: &mut State,
    prepared: &Prepared,
    suffix: &str,
    kind: &str,
    payload: Value,
    sources: Vec<f::Reference>,
    qualified_roots: Vec<f::Reference>,
    now: i64,
) -> Result<()> {
    let id = observation_id(&prepared.request.id, kind, suffix);
    require(
        !state.observations.contains_key(&id)
            && !state.observations.contains_key(&composite_id(
                "observation",
                &[&prepared.request.id, kind, suffix],
            )),
        "observation identity conflict",
    )?;
    let mut exposure = prepared_exposure(prepared)?.clone();
    exposure.sources.extend(sources.iter().cloned());
    // Recording an actual observation preserves confidentiality lineage even
    // when this decision makes an input ineligible. Later supply still checks
    // ordinary applicability and complete qualified roots in render_mode.
    let exposure = warnings::confidentiality(state, &exposure)?;
    state.observations.insert(
        id.clone(),
        Observation {
            id: id.clone(),
            actor: prepared.request.persona.clone(),
            work: prepared.request.work.clone(),
            invocation: Some(prepared.request.id.clone()),
            kind: kind.into(),
            at_unix: now,
            payload,
            sources,
            exposure: Some(exposure),
            qualified_roots,
            qualification_sources: None,
        },
    );
    state
        .personas
        .get_mut(&prepared.request.persona)
        .unwrap()
        .focus
        .get_mut(&prepared.request.work)
        .unwrap()
        .pending_observations
        .push(id);
    Ok(())
}

pub(super) fn validate_messages(
    state: &State,
    prepared: &Prepared,
    decision: &p::Decision,
    now: i64,
) -> Result<()> {
    let mut recipients = Vec::new();
    for operation in &decision.operations {
        if let p::Operation::Communicate { recipient, reference_handles, reference_operations, .. } = operation {
            message_references::from_input(prepared, reference_handles)?;
            for id in reference_operations {
                p::saved_file_reference(&decision.operations, id, None)?;
            }
            recipients.push(recipient);
        }
    }
    if let p::ReplyDisposition::Authored { audience, reference_handles, reference_operations, .. } = &decision.reply {
        message_references::from_input(prepared, reference_handles)?;
        for id in reference_operations {
            p::saved_file_reference(&decision.operations, id, None)?;
        }
        recipients.extend(audience);
    }
    for recipient in recipients {
        communication_recipient(state, prepared, recipient, now)?;
    }
    Ok(())
}

fn communication_recipient(
    state: &State,
    prepared: &Prepared,
    recipient: &str,
    now: i64,
) -> Result<f::Admission> {
    optional_activity::require_recipient(state, &prepared.request.work, recipient)?;

    if !state.personas.contains_key(recipient) && !state.config.local_recipients.contains(recipient) {
        return Err(held(format!(
            "message recipient {recipient:?} has no configured local inbox"
        )));
    }
    let mut recipient_admission = admission(&state.personas[&prepared.request.persona], now);
    recipient_admission.audience = BTreeSet::from([recipient.to_owned()]);
    if let Some(persona) = state.personas.get(recipient) {
        recipient_admission.principal = persona.seed.id.clone();
        recipient_admission.destination = persona.seed.destination.clone();
    }
    require(
        exposure_permitted(state, prepared_exposure(prepared)?, &recipient_admission),
        "communication would disclose restricted supplied material",
    )?;
    Ok(recipient_admission)
}

pub(super) fn deposit_message(
    state: &mut State,
    prepared: &Prepared,
    suffix: &str,
    recipient: &str,
    subject: &str,
    body: &str,
    references: &message_references::References,
    now: i64,
) -> Result<()> {
    deposit_message_for_thread(state, prepared, suffix, recipient, subject, body, references, None, now)
}

pub(super) fn deposit_message_for_thread(
    state: &mut State,
    prepared: &Prepared,
    suffix: &str,
    recipient: &str,
    subject: &str,
    body: &str,
    references: &message_references::References,
    thread_work: Option<&str>,
    now: i64,
) -> Result<()> {
    if let Some(work) = thread_work {
        require(state.work_meta.contains_key(work), "message thread work unavailable")?;
    }
    let mut lineage = prepared.sources.clone();
    let mut exposure = prepared_exposure(prepared)?.clone();
    if !references.files.is_empty() {
        // Explicit citations need current communication and source permission.
        // Generated shared-question notifications have their own visibility
        // checks and supply no citation handles.
        let recipient_admission = communication_recipient(state, prepared, recipient, now)?;
        let attached = references.files.iter().map(file_reference).collect::<Result<Vec<_>>>()?;
        lineage.extend(attached.iter().cloned());
        lineage.sort();
        lineage.dedup();
        exposure.sources.extend(attached);
        exposure.sources.sort();
        exposure.sources.dedup();
        require(
            exposure_permitted(state, &exposure, &recipient_admission),
            "message references would disclose unavailable source material",
        )?;
    }
    let parts = [prepared.request.id.as_str(), suffix, recipient];
    let id = bounded_composite_id("message", &parts);
    let legacy = composite_id("message", &parts);
    require(
        !state.messages.contains_key(&id)
            && !state.observations.contains_key(&id)
            && !state.messages.contains_key(&legacy)
            && !state.observations.contains_key(&legacy),
        "message or observation identity conflict",
    )?;
    let message = Message {
        id: id.clone(),
        record_format: Some(history::MESSAGE_RECORD_V3.into()),
        sender: prepared.request.persona.clone(),
        recipient: recipient.into(),
        work: prepared.request.work.clone(),
        thread_work: thread_work.map(str::to_owned),
        invocation: prepared.request.id.clone(),
        subject: subject.into(),
        text: body.into(),
        file_references: references.files.clone(),
        history_references: references.history.clone(),
        lineage,
        local_deposit_only: true,
        exposure: Some(exposure),
    };
    state.messages.insert(id.clone(), message.clone());
    let receiving_work = requester_results::message_observation_work(state, &message)?;
    if let Some(persona) = state.personas.get_mut(recipient) {
        // Keep the original message scope. An exact child reply is observed in
        // its requester's parent focus. Deposit grants no participation or
        // automatic resume; it may satisfy an already authored message wait.
        let focus = persona
            .focus
            .entry(receiving_work.clone())
            .or_default();
        focus.pending_observations.push(id.clone());
        state.observations.insert(id.clone(), Observation { id, actor: recipient.into(), work: receiving_work.clone(),
            invocation: Some(prepared.request.id.clone()),
            kind: requester_results::message_observation_kind(&message, &receiving_work).into(), at_unix: now,
            payload: json!({"id":message.id,"sender":message.sender,"recipient":message.recipient,
                "work":message.work,"thread_work":message.thread_work,"receiving_work":receiving_work,"invocation":message.invocation,"subject":message.subject,"text":message.text,
                "file_references":message.file_references,
                "history_references":message.history_references,
                "local_deposit_only":true}), sources: message.lineage.clone(),
            exposure: message.exposure.clone(), qualified_roots: Vec::new(), qualification_sources: None });
    }
    satisfy_message_wait(state, &message, None, now)?;
    // The sender receives evidence of the same atomic local deposit. This is
    // queued for its next admitted input, independently of recipient attention
    // and the sender's choice to continue or stop.
    add_observation(
        state,
        prepared,
        &message.id,
        "local_message_deposit",
        json!({"message_id":message.id,"message_sha256":digest(&serde_json::to_value(&message)?)?,
            "sender":message.sender,"recipient":message.recipient,
            "work":message.work,"invocation":message.invocation,"subject":message.subject,
            "thread_work":message.thread_work,"receiving_work":receiving_work,
            "text_sha256":s::sha256_bytes(message.text.as_bytes()),
            "file_references":message.file_references,
            "history_references":message.history_references,
            "local_deposit_only":true,"recipient_attention":"unestablished",
            "recipient_acceptance":"unestablished","replay_authorized":false}),
        message.lineage.clone(),
        Vec::new(),
        now,
    )?;
    Ok(())
}

fn satisfy_message_wait(
    state: &mut State,
    message: &Message,
    registered_by: Option<&str>,
    now: i64,
) -> Result<()> {
    let work = requester_results::message_observation_work(state, message)?;
    let current = state.board.work(&w::WorkId(work.clone()))?;
    let candidate = state.work_meta[&work].message_waits.values().find(|wait| {
        wait.observation_id().is_none() && wait.actor == message.recipient && wait.from == message.sender
            && registered_by.is_none_or(|invocation| wait.activation_invocation == invocation)
            && wait.activation_invocation != message.invocation
            && message_wait_visible(state, &work, wait, &message.recipient, now)
            && state.personas[&message.recipient].focus.get(&work).is_some_and(|focus|
                focus.ordinary_continuation && matches!(focus.continuation, Some(p::Continuation::Wait { .. })))
            && current.participants.get(&w::PersonaId(message.recipient.clone()))
                .and_then(|participant| participant.continuation.as_ref())
                .is_some_and(|next| next.waits_for(&wait.key.dependency))
    }).cloned();
    let Some(mut wait) = candidate else {
        return Ok(());
    };
    wait.message = Some(message.id.clone());
    if !message_wait_visible(state, &work, &wait, &message.recipient, now) {
        return Ok(());
    }
    let event = w::Event {
        key: wait.key.clone(),
        observation: w::ExactRef::new(&message.id, 1, &serde_json::to_vec(message)?),
    };
    let context = w::RuntimeContext::from_runtime(
        w::WorkId(work.clone()),
        current.version,
        current.mandate().authority.clone(),
        w::Origin::Persona(w::PersonaId(message.sender.clone())),
        w::RuntimeRight::Observation,
    );
    state.board.observe(
        &context,
        w::RuntimeOperation::EventFor {
            event,
            participants: BTreeSet::from([w::PersonaId(message.recipient.clone())]),
        },
    )?;
    state
        .work_meta
        .get_mut(&work)
        .unwrap()
        .message_waits
        .insert(wait.id.clone(), wait);
    Ok(())
}

pub(super) fn work_ref(work: &str, label: &str, value: &str) -> Result<w::ExactRef> {
    text(value, 32_768)?;
    Ok(w::ExactRef::new(
        format!("{work}/{label}"),
        1,
        value.as_bytes(),
    ))
}

pub(super) fn observe(
    state: &mut State,
    operator: &str,
    work: &str,
    right: w::RuntimeRight,
    operation: w::RuntimeOperation,
) -> Result<()> {
    let wid = w::WorkId(work.into());
    let current = state.board.work(&wid)?;
    let context = w::RuntimeContext::from_runtime(
        wid,
        current.version,
        current.mandate().authority.clone(),
        w::Origin::Human(operator.into()),
        right,
    );
    state.board.observe(&context, operation)?;
    Ok(())
}

pub fn offer_revision(work: &w::Work, offer: &w::RecordId) -> Result<String> {
    let offer_value = work.offers.get(offer).ok_or_else(|| held("offer absent"))?;
    digest(&(
        "offered-terms-v1",
        offer,
        &offer_value.to,
        &offer_value.terms,
        work.mandate(),
    ))
}

fn supplied_offer_revision(
    prepared: &Prepared,
    work: &w::Work,
    id: &w::RecordId,
) -> Result<String> {
    let current = work.offers.get(id).ok_or_else(|| held("offer absent"))?;
    let revision = offer_revision(work, id)?;
    let control = request_context::decode(prepared)?.control;
    require(
        control["actor"].as_str() == Some(prepared.request.persona.as_str())
            && control["work_id"].as_str() == Some(prepared.request.work.as_str())
            && control["invocation_id"].as_str() == Some(prepared.request.id.as_str())
            && control["work_version"] == serde_json::to_value(prepared.work_version)?,
        "responsibility offer supply ownership mismatch",
    )?;
    let terms = serde_json::to_value(&current.terms)?;
    require(
        control["own_pending_offers"].as_array().is_some_and(|offers| {
            offers.iter().any(|offer| {
                offer["id"].as_str() == Some(id.0.as_str())
                    && offer["terms_revision"].as_str() == Some(revision.as_str())
                    && offer["terms"] == terms
            })
        }),
        "exact responsibility offer was not supplied or its terms changed",
    )?;
    Ok(revision)
}

fn candidate(work: &w::Work, artifacts: &BTreeMap<String, ArtifactKey>) -> Result<w::Candidate> {
    Ok(w::Candidate {
        mandate_revision: work.current_mandate,
        artifacts: artifacts
            .iter()
            .map(|(id, a)| Ok((w::OutcomeId(id.clone()), a.native()?)))
            .collect::<Result<_>>()?,
    })
}

fn continuation(
    work: &w::Work,
    requested: &p::Continuation,
    registrations: &[MessageWait],
) -> Result<w::Continuation> {
    Ok(match requested {
        p::Continuation::Immediate { purpose } => w::Continuation::Immediate {
            purpose: purpose.clone(),
        },
        p::Continuation::ReconsiderAt {
            not_before_unix,
            purpose,
        } => w::Continuation::ReconsiderAt {
            not_before: *not_before_unix,
            purpose: purpose.clone(),
        },
        p::Continuation::Pause { reason } => w::Continuation::Paused {
            reason: reason.clone(),
        },
        p::Continuation::Stop { reason } if work.need.optional_activity.is_some() => w::Continuation::Ended {
            reason: format!("Voluntary optional participation ended: {reason}"),
        },
        p::Continuation::Stop { reason } => w::Continuation::Paused {
            reason: format!("Local stop; responsibility retained: {reason}"),
        },
        p::Continuation::Wait {
            dependency_ids,
            deadline_unix,
            reason,
        } => {
            require(
                !dependency_ids.is_empty(),
                "wait requires at least one exact registered dependency",
            )?;
            let dependencies = dependency_ids
                .iter()
                .map(|id| {
                    registrations.iter().find(|wait| &wait.id == id)
                        .map(|wait| wait.key.dependency.clone())
                        .or_else(|| {
                            work.dependencies.iter()
                                .find(|d| d.key.epoch == work.version.epoch && &d.key.dependency.id == id)
                                .map(|d| d.key.dependency.clone())
                        })
                        .ok_or_else(|| held("wait dependency is not registered"))
                })
                .collect::<Result<BTreeSet<_>>>()?;
            if dependencies.len() == 1 {
                w::Continuation::Wait {
                    dependency: dependencies.into_iter().next().unwrap(),
                    deadline: *deadline_unix,
                    purpose: reason.clone(),
                }
            } else {
                w::Continuation::WaitAny {
                    dependencies,
                    deadline: *deadline_unix,
                    purpose: reason.clone(),
                }
            }
        }
    })
}

pub(super) fn apply_work_actions(
    state: &mut State,
    pre_response: &State,
    prepared: &Prepared,
    decision: &p::Decision,
    actions: &BTreeMap<String, WorkAction>,
    proposals: &BTreeMap<String, String>,
    now: i64,
) -> Result<()> {
    let wid = w::WorkId(prepared.request.work.clone());
    let initial = state.board.work(&wid)?.clone();
    let actor = w::PersonaId(prepared.request.persona.clone());
    let a = admission(&state.personas[&actor.0], now);
    let corpus = corpus(state, &a)?;
    let mut commands = Vec::new();
    let mut artifact_sources = Vec::new();
    let mut model_evidence = Vec::new();
    let mut deliveries = Vec::new();
    let mut message_registrations: Vec<MessageWait> = Vec::new();
    for operation in &decision.operations {
        match operation {
            p::Operation::Responsibility {
                offer_id,
                work_id,
                terms_revision,
                disposition,
                reason,
                ..
            } => {
                require(
                    work_id == &wid.0,
                    "responsibility operation targets a different work",
                )?;
                let offer = w::RecordId(offer_id.as_ref()
                    .ok_or_else(|| invalid("responsibility.offer_id is required"))?.clone());
                let current = initial
                    .offers
                    .get(&offer)
                    .ok_or_else(|| held("responsibility.offer_id must name the exact supplied offer"))?;
                let supplied_revision = supplied_offer_revision(prepared, &initial, &offer)?;
                require(
                    current.to == actor,
                    "responsibility.offer_id names an offer for a different persona",
                )?;
                require(
                    terms_revision.as_ref().is_none_or(|revision| revision == &supplied_revision),
                    "responsibility.terms_revision differs from the exact supplied terms; copy the complete supplied revision, or omit terms_revision/use null to bind those supplied terms",
                )?;
                require(
                    disposition != "accept" || initial.current_arrangement.is_none(),
                    "joining requires explicit current arrangement consent: use work command accept_arranged_offer with the supplied offer, terms_revision and CONTROL.arrangements.current_exact; Responsibility accept supplies no arrangement consent",
                )?;
                commands.push(match disposition.as_str() {
                    "accept" => w::Command::Accept {
                        offer,
                        exact_terms: current.terms.clone(),
                    },
                    "decline" => w::Command::Decline {
                        offer,
                        reason: reason.clone(),
                    },
                    _ => return Err(held("responsibility disposition must be accept or decline")),
                });
            }
            operation if tools::is_computation(operation) || http_tools::is_http_fetch(operation) || host_tools::is_host_command(operation) => (),
            p::Operation::Effect { id, .. } | p::Operation::WorkCommand { id, .. } => match actions
                .get(id)
                .ok_or_else(|| held("capability was not validated"))?
            {
                action @ (WorkAction::AskQuestion(_) | WorkAction::ReadQuestion { .. } | WorkAction::AnswerQuestion(_)
                    | WorkAction::ConcludeQuestion(_)) => {
                    questions::apply(state, prepared, id, action, now)?;
                }
                WorkAction::ResolveRequesterFeedback { observation, disposition, reason } => {
                    requester_feedback::resolve(state, prepared, observation, disposition, reason, now)?;
                }
                WorkAction::AccountPeerFeedback { observation, disposition, reason } => {
                    peer_feedback::account(state, prepared, observation, disposition, reason, now)?;
                }
                WorkAction::RegisterMessageWait { id, from } => {
                    p::check_id(id, "message_wait.id")?;
                    identity(from)?;
                    require(
                        !message_registrations.iter().any(|wait| wait.id == *id),
                        "message wait identity is repeated in this response",
                    )?;
                    require(
                        initial.acceptance(&actor).is_some()
                            || commands.iter().any(|command| {
                                matches!(
                                    command,
                                    w::Command::Accept { .. }
                                        | w::Command::AcceptArrangedOffer { .. }
                                )
                            }),
                        "message wait requires accepted responsibility before its operation",
                    )?;
                    require(
                        state.personas.contains_key(from)
                                || (*from == state.work_meta[&wid.0].intake_operator
                                    && state.config.local_recipients.contains(from)),
                        "message wait sender must have a known persona inbox or be the local requester",
                    )?;
                    require(
                        matches!(&decision.continuation,
                        p::Continuation::Wait { dependency_ids, .. } if dependency_ids.contains(id)),
                        "register_message_wait requires continuation.kind=wait with its inputs.id in dependency_ids; every new registration must be included",
                    )?;
                    require(!decision.operations.iter().any(|operation| matches!(operation,
                        p::Operation::Responsibility { disposition, .. } if disposition == "decline")),
                        "decline cannot arm a message wait")?;
                    require(
                        !initial
                            .dependencies
                            .iter()
                            .any(|dependency| dependency.key.dependency.id == *id)
                            && !state.work_meta[&wid.0].message_waits.contains_key(id)
                            && !local_evidence::has_pending_dependency(state, &wid.0, id),
                        "message dependency identity already used",
                    )?;
                    check_local_dependency_additions(state, &wid.0, message_registrations.len() + 1)?;
                    let bytes = serde_json::to_vec(&(
                        "persona-message-wait-v1",
                        &wid.0,
                        initial.version.epoch,
                        &initial.mandate().authority,
                        &actor.0,
                        from,
                        &prepared.request.id,
                        id,
                        prepared_exposure(prepared)?,
                    ))?;
                    let wait = MessageWait {
                        id: id.clone(),
                        key: w::EventKey {
                            dependency: w::ExactRef::new(id, 1, &bytes),
                            epoch: initial.version.epoch,
                        },
                        authority: initial.mandate().authority.clone(),
                        actor: actor.0.clone(),
                        from: from.clone(),
                        activation_invocation: prepared.request.id.clone(),
                        exposure: prepared_exposure(prepared)?.clone(),
                        active: true,
                        message: None,
                        requester_observation: None,
                    };
                    // Check visibility after the atomic board response has validated
                    // any preceding acceptance. Merely queuing Accept grants nothing.
                    message_registrations.push(wait);
                }
                WorkAction::Invite { offer, to, terms } => commands.push(w::Command::Invite {
                    id: w::RecordId(offer.clone()),
                    to: w::PersonaId(to.clone()),
                    terms: terms.native(),
                }),
                WorkAction::Handoff { offer, to } => commands.push(w::Command::OfferHandoff {
                    id: w::RecordId(offer.clone()),
                    to: w::PersonaId(to.clone()),
                }),
                WorkAction::ProposeArrangement {
                    id,
                    terms,
                    consent_own,
                } => {
                    commands.push(w::Command::ProposeArrangement {
                        id: w::RecordId(id.clone()),
                        terms: terms.native()?,
                        consent_own: *consent_own,
                    });
                }
                WorkAction::AcceptArrangedOffer {
                    offer,
                    terms_revision,
                    arrangement,
                } => {
                    let (exact_terms, arrangement) = arrangements::require_offer_supplied(
                        state,
                        prepared,
                        offer,
                        terms_revision,
                        arrangement,
                        &a,
                    )?;
                    commands.push(w::Command::AcceptArrangedOffer {
                        offer: w::RecordId(offer.clone()),
                        exact_terms,
                        arrangement,
                    });
                }
                WorkAction::AcceptArrangement { proposal, exact } => {
                    let exact =
                        arrangements::require_supplied(state, prepared, proposal, exact, &a)?;
                    commands.push(w::Command::AcceptArrangement {
                        proposal: w::RecordId(proposal.clone()),
                        exact,
                    });
                }
                WorkAction::DeclineArrangement {
                    proposal,
                    exact,
                    reason,
                } => {
                    let exact =
                        arrangements::require_supplied(state, prepared, proposal, exact, &a)?;
                    commands.push(w::Command::DeclineArrangement {
                        proposal: w::RecordId(proposal.clone()),
                        exact,
                        reason: reason.clone(),
                    });
                }
                WorkAction::PutArtifact {
                    artifact,
                    base,
                    subject,
                } => {
                    let subject = resolve(subject, proposals)?;
                    let reference = file_reference(&subject)?;
                    require(
                        matches!(reference.representation, f::Representation::Utf8 | f::Representation::BytesMetadata)
                            && reference.start.is_none()
                            && reference.end.is_none(),
                        "artifact registration requires a complete UTF-8 or bytes_metadata supporting source",
                    )?;
                    f::assemble(
                        &corpus,
                        std::slice::from_ref(&reference),
                        &[],
                        &[],
                        &a,
                        state.config.context_bytes,
                        0,
                        0,
                    )?;
                    let stored = record(state, &reference)?;
                    require(
                        stored.record.scope == f::Scope::Assets,
                        "work artifacts must retain supporting-asset purpose",
                    )?;
                    commands.push(w::Command::PutArtifact {
                        id: w::ArtifactId(artifact.clone()),
                        base: base.as_ref().map(ArtifactKey::native).transpose()?,
                        bytes: stored.record.bytes.clone(),
                        inputs: BTreeSet::from([w::ExactRef::new(
                            reference.source.clone(),
                            1,
                            &serde_json::to_vec(&reference)?,
                        )]),
                        policy: w::ExactRef::new(
                            stored.record.policy.id.clone(),
                            1,
                            &serde_json::to_vec(&stored.record.policy)?,
                        ),
                    });
                    artifact_sources.push((artifact.clone(), subject));
                }
                WorkAction::RecordModelEvidence {
                    id,
                    artifact,
                    outcome,
                    explanation,
                    limitations,
                } => {
                    let native = artifact.native()?;
                    let current = initial
                        .artifacts
                        .get(&native.id)
                        .ok_or_else(|| held("model evidence artifact absent"))?;
                    require(
                        current.revisions[&current.current].reference == native,
                        "model evidence requires the exact current artifact",
                    )?;
                    let criterion = initial
                        .mandate()
                        .outcomes
                        .get(&w::OutcomeId(outcome.clone()))
                        .ok_or_else(|| held("model evidence outcome absent"))?
                        .criterion
                        .clone();
                    let subject = pre_response.work_meta[&wid.0]
                        .artifact_sources
                        .get(&digest(artifact)?)
                        .ok_or_else(|| held("model evidence artifact source binding absent"))?
                        .clone();
                    let registered_reference = file_reference(&subject)?;
                    require(
                        matches!(registered_reference.representation, f::Representation::Utf8 | f::Representation::BytesMetadata)
                            && registered_reference.start.is_none()
                            && registered_reference.end.is_none(),
                        "model evidence requires the registered artifact's complete text or exact byte metadata",
                    )?;
                    // Record the actual supplied view. Byte metadata can support an
                    // attributed judgment informed by tool observations, without
                    // pretending that the model received or decoded the file body.
                    let full_text = f::Reference::full(&registered_reference.source,
                        &registered_reference.revision, f::Representation::Utf8);
                    let reference = if warnings::reference_was_supplied(prepared, &full_text)? {
                        full_text
                    } else {
                        f::Reference::full(&registered_reference.source, &registered_reference.revision,
                            f::Representation::BytesMetadata)
                    };
                    let before_corpus = crate::runtime::corpus(pre_response, &a)?;
                    let before_bundle = f::assemble(
                        &before_corpus,
                        std::slice::from_ref(&reference),
                        &[],
                        &[],
                        &a,
                        state.config.context_bytes,
                        0,
                        0,
                    )?;
                    let body_proof =
                        warnings::supplied_bundle_proof(prepared, &before_bundle.entries)?;
                    let current_bundle = f::assemble(
                        &corpus,
                        std::slice::from_ref(&reference),
                        &[],
                        &[],
                        &a,
                        state.config.context_bytes,
                        0,
                        0,
                    )?;
                    require(
                        before_bundle.entries == current_bundle.entries,
                        "model evidence qualification bindings changed after the supplied context",
                    )?;
                    let stored = record(pre_response, &reference)?;
                    require(
                        stored.record.scope == f::Scope::Assets
                            && s::sha256_bytes(&stored.record.bytes) == artifact.digest,
                        "model evidence source differs from the registered artifact",
                    )?;
                    let payload = json!({"source_kind":"ModelJudgment","persona":actor.0,
                        "work":wid.0,"invocation":prepared.request.id,"operation":operation.id(),
                        "profile":prepared.request.profile,"synthetic":matches!(prepared.request.profile, Profile::Synthetic),
                        "requested_model":prepared.requested_model,"requested_effort":prepared.requested_effort,
                        "prompt_sha256":prepared.prompt_sha256,"qualified_subject":body_proof,
                        "artifact":artifact,"outcome":outcome,"criterion":criterion,
                        "actual_subject":subject,"body_sha256":artifact.digest,
                        "body_was_supplied":reference.representation == f::Representation::Utf8,
                        "subject_representation":wire_reference(&reference).representation,
                        "metadata_only":reference.representation == f::Representation::BytesMetadata,
                        "explanation":explanation,"limitations":limitations,
                        "semantic_truth_verified_by_runtime":false,"independent_assurance":false,
                        "execution_or_measurement":false});
                    let exact = w::ExactRef::new(
                        composite_id("model-evidence", &[&wid.0, id]),
                        1,
                        &serde_json::to_vec(&payload)?,
                    );
                    commands.push(w::Command::RecordModelEvidence {
                        id: w::RecordId(id.clone()),
                        artifact: native,
                        outcome: w::OutcomeId(outcome.clone()),
                        exact,
                    });
                    model_evidence.push((id.clone(), payload));
                }
                WorkAction::Assess {
                    id,
                    artifact,
                    outcome,
                    role,
                    evidence,
                    passes,
                    explanation,
                    limitations,
                } => {
                    let criterion = initial
                        .mandate()
                        .outcomes
                        .get(&w::OutcomeId(outcome.clone()))
                        .ok_or_else(|| held("assessment outcome absent"))?
                        .criterion
                        .clone();
                    commands.push(w::Command::Assess(w::AssessmentInput {
                        id: w::RecordId(id.clone()),
                        artifact: artifact.native()?,
                        criterion,
                        role: w::RoleId(role.clone()),
                        evidence: evidence.iter().cloned().map(w::RecordId).collect(),
                        passes: *passes,
                        explanation: explanation.clone(),
                        limitations: limitations.clone(),
                    }));
                }
                WorkAction::Judge {
                    id,
                    artifacts,
                    sufficient,
                    claims,
                    explanation,
                } => commands.push(w::Command::Judge(w::JudgmentInput {
                    id: w::RecordId(id.clone()),
                    candidate: candidate(&initial, artifacts)?,
                    sufficient: *sufficient,
                    claims: claims
                        .iter()
                        .map(|(id, c)| {
                            (
                                w::OutcomeId(id.clone()),
                                w::Claim {
                                    met: c.met,
                                    explanation: c.explanation.clone(),
                                    evidence: c.evidence.iter().cloned().map(w::RecordId).collect(),
                                },
                            )
                        })
                        .collect(),
                    explanation: explanation.clone(),
                })),
                WorkAction::DecideShared { id, artifacts } => {
                    commands.push(w::Command::DecideShared {
                        id: w::RecordId(id.clone()),
                        candidate: candidate(&initial, artifacts)?,
                    })
                }
                WorkAction::Release { id, shared } => commands.push(w::Command::Release {
                    id: w::RecordId(id.clone()),
                    shared: w::RecordId(shared.clone()),
                }),
                WorkAction::CloseGoal { release } => {
                    closure_readiness::require_supplied(state, prepared, release, now)?;
                    commands.push(w::Command::CloseGoal {
                        release: w::RecordId(release.clone()),
                    });
                }
                WorkAction::DeliverRelease {
                    release,
                    recipients,
                } => {
                    require(
                        initial.acceptance(&actor).is_some()
                            || commands.iter().any(|command| {
                                matches!(
                                    command,
                                    w::Command::Accept { .. }
                                        | w::Command::AcceptArrangedOffer { .. }
                                )
                            }),
                        "local delivery requires accepted responsibility before its operation",
                    )?;
                    require(
                        initial.releases.contains_key(&w::RecordId(release.clone()))
                            || commands.iter().any(|command| {
                                matches!(command,
                                w::Command::Release { id, .. } if id.0 == *release)
                            }),
                        "delivery release must exist before its operation",
                    )?;
                    deliveries.push((id.clone(), release.clone(), recipients.clone()));
                }
            },
            _ => (),
        }
    }
    // Declining a new offer does not end an already accepted responsibility.
    let declining_only = initial.acceptance(&actor).is_none()
        && !commands.is_empty()
        && commands
            .iter()
            .all(|c| matches!(c, w::Command::Decline { .. }));
    // A pending invitation is not an accepted commitment. Permit an explicit
    // local stop without work commands (for example, a clarification reply)
    // without coercing acceptance or fabricating an accepted responsibility.
    let stopping_unaccepted = initial.acceptance(&actor).is_none()
        && commands.is_empty()
        && matches!(decision.continuation, p::Continuation::Stop { .. });
    let next = if stopping_unaccepted
        || (declining_only && matches!(decision.continuation, p::Continuation::Stop { .. }))
    {
        w::Continuation::Ended {
            reason: "Explicit local stop; no unaccepted responsibility is inferred".into(),
        }
    } else {
        if let p::Continuation::Wait { dependency_ids, .. } = &decision.continuation {
            require(
                dependency_ids.iter().all(|id| {
                    state.work_meta[&wid.0]
                        .local_dependencies
                        .get(id)
                        .is_some_and(|dependency| {
                            dependency.key.epoch == initial.version.epoch
                                && local_dependency_visible(
                                    state, &wid.0, dependency, &actor.0, now,
                                )
                        })
                        || local_evidence::pending_wait_visible(state, &wid.0, id, &actor.0, now)
                        || message_registrations.iter().any(|wait| &wait.id == id)
                        || state.work_meta[&wid.0]
                            .message_waits
                            .get(id)
                            .is_some_and(|wait| {
                                message_wait_visible(state, &wid.0, wait, &actor.0, now)
                            })
                }),
                "wait requires the participant's current permitted local source binding",
            )?;
        }
        continuation(&initial, &decision.continuation, &message_registrations)?
    };
    let observed_events = supplied_local_events(state, prepared, now);
    let context = w::DecisionContext::from_runtime(
        wid.clone(),
        actor.clone(),
        w::InvocationId(prepared.request.id.clone()),
        initial.version,
        initial.mandate().authority.clone(),
        u64::try_from(prepared.at_unix).map_err(|_| invalid("negative work input time"))?,
        BTreeMap::new(),
        observed_events,
    );
    let mut authored_exposure = if commands.is_empty() && message_registrations.is_empty() {
        None
    } else {
        let previous = work_exposure(pre_response, &wid.0)?;
        let mut proposed = work_exposure(state, &wid.0)?;
        extend_exposure(&mut proposed, prepared_exposure(prepared)?);
        let policy = current_policy(
            pre_response,
            &pre_response.work_meta[&wid.0].original.policy_id,
        )?;
        // Shared authorship inherits every supplied restriction. Refuse the
        // whole response if that inheritance would remove an existing
        // participant's core access; never relax the inherited policy instead.
        // Both sides use current policy and time, so an already blocked
        // participant (including current revocation) grants no disclosure right.
        for participant in initial.participants.keys() {
            let persona = pre_response
                .personas
                .get(&participant.0)
                .ok_or_else(|| held("work participant persona absent"))?;
            let recipient = admission(persona, now);
            if policy_permitted(pre_response, policy, &recipient)
                && exposure_permitted(pre_response, &previous, &recipient)
            {
                require(
                    exposure_permitted(state, &proposed, &recipient),
                    "shared command would remove an existing participant's work core access",
                )?;
            }
        }
        Some(proposed)
    };
    let released_ids = commands
        .iter()
        .filter_map(|command| match command {
            w::Command::Release { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let handoff_senders: BTreeSet<String> = commands
        .iter()
        .filter_map(|command| match command {
            w::Command::Accept { offer, .. } => initial.offers[offer]
                .from
                .as_ref()
                .map(|(sender, _)| sender.0.clone()),
            _ => None,
        })
        .collect();
    state.board.apply_response_with_message_waits(
        &context,
        w::DecisionResponse {
            commands,
            continuation: next,
        },
        message_registrations
            .iter()
            .map(|wait| w::MessageWaitRegistration {
                dependency: wait.key.dependency.clone(),
            })
            .collect(),
    )?;
    // The core also enforces the immutable PersonaArranged pool for invitations,
    // handoffs, duty changes and decision holders. Recheck the child envelope
    // before any staged transition can be persisted.
    need_proposals::validate_state(state)?;
    // Capture original arrangement-event lineage before any new projection.
    // This is staged with the board transition; any later failure rolls back both.
    if let Some(inherited) = arrangements::retain_origins(state, &initial, prepared)? {
        let proposed = authored_exposure
            .as_mut()
            .ok_or_else(|| held("arrangement authorship exposure unavailable"))?;
        extend_exposure(proposed, &inherited);
        arrangements::require_preserved_access(
            state,
            pre_response,
            &initial,
            &wid.0,
            proposed,
            now,
        )?;
    }
    // Bind only this response's newly accepted completions. In particular,
    // explicit legacy resume and later evidence ingestion cannot create origin
    // evidence for a previously retained completion. This candidate commits
    // atomically with the board record or rolls back with the complete response.
    let completion_keys = state
        .board
        .work(&wid)?
        .completions
        .get(initial.completions.len()..)
        .ok_or_else(|| held("completion history was not preserved"))?
        .iter()
        .map(|completion| {
            require(
                completion.by.persona == actor
                    && completion.by.invocation.0 == prepared.request.id
                    && completion.by.version == initial.version,
                "new completion attribution differs from this admission",
            )?;
            closure_readiness::completion_key(&wid.0, &completion.release, &completion.by)
        })
        .collect::<Result<Vec<_>>>()?;
    if !completion_keys.is_empty() {
        let inherited = authored_exposure
            .as_ref()
            .ok_or_else(|| held("completion authorship exposure unavailable"))?;
        let immutable = expanded_exposure(state, inherited)?;
        let bindings = &mut state
            .work_meta
            .get_mut(&wid.0)
            .unwrap()
            .completion_exposures;
        for key in completion_keys {
            if let Some(existing) = bindings.get(&key) {
                require(
                    digest(existing)? == digest(&immutable)?,
                    "immutable completion exposure conflict",
                )?;
            } else {
                bindings.insert(key, immutable.clone());
            }
        }
    }
    let registered_message_wait = !message_registrations.is_empty();
    for wait in message_registrations {
        require(
            message_wait_visible(state, &wid.0, &wait, &actor.0, now),
            "message wait sender grant, audience or exposure unavailable",
        )?;
        state
            .work_meta
            .get_mut(&wid.0)
            .unwrap()
            .message_waits
            .insert(wait.id.clone(), wait);
    }
    invalidate_replaced_message_waits(state, &wid.0)?;
    // An ordinary peer reply, including a child reply under its sealed scope,
    // can be deposited while this model call runs,
    // before its chosen wait exists. Match only arrivals after the sealed inbox
    // boundary and only this response's new registrations. Earlier inbox
    // messages, Stop/Pause and unrelated waits acquire no new event. The exact
    // message remains queued and unobserved until the next admitted input.
    if registered_message_wait {
        for message in decision_scope::deferred_peer_messages(pre_response, prepared) {
            satisfy_message_wait(state, message, Some(&prepared.request.id), now)?;
        }
        for (observation_id, requester) in
            decision_scope::deferred_requester_observations(pre_response, prepared)
        {
            if state
                .observations
                .get(observation_id)
                .is_some_and(|obs| obs.at_unix <= now)
            {
                requester_wait::satisfy(state, observation_id, requester, now)?;
            }
        }
    }
    // An accepted exact handoff ends the sender's participation. Synchronize
    // its runtime admission flags in the same transaction, without rewriting
    // its historical authored continuation or granting a replacement role.
    for sender in handoff_senders {
        if let Some(focus) = state
            .personas
            .get_mut(&sender)
            .and_then(|persona| persona.focus.get_mut(&wid.0))
        {
            focus.permit = false;
            focus.ordinary_continuation = false;
            focus.explicit_resume_permit = false;
        }
    }
    if let Some(exposure) = authored_exposure {
        state.work_meta.get_mut(&wid.0).unwrap().exposure = Some(exposure);
    }
    // An ephemeral primary cannot recover a generated release identity from
    // retained work state unless an ordinary request actually supplies it.
    // Keep this an exact actor-visible observation, not a work-wide inventory,
    // artifact-body read, semantic judgment or automatic completion action.
    for id in released_ids {
        let current = state.board.work(&wid)?;
        let payload = json!({"release":id,"record":current.releases[&id],
            "work_version_at_observation":current.version,"metadata_only":true});
        add_observation(
            state,
            prepared,
            &id.0,
            "accepted_work_release",
            payload,
            Vec::new(),
            Vec::new(),
            now,
        )?;
    }
    for (id, payload) in model_evidence {
        let record = state.board.work(&wid)?.evidence[&w::RecordId(id.clone())].clone();
        state
            .work_meta
            .get_mut(&wid.0)
            .unwrap()
            .model_evidence
            .insert(id, json!({"record":record,"judgment":payload}));
    }
    for (artifact, subject) in artifact_sources {
        let work = state.board.work(&wid)?;
        let artifact = &work.artifacts[&w::ArtifactId(artifact)];
        let key = ArtifactKey::from_native(&artifact.revisions[&artifact.current].reference);
        state
            .work_meta
            .get_mut(&wid.0)
            .unwrap()
            .artifact_sources
            .insert(digest(&key)?, subject.clone());
        let mut mapping_exposure = prepared_exposure(prepared)?.clone();
        mapping_exposure.sources.push(file_reference(&subject)?);
        let mapping_exposure = warnings::confidentiality(state, &mapping_exposure)?;
        add_observation(
            state,
            prepared,
            &key.id,
            "accepted_artifact_binding",
            json!({"artifact":key,"source":subject}),
            Vec::new(),
            Vec::new(),
            now,
        )?;
        // Confidentiality lineage is distinct from supplied body references:
        // exposing this mapping must not claim that its asset bytes were read.
        let observation_id =
            observation_id(&prepared.request.id, "accepted_artifact_binding", &key.id);
        state
            .observations
            .get_mut(&observation_id)
            .expect("inserted mapping observation")
            .exposure = Some(mapping_exposure);
    }
    for (operation_id, release_id, recipients) in deliveries {
        require(!recipients.is_empty(), "delivery audience empty")?;
        let release = w::RecordId(release_id.clone());
        require(
            state.board.release_current(&wid, &release),
            "release is not currently supported",
        )?;
        let work = state.board.work(&wid)?;
        let released = work
            .releases
            .get(&release)
            .ok_or_else(|| held("release absent"))?;
        let allowed_recipients = work.mandate().delivery_to.clone();
        let mut package = Vec::new();
        for reference in released.candidate.artifacts.values() {
            let key = ArtifactKey::from_native(reference);
            let subject = state.work_meta[&wid.0]
                .artifact_sources
                .get(&digest(&key)?)
                .ok_or_else(|| held("artifact source binding unavailable"))?;
            let reference_file = file_reference(subject)?;
            for recipient in &recipients {
                if state.personas.contains_key(recipient) {
                    let receiving = communication_recipient(state, prepared, recipient, now)?;
                    require(
                        lineage_permitted(state, std::slice::from_ref(&reference_file), &receiving),
                        "delivery artifact lineage unavailable to persona recipient",
                    )?;
                }
            }
            let recipient_admission = f::Admission {
                audience: recipients.clone(),
                ..a.clone()
            };
            // Seed audience is historical creation metadata, not a delivery gate.
            // Current mandate recipients, known inboxes, supported release and
            // complete source lineage are checked separately in this transaction.
            let delivery_corpus = corpus_for_delivery(state, &recipient_admission)?;
            require(
                exposure_permitted(state, prepared_exposure(prepared)?, &recipient_admission),
                "delivery exposure unavailable",
            )?;
            let assembly = f::assemble(
                &delivery_corpus,
                &[reference_file],
                &[],
                &[],
                &recipient_admission,
                state.config.context_bytes,
                0,
                0,
            )?;
            let references = assembly
                .entries
                .iter()
                .map(|e| e.reference.clone())
                .collect::<Vec<_>>();
            let bundle_json = attributed_context(state, &assembly.rendered_context, &references)?;
            let bundle_sha256 = s::sha256_bytes(bundle_json.as_bytes());
            let bindings = references.iter().map(|r| {
                let stored = record(state, r)?;
                let accepted = state.accepted_bindings.iter().filter(|b|
                    b.source == r.source && b.file_revision == r.revision).collect::<Vec<_>>();
                Ok(json!({"reference":r,"file_qualifications":stored.record.qualifications,"accepted_bindings":accepted}))
            }).collect::<Result<Vec<_>>>()?;
            let binding_sha256 = digest(&(&key, subject, &bundle_sha256, &bindings))?;
            let artifact = state
                .board
                .artifact(&wid, reference)
                .ok_or_else(|| held("exact release artifact absent"))?;
            package.push(json!({"reference":key,"bytes":artifact.bytes,"policy":artifact.policy,"source":subject,
                "qualified_bundle_json":bundle_json,"qualified_bundle_sha256":bundle_sha256,
                "qualification_bindings":bindings,"bundle_binding_sha256":binding_sha256}));
        }
        for recipient in recipients {
            require(
                (state.config.local_recipients.contains(&recipient)
                    || state.personas.contains_key(&recipient))
                    && allowed_recipients.contains(&recipient),
                "only explicitly configured local recipient inboxes are supported",
            )?;
            let id = format!(
                "delivery:{}",
                digest(&("delivery", &prepared.request.id, &operation_id, &recipient))?
            );
            require(
                !state.local_deliveries.contains_key(&id),
                "delivery identity conflict",
            )?;
            let payload = json!({"actor":actor,"invocation":prepared.request.id,"work":wid,"release":release,
                "recipient":recipient,"artifacts":package,"kind":"atomic_local_inbox_deposit","external_export":false});
            let receipt = w::ExactRef::new(id.clone(), 1, &serde_json::to_vec(&payload)?);
            state.local_deliveries.insert(id.clone(), payload);
            // Runtime attribution records a local deposit, not a recipient's acceptance.
            let current = state.board.work(&wid)?;
            let ctx = w::RuntimeContext::from_runtime(
                wid.clone(),
                current.version,
                current.mandate().authority.clone(),
                w::Origin::Persona(actor.clone()),
                w::RuntimeRight::Observation,
            );
            state.board.observe(
                &ctx,
                w::RuntimeOperation::Delivered {
                    id: w::RecordId(id.clone()),
                    release: release.clone(),
                    recipient: recipient.clone(),
                    receipt,
                },
            )?;
            let current = state.board.work(&wid)?;
            let delivery = current
                .deliveries
                .iter()
                .find(|delivery| delivery.id.0 == id)
                .ok_or_else(|| held("accepted local delivery receipt absent"))?;
            let payload = json!({"record":delivery,"work_version_at_observation":current.version,
                "metadata_only":true,"local_deposit_only":true,"external_export":false,
                "recipient_attention_or_acceptance_established":false});
            add_observation(
                state,
                prepared,
                &id,
                "accepted_local_delivery",
                payload,
                Vec::new(),
                Vec::new(),
                now,
            )?;
            requester_results::delivery_notice(state, prepared, &recipient, &id, &release, &package, now)?;
        }
    }
    // Only first entry into the board grants an invitation admission. A local
    // message may already have created a passive inbox focus, but an existing
    // participant's consumed permit, explicit Stop/Pause or hold stays intact.
    // This does not accept the offer or renew any work allowance.
    let new_participant_ids: Vec<String> = state
        .board
        .work(&wid)?
        .participants
        .keys()
        .filter(|participant| !initial.participants.contains_key(*participant))
        .map(|p| p.0.clone())
        .collect();
    for id in new_participant_ids {
        if let Some(persona) = state.personas.get_mut(&id) {
            let focus = persona.focus.entry(wid.0.clone()).or_default();
            // Missing/legacy decision history is not evidence for resuming a
            // prior decision. Only an untouched focus (plus inbox deposits)
            // can receive this first invitation's permit.
            if focus.fragments.is_none()
                && focus.assets.is_none()
                && focus.images.is_empty()
                && !focus.ordinary_continuation
                && focus.continuation.is_none()
                && focus.protected_maintenance.is_empty()
                && focus.last_judgment.is_none()
                && focus.judgment_origin.is_none()
                && focus.selection_fit.is_none()
                && focus.repair_trigger.is_none()
                && focus.judgment_exposure.is_none()
                && focus.maintenance_exposures.is_empty()
            {
                focus.permit = true;
            }
        }
    }
    Ok(())
}

