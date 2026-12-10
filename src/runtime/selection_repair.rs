//! Retired selection-repair validation and planning.
use super::*;

pub(super) fn validate_selection_repair(prepared: &Prepared, decision: &p::Decision) -> Result<()> {
    require(
        matches!(&decision.work, p::WorkDisposition::Ongoing { evidence, .. } if evidence.is_empty()),
        "repair permits only an ongoing work disposition without task evidence claims",
    )?;
    require(
        matches!(decision.reply, p::ReplyDisposition::None { .. }),
        "repair cannot communicate or deliver a reply",
    )?;
    require(
        matches!(
            decision.continuation,
            p::Continuation::Stop { .. } | p::Continuation::Pause { .. }
        ),
        "repair must stop or pause; it grants no automatic retry or ordinary continuation",
    )?;
    for maintenance in [&decision.fragment_maintenance, &decision.asset_maintenance] {
        require(matches!(maintenance, p::Maintenance::NoChange { .. } | p::Maintenance::Blocked { .. } | p::Maintenance::Deferred { .. }),
            "repair maintenance cannot adopt semantic edits, qualifications, warnings, or character changes")?;
    }
    // Validate the entire purpose before performing even the first requested read.
    for operation in &decision.operations {
        let p::Operation::Read { reference, .. } = operation else {
            return Err(held("selection repair permits only exact repair reads; task and character operations are forbidden"));
        };
        let reference = file_reference(reference)?;
        require(
            prepared.repair_read_references.contains(&reference),
            "repair read was not in the exact permitted inventory",
        )?;
    }
    if !decision.operations.is_empty() {
        require(matches!(decision.next_fragments, p::SelectionIntent::Preserve { .. })
            && matches!(decision.next_assets, p::SelectionIntent::Preserve { .. }),
            "repair reads require preserved selections; dependent reductions need a later observed response")?;
    }
    Ok(())
}

pub(super) fn plan_selection_repair(
    mut state: State,
    prepared: &Prepared,
    decision: &p::Decision,
    now: i64,
    accepted_epoch: u64,
    history_material: &history::records::Material,
) -> Result<(State, AdoptionReport)> {
    validate_selection_repair(prepared, decision)?;
    let actor = &prepared.request.persona;
    let work_id = &prepared.request.work;
    let previous = state.personas[actor].focus[work_id].clone();
    let mut trigger = previous
        .repair_trigger
        .clone()
        .ok_or_else(|| held("repair trigger absent"))?;
    let proposals = BTreeMap::new();
    let fragments = select(
        &decision.next_fragments,
        &previous.fragments,
        prepared,
        decision,
        &proposals,
        true,
    )?;
    let assets = select(
        &decision.next_assets,
        &previous.assets,
        prepared,
        decision,
        &proposals,
        true,
    )?;
    let images = image_input::selection::select(&state, prepared, &decision.next_assets, &previous.images, true)?;
    {
        let focus = state
            .personas
            .get_mut(actor)
            .unwrap()
            .focus
            .get_mut(work_id)
            .unwrap();
        focus.fragments = fragments;
        focus.assets = assets;
        focus.images = images;
        focus.permit = false;
        focus.ordinary_continuation = false;
        focus.continuation = Some(decision.continuation.clone());
        focus.authored_continuation = Some(AuthoredContinuation {
            invocation: prepared.request.id.clone(),
            value: decision.continuation.clone(),
            exposure: prepared_exposure(prepared)?.clone(),
        });
        // Keep every previous observation pending, including observations supplied
        // to this repair. Restricted consideration cannot consume ordinary history.
    }
    maintenance::retain_outcomes(&mut state, prepared, decision, now)?;
    let a = admission(&state.personas[actor], now);
    let corpus = corpus(&state, &a)?;
    let (projection, read_limits) = repair_navigation_parts(prepared.navigation);
    let mut navigation = f::NavigationBudget::new(read_limits);
    for operation in &decision.operations {
        let p::Operation::Read { id, reference } = operation else {
            unreachable!()
        };
        let reference = file_reference(reference)?;
        let before_read = state.clone();
        match corpus.read(&reference, &a, &mut navigation, read_limits.result_bytes) {
            Ok(bundle) => {
                let sources = bundle.entries.iter().map(|e| e.reference.clone()).collect();
                add_observation(
                    &mut state,
                    prepared,
                    id,
                    "selection_repair_read",
                    json!({"result":bundle}),
                    sources,
                    vec![reference.clone()],
                    now,
                )?;
                // Project the complete accumulated result, not just this item.
                // Leave additional room for the next invocation/control identifiers.
                let fits = render_mode_with_history(
                    &state,
                    history_material,
                    actor,
                    work_id,
                    &"r".repeat(128),
                    u64::MAX,
                    now,
                    false,
                    Some(prepared.navigation),
                    Some(prepared.navigation),
                    prepared.launch_step_allowance.as_ref(),
                    prepared.provider_preparation.as_ref().and_then(|audit| audit["transport_profile"].as_str()),
                )
                .is_ok();
                if !fits {
                    state = before_read;
                    add_observation(
                        &mut state,
                        prepared,
                        id,
                        "selection_repair_read",
                        json!({"reference":reference,"status":"unavailable","read_completed":true,"body_supplied":false,
                            "reason":"complete qualified result does not fit a subsequent repair request; no truncation"}),
                        vec![reference.clone()],
                        Vec::new(),
                        now,
                    )?;
                }
            }
            Err(_) => {
                add_observation(
                    &mut state,
                    prepared,
                    id,
                    "selection_repair_read",
                    json!({"reference":reference,"status":"unavailable","read_completed":false,"body_supplied":false,
                        "reason":"exact qualified read unavailable within the admitted bounds"}),
                    vec![reference.clone()],
                    Vec::new(),
                    now,
                )?;
            }
        }
    }
    add_observation(
        &mut state,
        prepared,
        "host-selection-repair",
        "selection_repair_receipt",
        json!({"mode":"selection_repair","actual_navigation":navigation.used(),
            "reserved_navigation":prepared.navigation,"projection_allocation":projection,
            "projection_accounting":"prepaid bounded envelope; not measured provider usage",
            "work_attempt_charged":true,"repair_attempt_charged":true,"allowance_refunded":false,
            "prior_observations_remain_pending":true,"ordinary_admission":"fresh admission required",
            "automatic_retry":false,"substantive_task_actions":false,"provider_usage":"unknown"}),
        Vec::new(),
        Vec::new(),
        now,
    )?;
    let persona = state.personas.get_mut(actor).unwrap();
    persona.active_invocation = None;
    persona.owner_epoch = increment(persona.owner_epoch)?;
    // This also blocks excessive maintenance/receipt growth. Failed persistence
    // exposes none of the staged read bodies or authored outcomes.
    render_mode_with_history(
        &state,
        history_material,
        actor,
        work_id,
        &prepared.request.id,
        accepted_epoch,
        now,
        false,
        Some(prepared.navigation),
        Some(prepared.navigation),
        prepared.launch_step_allowance.as_ref(),
        prepared.provider_preparation.as_ref().and_then(|audit| audit["transport_profile"].as_str()),
    )?;
    let reason = match render_with_history(
        &state,
        history_material,
        actor,
        work_id,
        &prepared.request.id,
        accepted_epoch,
        now,
        false,
        None,
        prepared.launch_step_allowance.as_ref(),
        prepared.provider_preparation.as_ref().and_then(|audit| audit["transport_profile"].as_str()),
    ) {
        Ok(fitted) => {
            let focus = state
                .personas
                .get_mut(actor)
                .unwrap()
                .focus
                .get_mut(work_id)
                .unwrap();
            focus.selection_fit = Some(fit_checkpoint(&fitted));
            focus.repair_trigger = None;
            "Restricted repair accepted. Fresh ordinary admission and explicit resume are required; no task action or automatic retry was admitted."
        }
        Err(RuntimeError::SelectionOverflow {
            required_bytes,
            mandatory_bytes,
            growth_bytes: _,
            fixed_contract_bytes: _,
            selection_sha256,
            ..
        }) => {
            // A subset inherits the original fit/growth witness; this does not
            // create a new attempt allowance or claim that the subset now fits.
            trigger.selection_sha256 = selection_sha256;
            trigger.ordinary_required_bytes = required_bytes;
            trigger.mandatory_bytes = mandatory_bytes;
            state
                .personas
                .get_mut(actor)
                .unwrap()
                .focus
                .get_mut(work_id)
                .unwrap()
                .repair_trigger = Some(trigger);
            "Restricted disposition accepted; ordinary context remains oversized and stopped. Any further repair requires explicit resume and remaining declared allowance."
        }
        Err(error) => return Err(error),
    };
    Ok((
        state,
        AdoptionReport {
            status: AdoptionStatus::Adopted,
            invocation_id: prepared.request.id.clone(),
            accepted_epoch: None,
            applied: decision
                .operations
                .iter()
                .map(|o| o.id().to_owned())
                .collect(),
            fenced: Vec::new(),
            reason: Some(reason.into()),
            synthetic: prepared.request.profile == Profile::Synthetic,
            usage_is_unknown: true,
        },
    ))
}

