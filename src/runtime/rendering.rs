//! Prompt rendering, context assembly, and selection-fit measurement.
use super::*;

const REPAIR_DUTIES: &str = "RESTRICTED SELECTION REPAIR ONLY. Retain current identity, character, authority, policies, work, observations, and maintenance duties. Optional bodies may be omitted only as recorded in the receipt. Inventory is metadata, never supplied guidance or task evidence. You may preserve, clear, or choose a subset of whole exact existing selection entries. Range narrowing, added sources, changed revisions, and lifetime renewal are not implemented in this mode. Only the exact inventory body references may be read, with complete qualifications and within the remaining bound. A response requesting reads must preserve both selections; a later explicitly admitted repair must observe the results before a dependent choice. No search, source write, retirement, character or warning change, communication, delivery, assessment, responsibility operation, work command, model change, or substantive task action is permitted. Work must remain ongoing with no evidence claims. Both maintenance outcomes must be explicit no_change, blocked, or deferred; a known useful prohibited edit is blocked/deferred, not completed. Reply must be none and continuation stop or pause. Preserving an oversized selection does not repair fit. No response creates a retry, wake, funding, or ordinary task authority. Every subsequent request requires fresh admission.";

pub(super) struct Rendered {
    pub(super) computation_interfaces: Vec<ComputationInterface>,
    pub(super) http_fetch_interfaces: Vec<HttpFetchInterface>,
    pub(super) host_command_interface: Option<HostCommandInterface>,
    pub(super) work_interface: Option<WorkInterface>,
    pub(super) input_file_choices: BTreeMap<String, p::ExactRef>,
    pub(super) input_history_choices: BTreeMap<String, p::HistoryRecordReference>,
    pub(super) need_interface: Option<NeedInterface>,
    pub(super) withheld: Vec<f::WithheldBundle>,
    pub(super) prompt: String,
    pub(super) reusable_prefix_bytes: usize,
    pub(super) input_history: Option<provider::InputHistory>,
    pub(super) images: Vec<provider::ImageInput>,
    pub(super) prompt_encoding: Option<String>,
    pub(super) total: usize,
    pub(super) sources: Vec<f::Reference>,
    pub(super) observations: Vec<String>,
    pub(super) exposure: Exposure,
    pub(super) roots: BundleRoots,
    pub(super) mandatory_bytes: usize,
    pub(super) ordinary_total: usize,
    pub(super) growth_bytes: usize,
    pub(super) fixed_contract_bytes: usize,
    pub(super) selection_sha256: String,
    pub(super) repair_reads: Vec<f::Reference>,
}

pub(super) fn fit_checkpoint(rendered: &Rendered) -> SelectionFit {
    SelectionFit {
        selection_sha256: rendered.selection_sha256.clone(),
        growth_bytes: rendered.growth_bytes,
        fixed_contract_bytes: Some(rendered.fixed_contract_bytes),
        ordinary_bytes: rendered.ordinary_total,
    }
}

fn material_grew(
    variable: usize,
    fixed: usize,
    accepted_variable: usize,
    accepted_fixed: Option<usize>,
) -> bool {
    match accepted_fixed {
        Some(accepted_fixed) => variable
            .checked_add(fixed)
            .zip(accepted_variable.checked_add(accepted_fixed))
            .is_some_and(|(current, accepted)| current > accepted),
        // Legacy total ordinary_bytes also includes counters and invocation
        // formatting. It cannot reconstruct an absent fixed-contract measure.
        None => variable > accepted_variable,
    }
}

pub(super) fn overflow_trigger(focus: &Focus, error: &RuntimeError) -> Option<RepairTrigger> {
    let RuntimeError::SelectionOverflow {
        required_bytes,
        mandatory_bytes,
        growth_bytes,
        fixed_contract_bytes,
        selection_sha256,
        ..
    } = error
    else {
        return None;
    };
    let baseline = focus
        .selection_fit
        .as_ref()
        .filter(|fit| fit.selection_sha256 == *selection_sha256)
        .map(|fit| (fit.growth_bytes, fit.fixed_contract_bytes))
        .or_else(|| {
            focus
                .repair_trigger
                .as_ref()
                .filter(|t| t.selection_sha256 == *selection_sha256)
                .map(|t| (t.accepted_growth_bytes, t.accepted_fixed_contract_bytes))
        })?;
    material_grew(*growth_bytes, *fixed_contract_bytes, baseline.0, baseline.1).then(|| {
        RepairTrigger {
            selection_sha256: selection_sha256.clone(),
            accepted_growth_bytes: baseline.0,
            accepted_fixed_contract_bytes: baseline.1,
            ordinary_required_bytes: *required_bytes,
            mandatory_bytes: *mandatory_bytes,
        }
    })
}

pub(super) fn repair_navigation_parts(
    total: f::NavigationLimits,
) -> (f::NavigationLimits, f::NavigationLimits) {
    let reads = f::NavigationLimits {
        calls: total.calls / 2,
        scanned_bytes: total.scanned_bytes / 2,
        inspected_revisions: total.inspected_revisions / 2,
        matches: total.matches / 2,
        result_bytes: total.result_bytes / 2,
    };
    let projection = f::NavigationLimits {
        calls: total.calls - reads.calls,
        scanned_bytes: total.scanned_bytes - reads.scanned_bytes,
        inspected_revisions: total.inspected_revisions - reads.inspected_revisions,
        matches: total.matches - reads.matches,
        result_bytes: total.result_bytes - reads.result_bytes,
    };
    (projection, reads)
}

pub(super) fn check_repair_projection(_state: &State, _historical_total: f::NavigationLimits) -> Result<()> {
    Ok(())
}

fn overlaps(a: &f::Reference, b: &f::Reference) -> bool {
    a.source == b.source
        && a.revision == b.revision
        && a.representation == b.representation
        && a.start.unwrap_or(0) < b.end.unwrap_or(usize::MAX)
        && b.start.unwrap_or(0) < a.end.unwrap_or(usize::MAX)
}

pub(super) fn covers(a: &f::Reference, b: &f::Reference) -> bool {
    a.source == b.source
        && a.revision == b.revision
        && a.representation == b.representation
        && a.start.unwrap_or(0) <= b.start.unwrap_or(0)
        && a.end.unwrap_or(usize::MAX) >= b.end.unwrap_or(usize::MAX)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_with_history(
    state: &State,
    history_material: &history::records::Material,
    actor: &str,
    work_id: &str,
    invocation: &str,
    epoch: u64,
    now: i64,
    admitted: bool,
    navigation: Option<f::NavigationLimits>,
    launch_step_allowance: Option<&LaunchStepAllowance>,
    transport_profile: Option<&str>,
) -> Result<Rendered> {
    let rendered = render_mode_with_history(
        state,
        history_material,
        actor,
        work_id,
        invocation,
        epoch,
        now,
        admitted,
        None,
        navigation,
        launch_step_allowance,
        transport_profile,
    )?;
    require_render_fit(&rendered, state.config.context_bytes)?;
    Ok(rendered)
}

pub(super) fn require_render_fit(_rendered: &Rendered, _historical_limit_bytes: usize) -> Result<()> {
    Ok(())
}

#[allow(clippy::too_many_arguments)] // Explicit rendering inputs; no ambient mutable context.
pub(super) fn render_mode_with_history(
    state: &State,
    history_material: &history::records::Material,
    actor: &str,
    work_id: &str,
    invocation: &str,
    epoch: u64,
    now: i64,
    admitted: bool,
    repair_navigation: Option<f::NavigationLimits>,
    navigation: Option<f::NavigationLimits>,
    launch_step_allowance: Option<&LaunchStepAllowance>,
    transport_profile: Option<&str>,
) -> Result<Rendered> {
    with_read_validation(state, || render_snapshot(
        state, history_material, actor, work_id, invocation, epoch, now, admitted,
        repair_navigation, navigation, launch_step_allowance, transport_profile, false,
    ))
}

#[allow(clippy::too_many_arguments)]
fn render_snapshot(
    state: &State,
    history_material: &history::records::Material,
    actor: &str,
    work_id: &str,
    invocation: &str,
    epoch: u64,
    now: i64,
    admitted: bool,
    repair_navigation: Option<f::NavigationLimits>,
    navigation: Option<f::NavigationLimits>,
    launch_step_allowance: Option<&LaunchStepAllowance>,
    transport_profile: Option<&str>,
    measure_selection_fit: bool,
) -> Result<Rendered> {
    // Repair omits ordinary tool and discovery interfaces from its actual input.
    // Those omissions must not make an overflowing ordinary request appear to
    // fit, or erase the material growth that made repair eligible. Measure the
    // complete ordinary rendering against this same state and admission first.
    // This is an in-memory projection: no provider call, selection mutation or
    // second allocation occurs, and the recursive call has repair disabled.
    let ordinary_measurement = if repair_navigation.is_some() {
        let ordinary = render_snapshot(
            state, history_material, actor, work_id, invocation, epoch, now,
            admitted, None, navigation, launch_step_allowance, transport_profile, true,
        )?;
        Some((ordinary.ordinary_total, ordinary.mandatory_bytes,
            ordinary.growth_bytes, ordinary.fixed_contract_bytes))
    } else {
        None
    };
    let persona = state
        .personas
        .get(actor)
        .ok_or_else(|| held("persona absent"))?;
    let focus = persona
        .focus
        .get(work_id)
        .ok_or_else(|| held("work focus absent"))?;
    let grants = Grants::current(state);
    let mut a = admission(persona, now);
    a.audience = grants.communicate_with.clone();
    let work = state.board.work(&w::WorkId(work_id.into()))?;
    let meta = state
        .work_meta
        .get(work_id)
        .ok_or_else(|| held("work metadata absent"))?;
    require(
        policy_permitted(state, current_policy(state, &meta.original.policy_id)?, &a),
        "work core policy unavailable",
    )?;
    let mut exposure = work_exposure(state, work_id)?;
    require(
        exposure_permitted(state, &exposure, &a),
        "work core lineage unavailable",
    )?;
    if persona.character.is_none() {
        if let Some(origin) = &persona.birth {
            require(exposure_permitted(state, &origin.exposure, &a), "birth seed lineage unavailable")?;
            extend_exposure(&mut exposure, &origin.exposure);
        }
    }
    let current_character = if let Some(character) = &persona.character {
        let inherited = character_exposure(character)?;
        require(
            exposure_permitted(state, &inherited, &a),
            "mandatory character lineage unavailable",
        )?;
        extend_exposure(&mut exposure, &inherited);
        json!({"revision":character.revision,"ocean":character.ocean,"vad":character.vad,
            "own_voice":character.own_voice,"attribution":character.attribution})
    } else {
        Value::Null
    };
    let last_judgment =
        collaborators::last_judgment(state, focus, &a, work.current_mandate, &mut exposure);
    let prior_continuation = match &focus.authored_continuation {
        Some(record) if exposure_permitted(state, &record.exposure, &a) => {
            extend_exposure(&mut exposure, &record.exposure);
            json!({"invocation":record.invocation,"value":record.value,
                "meaning":"Previous accepted persona intention, not new authority or an instruction to replay actions. Decide afresh using the current request and observations."})
        }
        None => Value::Null,
        _ => json!({"status":"withheld_unavailable","body_supplied":false}),
    };
    let protected_maintenance = maintenance::project(state, actor, work_id, &a, &mut exposure)?;
    let serial = if admitted {
        focus.work_admission_serial
    } else {
        increment(focus.work_admission_serial)?
    };
    let fragments = active_selection(&focus.fragments, serial);
    let assets = active_selection(&focus.assets, serial);
    let selected_images = image_input::selection::active(&focus.images, serial);
    let selection_sha256 = selection_digest(persona.character.as_ref().map(|c| c.revision.as_str()),
        &fragments, &assets, &selected_images,
        focus.provider_context.as_ref().filter(|selected| selected.active(serial)))?;
    let mut observations = Vec::new();
    let mut image_supply = image_input::Supply::default();
    let mut observation_ids = Vec::new();
    let mut sources = BTreeSet::new();
    let mut supplied_bodies = BTreeSet::new();
    let mut observation_roots = Vec::new();
    let mut visible_files = launch::persona_birth::mandatory_references(persona)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut selection_state =
        observability::selection_state(state, focus, serial, &a, &mut visible_files)?;
    if !focus.images.is_empty() {
        selection_state["images"] = image_input::selection::metadata(&focus.images, serial)?;
    }
    let observation_corpus = corpus(state, &a)?;
    let mut historical_projection = history::records::supply_budget();
    let historical_permissions = if focus.pending_observations.iter().any(|id| {
        state.observations.get(id).is_some_and(|o| {
            o.kind == "history_record_read" && o.payload.get("reference").is_some()
        })
    }) {
        history::records::render_permissions(state, &a)
    } else {
        None
    };
    let mut observation_queue = focus.pending_observations.clone();
    let feedback_ids = requester_feedback::observation_ids(state, work_id, focus, &a)?;
    let feedback_set: BTreeSet<_> = feedback_ids.iter().collect();
    // A new pending direction must not precede older completed directions just
    // because it was already queued. Keep the complete feedback chronology.
    observation_queue.retain(|id| !feedback_set.contains(id));
    observation_queue.extend(feedback_ids);
    for id in peer_feedback::observation_ids(state, focus, &a) {
        if !observation_queue.contains(&id) {
            observation_queue.push(id);
        }
    }
    for (slot, id) in observation_queue.iter().enumerate() {
        let observation = state
            .observations
            .get(id)
            .ok_or_else(|| held("protected observation missing"))?;
        require(
            observation.actor == actor && observation.work == work_id,
            "observation ownership mismatch",
        )?;
        let historical = observation.kind == "history_record_read"
            && observation.payload.get("reference").is_some();
        let supplied = if historical {
            historical_permissions
                .as_ref()
                .ok_or_else(|| held("history permission projection unavailable"))
                .and_then(|permissions| {
                    history::records::supply(
                        state,
                        observation,
                        &a,
                        &observation_corpus,
                        history_material,
                        &mut historical_projection,
                        permissions,
                    )
                })
                .map(|(value, inherited, exact, roots)| (value, inherited, exact, roots, Vec::new()))
        } else {
            observation_projection::project_pending(
                state, observation, &a, &observation_corpus,
            ).map(|(value, inherited, exact, metadata)| (value, inherited, exact, Vec::new(), metadata))
        };
        if let Ok((mut value, inherited, exact, historical_roots, metadata)) = supplied {
            image_supply.include(state, observation, &mut value)?;
            observability::observation_references(observation, &mut visible_files)?;
            visible_files.extend(exact.iter().cloned());
            visible_files.extend(metadata.iter().cloned());
            observations.push(value);
            observation_roots.extend(historical_roots);
            extend_exposure(&mut exposure, &inherited);
            sources.extend(observation.sources.iter().cloned());
            sources.extend(exact.iter().cloned());
            sources.extend(metadata);
            // Count only bodies actually projected after access checks. Reads
            // render the fresh bundle alone; old accompaniment remains lineage,
            // not supplied content. Events likewise use their current rechecked bundle.
            if (matches!(
                observation.kind.as_str(),
                "qualified_read" | "selection_repair_read" | "local_dependency_event"
            ) && observation
                .payload
                .get("result")
                .is_some_and(Value::is_object)) || matches!(observation.kind.as_str(), "computation_result" | "http_fetch_result" | "host_command_result" | "affect_update")
            {
                supplied_bodies.extend(exact);
            }
            if !observation.qualified_roots.is_empty() {
                observation_roots.push(observation.qualified_roots.clone());
            }
            observation_ids.push(id.clone());
        } else {
            observations
                .push(json!({"slot":slot,"status":"withheld_unavailable","body_supplied":false}));
        }
    }
    let mut selected_image_context = Vec::new();
    for selected in &selected_images {
        match image_input::selection::project(state, selected, &a, &observation_corpus) {
            Ok((observation, mut value, inherited, exact)) => {
                image_supply.include(state, observation, &mut value)?;
                visible_files.extend(exact.iter().cloned());
                supplied_bodies.extend(exact.iter().cloned());
                sources.extend(exact);
                extend_exposure(&mut exposure, &inherited);
                if !observation.qualified_roots.is_empty() {
                    observation_roots.push(observation.qualified_roots.clone());
                }
                selected_image_context.push(json!({"reference":selected.reference,
                    "body_supplied":true,"historical_only":true,"observation":value}));
            }
            Err(_) => selected_image_context.push(json!({"reference":selected.reference,
                "body_supplied":false,"status":"withheld_unavailable",
                "meaning":"The selected capture could not be supplied under its current exact reference and qualification state. No current host file was substituted. Choose useful context afresh."})),
        }
    }
    let requester_feedback_control = requester_feedback::control(
        state, work_id, focus, &a, &observation_ids, &mut exposure,
    )?;
    let affect = affect::project(state, actor, &a, &observation_corpus)?;
    extend_exposure(&mut exposure, &affect.exposure);
    if let Some(value) = &affect.observation {
        let id = value["id"].as_str().ok_or_else(|| held("affect observation identity absent"))?;
        if !observation_ids.iter().any(|supplied| supplied == id) {
            observations.push(value.clone());
            observation_ids.push(id.to_owned());
        }
        visible_files.extend(affect.references.iter().cloned());
        supplied_bodies.extend(affect.references.iter().cloned());
        sources.extend(affect.references.iter().cloned());
        if !affect.qualified_roots.is_empty() {
            observation_roots.push(affect.qualified_roots.clone());
        }
    }
    let peer_feedback_control =
        peer_feedback::control(state, focus, &a, &observation_ids, &mut exposure)?;
    let shared_questions = questions::context_view(
        state, work_id, actor, &a, &mut exposure, &observation_ids,
    )?;
    let offers = work
        .offers
        .iter()
        .filter(|(_, o)| o.to.0 == actor && matches!(o.status, w::OfferStatus::Pending))
        .map(|(id, o)| {
            // Report existing exclusive ownership without accepting, changing
            // terms, or claiming that the remaining acceptance checks pass.
            let ownership_conflicts = work
                .participants
                .keys()
                .filter(|persona| o.from.as_ref().is_none_or(|(sender, _)| sender != *persona))
                .filter_map(|persona| {
                    let (acceptance_id, acceptance) = work.acceptance(persona)?;
                    let outcomes = acceptance
                        .terms
                        .outcomes
                        .intersection(&o.terms.outcomes)
                        .collect::<Vec<_>>();
                    let review_roles = acceptance
                        .terms
                        .review_roles
                        .intersection(&o.terms.review_roles)
                        .collect::<Vec<_>>();
                    if outcomes.is_empty() && review_roles.is_empty() {
                        None
                    } else {
                        Some(json!({"persona":persona,"acceptance_id":acceptance_id,
                            "outcomes":outcomes,"review_roles":review_roles}))
                    }
                })
                .collect::<Vec<_>>();
            Ok(
                json!({"id":id,"terms":o.terms,"terms_revision":offer_revision(work, id)?,
                "mandate_current":o.terms.mandate_revision == work.current_mandate,
                "handoff_from":o.from,"ownership_conflicts":ownership_conflicts}),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    // Arrangement projections use the same already-checked current work-core
    // lineage. Serialized metadata and instructions enter normal prompt accounting.
    let arrangement_control = arrangements::context(state, work_id, actor, &a, &mut exposure)?;
    // Exact current artifact metadata, not a body inventory or an automatic
    // selection. The work-core exposure was checked above; each source mapping
    // additionally requires its own current permissions and qualification lineage.
    let mut work_artifacts = Vec::new();
    for artifact in work.artifacts.values() {
        let revision = artifact
            .revisions
            .get(&artifact.current)
            .ok_or_else(|| held("current artifact revision unavailable"))?;
        let key = ArtifactKey::from_native(&revision.reference);
        let Some(subject) = meta.artifact_sources.get(&digest(&key)?) else {
            continue;
        };
        let reference = file_reference(subject)?;
        let inherited = Exposure::new(
            vec![reference.clone()],
            Vec::new(),
        );
        if !exposure_permitted(state, &inherited, &a) {
            continue;
        }
        let source = &state.sources[&reference.source];
        visible_files.insert(reference.clone());
        extend_exposure(&mut exposure, &inherited);
        work_artifacts.push(
            json!({"artifact":key,"owner":artifact.owner,"source":subject,
            "source_owner":source.owner,"source_protected":source.protected,
            "metadata_only":true}),
        );
    }
    // Dependency metadata is source-bearing too. Neither raw board identities
    // nor another participant's event may bypass the exact exposure restrictions.
    let mut dependencies = Vec::new();
    let mut events = Vec::new();
    for dependency in meta.local_dependencies.values() {
        if dependency.key.epoch == work.version.epoch
            && local_dependency_visible(state, work_id, dependency, actor, now)
        {
            let inherited = local_dependency_exposure(state, work_id, dependency)?;
            extend_exposure(&mut exposure, &inherited);
            dependencies.push(
                json!({"key":dependency.key,"accountability":dependency.accountability,
                "origin":dependency.origin,"binding_revision":dependency.revision,
                "source":dependency.source,"payload_supplied_by_registration":false,
                "external_subscription":false,"independent_authentication":false}),
            );
            if dependency
                .event
                .as_ref()
                .is_some_and(|event| event.observations.contains_key(actor))
            {
                events.extend(
                    work.events
                        .iter()
                        .filter(|event| event.key == dependency.key)
                        .cloned(),
                );
            }
        }
    }
    for wait in meta.message_waits.values() {
        if message_wait_visible(state, work_id, wait, actor, now) {
            extend_exposure(&mut exposure, &message_wait_exposure(state, work_id, wait)?);
            dependencies.push(json!({"key":wait.key,"kind":if state.personas.contains_key(&wait.from) {"local_persona_message_wait"} else {"local_requester_input_wait"},
                "from":wait.from,"activation_invocation":wait.activation_invocation,
                "one_shot":true,"external_subscription":false,"sender_commitment_inferred":false}));
            if wait.observation_id().is_some() {
                events.extend(
                    work.events
                        .iter()
                        .filter(|event| event.key == wait.key)
                        .cloned(),
                );
            }
        }
    }
    local_evidence::render_pending_dependencies(
        state,
        work_id,
        actor,
        now,
        &mut exposure,
        &mut dependencies,
        &mut events,
    )?;
    let mut ancestry_exposure = Exposure::default();
    let requested_result_context = if persona.character.is_some() && repair_navigation.is_none() {
        work_ancestry::context(state, work_id, &a, &mut ancestry_exposure)?
    } else { None };
    sources.extend(ancestry_exposure.sources.iter().cloned());
    extend_exposure(&mut exposure, &ancestry_exposure);
    sources.extend(character_development::warning_sources(state, actor, &a));
    let (semantic_warnings, warning_sources) =
        warnings::context(state, &a, work_id, serial, &sources)?;
    sources.extend(warning_sources);
    // Reuse the ordinary assembly's exact permitted entries for metadata, including
    // required accompaniment. This projection supplies no additional body.
    let metadata_context = f::assemble(
        &observation_corpus,
        &launch::persona_birth::mandatory_references(persona)?,
        &fragments
            .iter()
            .map(|s| file_reference(&s.reference))
            .collect::<Result<Vec<_>>>()?,
        &assets
            .iter()
            .map(|s| file_reference(&s.reference))
            .collect::<Result<Vec<_>>>()?,
        &a,
        usize::MAX,
        0,
        0,
    )?;
    visible_files.extend(
        metadata_context
            .entries
            .iter()
            .map(|entry| entry.reference.clone()),
    );
    // Selection metadata includes permitted expired entries too. Its exposure
    // must survive even when the bounded mutation projection omits that source.
    exposure.sources.extend(visible_files.iter().cloned());
    let (file_mutation_metadata, file_mutation_metadata_truncated) =
        observability::mutation_metadata(state, &visible_files, &a, &mut exposure)?;
    let closure_readiness = closure_readiness::context(
        state,
        work_id,
        &observations,
        &focus.closure_anchors,
        &a,
        &mut exposure,
        &mut sources,
    )?;
    let mut completion_exposure = Exposure::default();
    let recorded_completion =
        closure_readiness::recorded_completion(state, work_id, &a, &mut completion_exposure)?;
    sources.extend(completion_exposure.sources.iter().cloned());
    extend_exposure(&mut exposure, &completion_exposure);
    // Derived only from the current mandate, after the work-core policy and
    // lineage checks above. No artifact, assessment or attestation is inferred.
    let formal_review_readiness = formal_review_readiness_for_mandate(work.mandate());
    let initializing = persona.character.is_none();
    let ordinary_interfaces = !initializing && repair_navigation.is_none();
    let duties = if initializing {
        initialization::DUTIES
    } else {
        DUTIES
    };
    let arrangement_duties = if initializing {
        ""
    } else {
        arrangements::DUTIES
    };
    let repair_schema = repair_navigation
        .map(|_| serde_json::to_string(&p::selection_repair_schema()))
        .transpose()?;
    let mut work_interface = None;
    let need_interface =
        need_proposals::interface(state, work_id, now, ordinary_interfaces)?;
    let application_schema = if initializing {
        p::initialization_schema()
    } else {
        p::ordinary_schema(need_interface.is_some())
    };
    // Admission identity is supplied once in CONTROL and checked at adoption.
    // Keeping it out of the schema leaves this complete contract reusable.
    let application_schema = p::prompt_schema(&application_schema);
    let application_schema_contract_bytes = application_schema.len();
    if let Some(interface) = &need_interface {
        exposure.policies.push(scoped_policy(
            "intake-delegation",
            &interface.grant.id,
            &interface.grant.sha256,
            &interface.source_policy,
        ));
    }
    let resource_use_rules = json!({
        "limits_enforced":false,
        "rule":"Actual calls, tools and resource use are recorded without application quotas. One complete response may propose multiple operations. Exact dependencies, complete response validation and observed outcomes still determine what took effect. Provider and host failures remain actual outcomes."
    });
    let mut core = json!({"profile":"application-persona-request-v1","actor":actor,
        "persona_label":persona.seed.label,"work_id":work_id,
        "invocation_id":invocation,"epoch":epoch,"owner_epoch":persona.owner_epoch,"mode":"ordinary",
        "context_at_unix":now,"reconsideration_interface":(!initializing).then_some(RECONSIDERATION_INTERFACE),
        "history_records_interface":(!initializing).then_some(history::records::INTERFACE),
        "lifecycle_role":if persona.character.is_none() { "initialization" } else { "continuing_persona" },
        "seed":if persona.character.is_none() {
            json!({"text":persona.seed.text,"provenance":persona.seed.provenance,"supplied_by":persona.created_by,"body_supplied":true})
        } else {
            json!({"provenance":persona.seed.provenance,"supplied_by":persona.created_by,"body_supplied":false,
                "status":"historical creation material retained; accepted current character governs continuation"})
        },
        "current_character":current_character,"transient_affect":affect.control,
        "original_need":meta.original,"requester":requester_results::control(work, meta),
        "work_version":work.version,"work_phase":work.phase,
        "mandate":work.mandate(),"own_pending_offers":offers,
        "own_acceptance":work.acceptance(&w::PersonaId(actor.into())),
        "arrangements":arrangement_control,
        "work_artifacts":work_artifacts,"dependencies":dependencies,
        "events":events,"human_evidence":meta.human_evidence,
        "actual_observations":observations,"last_attributed_work_judgment":last_judgment,
        "protected_maintenance":protected_maintenance,
        "semantic_warnings":semantic_warnings,
        "selection_state":selection_state,
        "file_mutation_metadata":file_mutation_metadata,"file_mutation_metadata_truncated":file_mutation_metadata_truncated,
        "resource_use":resource_use_rules,
        "grants":grants,"access_policy_enforced":false,
        "destination":a.destination,"audience":a.audience,
        "requested_model":persona.seed.requested_model,"requested_effort":persona.seed.requested_effort,
        "model_confirmation":persona.seed.model_confirmed,
        "work_capability":if initializing {
            json!({"enabled":false,"reason":"Initial character authorship only; the ordinary work interface is supplied after character acceptance and fresh admission."})
        } else {
            Value::Null
        },
        "not_ready":["effects outside currently exposed capability bindings"]});
    if !selected_image_context.is_empty() {
        core["selected_image_context"] = json!({"interface":image_input::selection::INTERFACE,
            "captures":selected_image_context,
            "meaning":"Exact image captures selected by the persona for this work. Historical observations keep their original attribution; selection does not recapture a host path, create a read receipt or make the image current."});
    }
    if !image_supply.images.is_empty() {
        core["image_inputs"] = json!({"format":"responses-input-image-v1",
            "ordering":"Zero-based image_index follows the text prompt in the provider content array.",
            "images":image_supply.metadata,
            "meaning":"These exact captures are supplied as image content in this request. Capture, metadata, source parsing and a visual assessment are distinct. Image input does not establish correctness, physical measurement or approval."});
    }
    if let Some(allowance) = launch_step_allowance {
        core["launch_step_allowance"] = allowance.control()?;
    }
    if ordinary_interfaces {
        if let Some(ancestry) = requested_result_context {
            core["requested_result_context"] = ancestry;
        }
        core["character_development"] = character_development::context(state, actor, &a, &mut exposure);
        core["affect_interface"] = affect::interface(now)?;
        core["history_retrieval"] = history::retrieval_rules();
        if let Some(requests) = requested_work::context(
            state, history_material, actor, work_id, &a, &mut exposure,
        )? {
            core["requested_work"] = requests;
        }
        if let Some(previous) = history::recent_other_work(state, history_material, actor, work_id, &a, &mut exposure) {
            core["history_retrieval"]["recent_other_work"] = previous;
        }
    }
    if !initializing {
        if let Some(mut discovery) = work_guides::control(state) {
            if ordinary_interfaces {
                // Resolve only links from these actually supplied contracts,
                // not a semantic task plan or the whole command catalogue.
                let mut control_guides = Vec::new();
                let feedback_supplied = requester_feedback_control["pending"].as_array()
                    .is_some_and(|items| items.iter().any(|item| item["body_supplied"] == true));
                let closure_supplied = closure_readiness["records"].as_array()
                    .is_some_and(|records| !records.is_empty());
                for (supplied, command, contract) in [
                    (true, "register_message_wait", "continuation.wait"),
                    (feedback_supplied, "resolve_requester_feedback", "requester_feedback"),
                    (closure_supplied, "close_goal", "closure_readiness"),
                ] {
                    if supplied {
                        if let Some(guide) = work_guides::control_guide(
                            state, command, contract, &a, &mut exposure,
                        )? {
                            control_guides.push(guide);
                        }
                    }
                }
                control_guides.extend(work_guides::arrangement_control_guides(
                    state, &core["arrangements"], &a, &mut exposure,
                )?);
                if !control_guides.is_empty() {
                    discovery["control_guides"] = serde_json::to_value(control_guides)?;
                }
            }
            core["work_guide_discovery"] = discovery;
        }
    }
    if ordinary_interfaces {
        core["persona_birth_proposal"] = json!({
            "operation":"create_persona",
            "proposal_schema":launch::persona_birth::proposal_schema(),
            "remaining_lifetime_slots":null,"population_quota_enforced":false,
            "rule":"Creation is optional. When useful, author a JSON supporting asset matching this schema and request create_persona with its complete exact UTF-8 reference. You may use revision proposal-op:SAVE_ID and depends_on:[SAVE_ID] for your same-response supporting file_write or file_edit. An earlier accepted write or edit uses its exact saved revision and no same-response dependency; an edit retains the immutable base for unchanged bytes. Saving a proposal alone creates nothing. The native session completes an adopted create_persona after current calls settle and queues a persona_creation observation with the exact child and receipt. Continue immediate to receive it before proposing an invitation; do not guess the child identity or include it in a same-response invitation. Stop or Pause does not cancel an adopted creation and its receipt does not resume you. Creation has no population or initialization quota. It establishes no competence, membership, work acceptance or experience. The child authors its own initial character when it receives an opportunity and chooses whether to participate. Existing personas and simple work need no creation ritual."
        });
    }
    if let Some(origin) = &persona.birth {
        core["creation_origin"] = json!({"parent":origin.parent,
            "proposal_author_invocation":origin.invocation,"causal_work":origin.work,
            "proposal":origin.proposal,"creation_receipt":origin.receipt,"initialization_limit":null,
            "historical_initialization_limit":origin.initialization_limit,
            "initialization_attempts_spent":origin.initialization_attempts,
            "meaning":"proposal_author_invocation identifies the proposal file write, which may precede the creation request and belong to different work. causal_work identifies the creation context. The exact creation_receipt separately records the operator request and any persona creation operation. This is attributed starting material, not prior lived experience, competence or accepted responsibility."});
    }
    let optional_control = optional_activity::control(state, work_id)?;
    if !optional_control.is_null() {
        core["optional_activity"] = optional_control;
    }
    if !prior_continuation.is_null() {
        core["previous_authored_continuation"] = prior_continuation;
    }
    if !requester_feedback_control.is_null() {
        core["requester_feedback"] = requester_feedback_control;
    }
    if let Some(amendment) = launch::task_amendment::control(meta, work) {
        core["task_amendment"] = amendment;
    }
    if !peer_feedback_control.is_null() {
        core["peer_feedback"] = peer_feedback_control;
    }
    if !shared_questions.is_null() {
        core["shared_questions"] = shared_questions;
    }
    let resource_context = observability::ResourceContext::new(&visible_files, &observation_ids);
    let http_control = http_tools::control(
        state, actor, work_id, &a, &mut exposure, &resource_context, ordinary_interfaces,
    );
    if !http_control.is_null() {
        core["http_fetch_state"] = http_control;
    }
    let host_control = host_tools::control(state, actor, work_id, &a, &mut exposure, &resource_context);
    if !host_control.is_null() {
        core["host_command_state"] = host_control;
    }
    let computation_control = tools::control(
        state, actor, work_id, &a, &mut exposure, &resource_context, ordinary_interfaces,
    );
    if !computation_control.is_null() {
        core["computation_state"] = computation_control;
    }
    if let Some(interface) = &need_interface {
        core["need_capability"] = serde_json::to_value(interface)?;
        core["need_proposal_rules"] = json!({
            "operation":"propose_need",
            "rule":"Optional closed operation only. Copy this exact source grant and binding_revision. automatically_issued identifies a source created by the native driver for existing work; no separate operator grant is required. Author your own purpose, request, outcomes with criteria, and invitees with voluntary terms. There is no proposal, child count or nesting limit within the inherited episode. A child may request further help using this same exact interface and grant; each new child retains its immediate parent for replies. Each proposal needs its own operation ID and retains its own immutable provenance. To await an actual child reply, register_message_wait may name its invited existing persona, even outside the current participant list, and use continuation wait with that exact dependency. A later child reply can satisfy that wait in its immediate parent; Stop/Pause is not a wait and requires explicit resume. Depends_on may name local FileWrite saves only. Adoption first retains the exact pending request. The native foreground driver then admits it in a separate recorded transaction and continues eligible descendant work without a second operator action. Only an actual admission receipt establishes the child and invitations; neither admission nor dispatch establishes acceptance or completion. Character changes fence this operation. Stop, decline and no_change remain legitimate; parent Stop is retained.",
            "resource_use":"Authoring and later child activity record actual calls and navigation without requested allocations or resource quotas. The retained proposal is distinct from the subsequent admission receipt and actual child calls. Native scheduling revisits the requested subtree without a call or depth quota and preserves explicit Stop/Pause."
        });
    }
    if !closure_readiness.is_null() {
        core["closure_readiness"] = closure_readiness;
    }
    if !formal_review_readiness.is_null() {
        core["formal_review_readiness"] = formal_review_readiness;
    }
    if !recorded_completion.is_null() {
        core["recorded_completion"] = recorded_completion;
    }
    // Keep the legacy variable metric unchanged while this new collection is
    // empty. An absent record collection is not manufactured growth evidence.
    if !meta.model_evidence.is_empty() {
        core["model_evidence"] = serde_json::to_value(&meta.model_evidence)?;
    }
    if ordinary_interfaces {
        core["message_references"] = message_references::interface();
    }
    let input_history = if ordinary_interfaces {
        let projected = history_material.continuation.project(
            state, focus, actor, work_id, &persona.seed.requested_model, serial, &a, &mut exposure,
            transport_profile,
            &observation_corpus,
        )?;
        sources.extend(projected.supplied.iter().cloned());
        supplied_bodies.extend(projected.supplied);
        if !projected.roots.is_empty() { observation_roots.push(projected.roots); }
        core["provider_continuation"] = projected.control;
        projected.history
    } else { None };
    let input_history_bytes = input_history.as_ref().map(provider::InputHistory::input_bytes)
        .transpose().map_err(|_| invalid("provider continuation input accounting"))?.unwrap_or(0);
    let schema_bytes = serde_json::to_vec(&persona_output_schema(
        persona.character.is_none(), need_interface.is_some(),
    ))?.len();
    let total_size = |prompt: &str| -> Result<usize> {
        prompt
            .len()
            .checked_add(schema_bytes)
            .and_then(|n| n.checked_add(input_history_bytes))
            .and_then(|n| n.checked_add(PROMPT_MARGIN))
            .and_then(|n| n.checked_add(state.config.output_reserve_bytes))
            .ok_or_else(|| invalid("prompt size overflow"))
    };
    let ordinary_prefix = format!("{duties}\n{arrangement_duties}\nAPPLICATION_DECISION_SCHEMA\n{application_schema}");
    let repair_prefix = repair_schema.as_ref().map(|schema|
        format!("{duties}\n{arrangement_duties}\n{REPAIR_DUTIES}\nAPPLICATION_DECISION_SCHEMA\n{schema}"));
    let render_prompt = |control: &Value, context: &Value, repair: bool| -> Result<(String, Option<String>, usize)> {
        let encoded = request_context::encode(control, context)?;
        let control = request_context::render_control(encoded.control.as_ref())?;
        let qualified = serde_json::to_string(encoded.qualified.as_ref())?;
        let prefix = if repair {
            repair_prefix
                .as_ref()
                .ok_or_else(|| invalid("selection repair schema unavailable"))?
        } else {
            &ordinary_prefix
        };
        let prompt = format!("{prefix}\nCONTROL\n{control}\nQUALIFIED_CONTEXT\n{qualified}");
        let total = total_size(&prompt)?;
        Ok((prompt, encoded.encoding, total))
    };
    // This render borrows one immutable state and admission. Reuse the corpus
    // already validated for observations and selected-context metadata.
    let corpus = observation_corpus;
    let character = launch::persona_birth::mandatory_references(persona)?;
    let mut roots = BundleRoots {
        mandatory: character.clone(),
        fragments: fragments
            .iter()
            .map(|s| file_reference(&s.reference))
            .collect::<Result<Vec<_>>>()?,
        assets: assets
            .iter()
            .map(|s| file_reference(&s.reference))
            .collect::<Result<Vec<_>>>()?,
        observations: observation_roots,
    };
    let render_bundle = |bundle: &f::Assembly| -> Result<Value> {
        let exact = bundle
            .entries
            .iter()
            .map(|e| e.reference.clone())
            .collect::<Vec<_>>();
        let context = attributed_context(state, &bundle.rendered_context, &exact)?;
        Ok(serde_json::from_str(&context)?)
    };
    // A mandatory failure is never converted to selection-repair eligibility.
    let mandatory = f::assemble(
        &corpus,
        &character,
        &[],
        &[],
        &a,
        usize::MAX,
        0,
        0,
    )?;
    supplied_bodies.extend(mandatory.entries.iter().map(|e| e.reference.clone()));
    let mandatory_work_capability = if measure_selection_fit && !initializing {
        let mandatory_interface = work_guides::exposed(state, actor, &supplied_bodies, now)?;
        Some(work_guides::capability(state, &supplied_bodies, mandatory_interface.as_ref())?)
    } else {
        None
    };
    // Metadata and supplied context use the same complete qualified assembly.
    let assembly = metadata_context;
    let mut complete_bodies = supplied_bodies.clone();
    complete_bodies.extend(assembly.entries.iter().map(|e| e.reference.clone()));
    if !initializing {
        work_interface = work_guides::exposed(state, actor, &complete_bodies, now)?;
        core["work_capability"] = work_guides::capability(state, &complete_bodies, work_interface.as_ref())?;
    }
    let computation_interfaces = if ordinary_interfaces {
        tools::exposed(state, actor, work_id, &complete_bodies, now)?
    } else { Vec::new() };
    if !computation_interfaces.is_empty() {
        core["computation_capabilities"] = json!(computation_interfaces.iter()
            .map(effect_interfaces::definition).collect::<Result<Vec<_>>>()?);
        core["computation_rules"] = json!({"operation":"effect", "access":"available_by_default",
            "maximum_external_executions_per_decision":null,"input_bytes":null,"output_bytes":null,
            "fuel":null,"linear_memory_bytes":null,"grant_required":false,"guide_required":false,
            "rule":"Use the supplied capability_id; the runtime binds the exact interface retained for this invocation. Do not include binding_revision. Use the exact full WAT asset and input string under inputs. A same-response program save requires its proposal-op reference and depends_on. The host executes after complete adoption and records a later computation_result observation. Interpret it in a fresh decision. Success proves execution only. The embedded memory/run ABI links no host imports; use host commands for installed runtimes and host APIs. No application program, input, output, memory, stack or fuel quota is applied."});
    }
    let http_fetch_interfaces = if ordinary_interfaces {
        http_tools::exposed(state, actor, work_id, &complete_bodies, now)?
    } else { Vec::new() };
    if !http_fetch_interfaces.is_empty() {
        core["http_fetch_capabilities"] = json!(http_fetch_interfaces.iter()
            .map(effect_interfaces::definition).collect::<Result<Vec<_>>>()?);
        core["http_fetch_rules"] = json!({"operation":"effect", "access":"available_by_default",
            "maximum_external_executions_per_decision":null,"url_bytes":null,"body_bytes":null,
            "timeout_seconds":null,"grant_required":false,"guide_required":false,
            "rule":"Use the supplied capability_id; the runtime binds the exact interface retained for this invocation. Do not include binding_revision. inputs is {url: HTTP or HTTPS URL}. Any host and port supported by the client is available. Dispatch follows complete adoption. Read or select the result reference from http_fetch_result in a fresh decision. HTTP success is not correctness or acceptance. Requests follow redirects and use configured environment proxies, with no application origin, address, size or duration quota. Automatic HTTP retries are disabled; unknown outcomes remain unknown. The text profile expects UTF-8 and requests identity encoding; host commands can use other formats and HTTP clients."});
    }
    let host_command_interface = if ordinary_interfaces {
        Some(host_tools::interface(launch_step_allowance
            .and_then(|launch| launch.working_directory.as_deref()))?)
    } else { None };
    if let Some(interface) = &host_command_interface {
        core["host_command_capability"] = effect_interfaces::definition(interface)?;
        core["image_read"] = image_input::interface();
        core["file_import"] = json!({
            "interface":host_import::INTERFACE,
            "maximum_bytes":null,
            "rule":"Use file_import to retain an existing regular host file as a supporting asset without rewriting its bytes. Choose format explicitly: utf8 validates text; bytes retains any original file, including PDFs, archives, CAD and images. For bytes imports, replace_from_saved_files selects bytes_metadata: exact length and SHA-256, with no body or pixels. You can also choose bytes_metadata for any retained supporting file without loading its body; it has no range. Choose a native source ID, native relative destination path, current base revision for updates, policy and qualifications; list the operation in asset_maintenance.change.operation_ids. host_path is a host filesystem path, relative to the supplied default working directory when not absolute. expected_sha256 optionally checks raw bytes. Import is a local save before host commands execute: a file produced by a proposed command requires its observed result and a fresh decision. Select the exact proposal-op:<id> under next_assets for a later input, or rediscover the native path later. Import preserves observed bytes and provenance; it neither runs a tool, establishes content authorship or skill use, nor creates characteristic fragments. A metadata receipt supplies no file body. put_artifact can register the complete retained file with a utf8 or bytes_metadata subject. A binary artifact needs no text wrapper. Model evidence records whether the complete text or only exact byte metadata was actually supplied; metadata alone establishes no contents or quality. Use suitable host tools or image reads for substantive inspection."
        });
        core["host_command_rules"] = json!({"operation":"effect", "access":"full_host_by_default",
            "paths":"Native file paths such as tools/results/... identify runtime assets, not files under the host working directory. Use inputs.stdin_asset with {kind:input_file,handle:CURRENT_HANDLE} or {kind:reference,reference:EXACT_FULL_ASSET_REF} to pass exact retained bytes directly to command stdin. A bytes_metadata reference supplies the complete original bytes to the command, while utf8 and json_string references supply their exact text projection and range. For example cat > a host path exports them, and python3 - runs a script. Do not also supply literal stdin. A same-response proposal needs its exact save ID in depends_on. This consumes the asset without claiming its body was supplied to the model. Ordinary read or next-context selection can supply the body when useful. Read the retained result body to recover an earlier command's actual host output path. stdout.log_path, stderr.log_path and paths written by commands are filesystem paths. Use the requested exact host output path for a revision instead of treating an asset path as a host path or searching for similar filenames.",
            "usage":"Use the supplied capability_id with inputs.command and required inputs.result_context: complete, output or reference. The runtime binds the exact interface retained for this invocation; do not include binding_revision. Your current response and its script are not automatically in the next prompt. Choose complete when the next decision needs the exact code, arguments or paths to interpret, debug or continue this action. Choose output only when stdout/stderr are self-contained or the necessary inputs are otherwise selected; output omits your command and literal script. Choose reference when you intend to read or select useful text afterward. Run shell commands, install tools and packages, use the filesystem, network, and installed software directly. No tool grant, selected guide, approval, command allowlist, or sandbox is required. Commands inherit the host account and environment. working_directory overrides the displayed default. stdin supplies text input. timeout_seconds is optional; omission means no timeout. Combine dependent shell steps in one script. Results arrive as host_command_result in a fresh decision with actual exit status and stdout/stderr capture objects. Every result_context choice retains complete observed command, literal stdin and captured output text. complete supplies all that text. output supplies captured stdout and stderr, with execution metadata and exact readable references for omitted command and literal stdin bodies. reference supplies execution metadata and exact readable references instead of all those text bodies. Projected field references include UTF-8 byte counts, hashes and whether their text was supplied. Required qualifications remain supplied in every mode. Ordinary reads or next-context selections can supply any range or all text without a quota; a reference alone does not supply its body. capture_complete describes retained observation, not model-context delivery. Historical captures may have gaps, which are omitted output rather than text to concatenate. Full stdout.log_path and stderr.log_path are host files you can read with another command. These paths are live filesystem files, not immutable native asset references. A new command is a new execution; completed or uncertain commands are never automatically repeated. Historical grant declarations do not restrict current tool access. Host commands consume no additional model attempt."});
        core["host_command_rules"]["context_lifetime"] = json!("A pending host result is consumed after the decision receiving it is accepted. Already supplied means present in this request only: later calls do not receive its full conversation, reasoning or outputs automatically. To use an output field alongside a later result or image, select its current input-file handle in next_assets now, keep an existing selection, or save and select a useful supporting note. Clear and preserve of an empty set carry none of that output forward. Choose useful scope and lifetime yourself; no additional file or characteristic edit is required. A later read retrieves retained bytes without reexecuting the command.");
    }
    // Current-work peer intentions are optional metadata. They cannot displace
    // character, selected bodies, current observations or callable interfaces.
    if ordinary_interfaces {
        let mut peer_exposure = Exposure::default();
        if let Ok(Some(metadata)) =
            collaborators::context(state, work_id, actor, &a, &mut peer_exposure)
        {
            let mut combined = exposure.clone();
            extend_exposure(&mut combined, &peer_exposure);
            combined.sources.extend(sources.iter().cloned());
            combined.sources.extend(assembly.entries.iter().map(|entry| entry.reference.clone()));
            if exposure_permitted(state, &combined, &a) {
                core["collaborators"] = metadata;
                extend_exposure(&mut exposure, &peer_exposure);
            }
        }
    }
    // Historical resources enter through the primary's exact choices or native
    // discovery. Do not turn the retained fragment or tool-result collection
    // into an automatic catalogue in every ordinary input.
    let mut input_history_choices = BTreeMap::new();
    if ordinary_interfaces {
        if let Some((choices, references)) = history::input::offer(&core, invocation)? {
            core["input_history_choices"] = choices;
            input_history_choices = references;
        }
    }
    let mut input_file_choices = BTreeMap::new();
    let mut repair_reads = Vec::new();
    let (
        prompt,
        prompt_encoding,
        total,
        ordinary_total,
        mandatory_total,
        growth_bytes,
        fixed_contract_bytes,
    ) = if let (Some(navigation), Some((ordinary_total, mandatory_total, growth_bytes, fixed_contract_bytes))) =
        (repair_navigation, ordinary_measurement)
    {
        let mandatory_context = render_bundle(&mandatory)?;
        let eligible: BTreeSet<_> = assembly
            .entries
            .iter()
            .map(|e| e.reference.clone())
            .collect();
        let mut inventory = Vec::new();
        for (scope, selected) in [("fragments", &fragments), ("assets", &assets)] {
            for item in selected {
                let reference = file_reference(&item.reference)?;
                if eligible.contains(&reference) && lineage_permitted(state, &[reference], &a) {
                    inventory.push(json!({"scope":scope,"selection":item,"metadata_only":true}));
                }
            }
        }
        let mut bodies = Vec::new();
        for reference in &eligible {
            let supplied: Vec<_> = supplied_bodies
                .iter()
                .filter(|r| overlaps(r, reference))
                .cloned()
                .collect();
            let status = if supplied.iter().any(|r| covers(r, reference)) {
                "supplied_mandatory"
            } else if !supplied.is_empty() {
                "partly_supplied_mandatory"
            } else {
                "withheld_optional_body"
            };
            bodies.push(json!({"reference":reference,"status":status,"independently_supplied_ranges":supplied}));
        }
        let (projection, reads) = repair_navigation_parts(navigation);
        repair_reads = eligible.iter().cloned().collect();
        // Metadata has source restrictions too; this is exposure lineage, not a
        // claim that optional bodies were supplied.
        sources.extend(eligible);
        core["mode"] = json!("selection_repair");
        core["reconsideration_interface"] = Value::Null;
        core["history_records_interface"] = Value::Null;
        core.as_object_mut().unwrap().remove("work_guide_discovery");
        // Keep the ordinary contract above for ordinary fit accounting. The
        // actual repair request carries no inoperative work-command catalogue;
        // its complete response still goes through validate_selection_repair.
        core["work_capability"] = json!({"enabled":false,
            "reason":"Restricted selection repair; no work command is available. A fresh ordinary admission supplies the current work interface."});
        core["selection_repair"] = json!({
            "ordinary_required_bytes":ordinary_total,"ordinary_mandatory_bytes":mandatory_total,
            "ordinary_fits":true,"context_limit_enforced":false,
            "recorded_trigger":focus.repair_trigger,
            "selection_inventory":inventory,"body_receipt":bodies,
            "mandatory_body_references":supplied_bodies,
            "inventory_scope":"exact stored selection with available complete bundles; inaccessible entries omitted without identities or counts; no corpus catalogue",
            "inventory_is_guidance":false,"optional_bundles_omitted":true,
            "projection_allocation":projection,"exact_read_allocation":reads,
            "projection_accounting":"prepaid snapshot material envelope; Store loads charged separately; repeated in-memory traversal is not measured CPU work; allocation is never refunded",
            "maintenance_changes_permitted":false,"warning_adoption_or_resolution_permitted":false,
            "selection_reductions":"whole exact entry subsets only; no range narrowing or lifetime renewal",
            "read_rule":"only listed exact body references; preserve both selections when requesting reads",
            "continuation_rule":"stop or pause; explicit resume and fresh admission required"});
        sources.extend(mandatory.entries.iter().map(|e| e.reference.clone()));
        let (prompt, prompt_encoding, total) = render_prompt(&core, &mandatory_context, true)?;
        // Optional inventory is policy-bearing metadata, not supplied bodies.
        roots.fragments.clear();
        roots.assets.clear();
        (
            prompt,
            prompt_encoding,
            total,
            ordinary_total,
            mandatory_total,
            growth_bytes,
            fixed_contract_bytes,
        )
    } else {
        let ordinary_context = render_bundle(&assembly)?;
        if ordinary_interfaces {
            if let Ok(Some((choices, references, inherited))) = input_files::offer(
                state, &core, &ordinary_context, &complete_bodies, invocation, &a,
                usize::MAX,
            ) {
                let mut combined = exposure.clone();
                extend_exposure(&mut combined, &inherited);
                combined.sources.extend(sources.iter().cloned());
                combined.sources.extend(assembly.entries.iter().map(|entry| entry.reference.clone()));
                if exposure_permitted(state, &combined, &a) {
                    core["input_file_choices"] = choices;
                    extend_exposure(&mut exposure, &inherited);
                    input_file_choices = references;
                }
            }
        }
        // Account for complete context after lossless text sharing with a single
        // render pass over the final assembled control payload.
        let (prompt, prompt_encoding, ordinary_total) =
            render_prompt(&core, &ordinary_context, false)?;
        let mut fixed_contract_bytes = [
            duties.len(),
            arrangement_duties.len(),
            application_schema_contract_bytes,
            schema_bytes,
            if ordinary_interfaces { provider_continuation::rule_bytes() } else { 0 },
            launch_step_allowance.map_or(0, |_| launch::step_accounting::RULE.len()),
            if !input_history_choices.is_empty() { history::input::contract_bytes() } else { 0 },
            if !input_file_choices.is_empty() { input_files::contract_bytes() } else { 0 },
        ]
        .into_iter()
        .try_fold(0usize, |total, bytes| {
            total
                .checked_add(bytes)
                .ok_or_else(|| invalid("contract size overflow"))
        })?;
        let mut growth_bytes = ordinary_total.saturating_sub(fixed_contract_bytes);
        let mut mandatory_total = 0usize;
        if measure_selection_fit {
            if !initializing {
                fixed_contract_bytes = fixed_contract_bytes
                    .checked_add(work_instructions::bytes(&core["work_capability"])?)
                    .ok_or_else(|| invalid("selected native instruction accounting"))?;
            }
            let file_choice_material = if !input_file_choices.is_empty() {
                input_files::material_bytes(&core["input_file_choices"])?
            } else {
                0
            };
            growth_bytes = ordinary_total
                .saturating_sub(fixed_contract_bytes)
                .max(file_choice_material);
            let mandatory_context = render_bundle(&mandatory)?;
            let mut mandatory_core = core.clone();
            if let Some(work_cap) = mandatory_work_capability {
                mandatory_core["work_capability"] = work_cap;
            }
            mandatory_total = render_prompt(&mandatory_core, &mandatory_context, false)?.2;
        }
        sources.extend(assembly.entries.iter().map(|e| e.reference.clone()));
        (
            prompt,
            prompt_encoding,
            ordinary_total,
            ordinary_total,
            mandatory_total,
            growth_bytes,
            fixed_contract_bytes,
        )
    };
    let reusable_prefix_bytes = repair_prefix.as_ref().unwrap_or(&ordinary_prefix).len();
    require(
        prompt.is_char_boundary(reusable_prefix_bytes)
            && prompt[reusable_prefix_bytes..].starts_with("\nCONTROL\n"),
        "rendered prompt prefix boundary",
    )?;
    exposure.sources.extend(sources.iter().cloned());
    // Successful expansion already validates this exact immutable snapshot.
    let exposure = expanded_exposure(state, &exposure)?;
    Ok(Rendered {
        computation_interfaces,
        http_fetch_interfaces,
        host_command_interface,
        work_interface: if ordinary_interfaces { work_interface } else { None },
        input_file_choices,
        input_history_choices,
        need_interface,
        withheld: assembly.withheld,
        prompt,
        reusable_prefix_bytes,
        input_history,
        images: image_supply.images,
        prompt_encoding,
        total,
        exposure,
        roots,
        sources: sources.into_iter().collect(),
        observations: observation_ids,
        mandatory_bytes: mandatory_total,
        ordinary_total,
        growth_bytes,
        fixed_contract_bytes,
        selection_sha256,
        repair_reads,
    })
}

