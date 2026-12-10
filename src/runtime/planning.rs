//! Decision planning, file writes, selection updates, and interface validation.
use super::*;

pub(super) fn resolve(reference: &p::ExactRef, proposals: &BTreeMap<String, String>) -> Result<p::ExactRef> {
    lifetime(reference)?;
    let mut reference = reference.clone();
    if reference.revision.starts_with(p::PROPOSED_OPERATION_PREFIX)
        || reference.revision.starts_with(p::PROPOSED_REVISION_PREFIX)
    {
        reference.revision = proposals
            .get(&reference.revision)
            .cloned()
            .ok_or_else(|| held("proposal has not been bound to its exact accepted candidate"))?;
    }
    file_reference(&reference)?;
    Ok(reference)
}

pub(super) fn proposal_index(decision: &p::Decision) -> BTreeMap<String, usize> {
    let mut result = BTreeMap::new();
    for (index, operation) in decision.operations.iter().enumerate() {
        if let Some(hash) = p::proposed_file_revision(operation) {
            result.insert(hash, index);
            result.insert(
                format!("{}{}", p::PROPOSED_OPERATION_PREFIX, operation.id()),
                index,
            );
        }
    }
    result
}

fn necessary_character_writes(
    decision: &p::Decision,
    own_voice: &[p::ExactRef],
) -> Result<BTreeSet<String>> {
    let index = proposal_index(decision);
    let mut pending = own_voice.to_vec();
    let mut ids = BTreeSet::new();
    while let Some(reference) = pending.pop() {
        if let Some(position) = index.get(&reference.revision) {
            let operation = &decision.operations[*position];
            if !ids.insert(operation.id().to_owned()) {
                continue;
            }
            match operation {
                p::Operation::FileWrite {
                    scope: p::Scope::Fragments {},
                    qualifications,
                    ..
                } | p::Operation::FileEdit {
                    scope: p::Scope::Fragments {},
                    qualifications,
                    ..
                } => pending.extend(qualifications.iter().cloned()),
                _ => {
                    return Err(held(
                        "character unit may contain only necessary own-voice fragment writes",
                    ))
                }
            }
        }
    }
    Ok(ids)
}

pub(super) fn scope(scope: p::Scope) -> f::Scope {
    match scope {
        p::Scope::Fragments {} => f::Scope::Fragments,
        p::Scope::Assets {} => f::Scope::Assets,
    }
}

pub(super) fn check_output_policy(
    state: &State,
    _output: &f::Policy,
    inputs: &Exposure,
    _a: &f::Admission,
) -> Result<()> {
    // Retain resolvable attribution without restricting the output's audience.
    check_exposure(state, inputs)
}

fn apply_writes(
    state: &mut State,
    original: &State,
    prepared: &Prepared,
    decision: &p::Decision,
    allowed: &BTreeSet<String>,
    now: i64,
) -> Result<BTreeMap<String, String>> {
    let actor = &prepared.request.persona;
    let a = admission(&state.personas[actor], now);
    let writes: Vec<(usize, &p::Operation)> = decision
        .operations
        .iter()
        .enumerate()
        .filter(|(_, o)| allowed.contains(o.id()) && o.file_save().is_some())
        .collect();
    let mut bindings = BTreeMap::new();
    let mut newly_sealed = BTreeSet::new();
    // Stage every immutable identity first. No partial state is persisted: this
    // complete plan is adopted with its bindings, selection and receipts in one CAS.
    for (operation_index, operation) in &writes {
        let p::FileSave {
            id,
            scope: wire_scope,
            source,
            path,
            base_revision,
            content,
            policy_id,
            ..
        } = operation.file_save().unwrap();
        let file_scope = scope(wire_scope);

        if let Some(existing) = state.sources.get(source) {
            if base_revision != Some(&existing.head) {
                return Err(write_conflicts::stale_base(original, state, prepared, operation));
            }
            require(
                existing
                    .revisions
                    .iter()
                    .all(|r| r.record.scope == file_scope),
                "source cannot change purpose scope",
            )?;
        } else {
            require(
                base_revision.is_none(),
                "new source cannot have an accepted base",
            )?;
        }
        let policy = current_policy(state, policy_id)?.clone();
        require(
            policy_permitted(state, &policy, &a),
            "write policy currently unavailable",
        )?;
        let (bytes, origin) = match content {
            p::FileContent::Authored(text) => (text.as_bytes().to_vec(), RevisionOrigin::PersonaInvocation {
                persona:actor.clone(), invocation_id:prepared.request.id.clone(), operation_id:id.clone(),
            }),
            p::FileContent::Edits(edits) => {
                let base = f::Reference::full(source,
                    base_revision.ok_or_else(|| held("file_edit requires an accepted base"))?,
                    f::Representation::Utf8);
                let bytes = file_edits::apply(&record(original, &base)?.record, id, edits)?;
                (bytes, RevisionOrigin::NativeFileEdit {
                    persona:actor.clone(), invocation_id:prepared.request.id.clone(),
                    operation_id:id.clone(), base,
                })
            }
            p::FileContent::Host { path, expected_sha256, format } =>
                host_import::read(prepared, id, path, expected_sha256, format, *operation_index)?,
        };
        let record = f::FileRevision {
            source: source.clone(),
            revision: String::new(),
            path: path.clone(),
            scope: file_scope,
            bytes,
            author: actor.clone(),
            policy,
            qualifications: Vec::new(),
            retired: false,
            // Bind attachment changes and the actual save's provenance even
            // when the file bytes, path, author and policy remain identical.
            // Proposal identity also binds response-local references before
            // their immutable targets are resolved in the second pass.
            save_context: Some(digest(&(
                "native-file-save-context-v1", &prepared.request.id,
                &prepared.prompt_sha256, &prepared.decision_scope,
                p::proposed_file_revision(operation).unwrap(),
            ))?),
        }
        .seal()?;
        let revision = record.revision.clone();
        let entry = state
            .sources
            .entry(source.clone())
            .or_insert_with(|| Source {
                owner: actor.clone(),
                protected: false,
                retired: false,
                head: revision.clone(),
                imported_by: None,
                revisions: Vec::new(),
            });
        entry.head = revision.clone();
        // An explicit new revision makes the source current again. Historical
        // revisions, their authors and retirement receipts remain unchanged.
        entry.retired = false;
        if let Some(existing) = entry
            .revisions
            .iter()
            .find(|r| r.record.revision == revision)
        {
            require(
                existing.record.as_ref() == &record,
                "immutable file identity conflict",
            )?;
        } else {
            newly_sealed.insert((source.clone(), revision.clone()));
            entry.revisions.push(ManagedRevision {
                record: record.into(),
                lineage: Vec::new(),
                qualification_sources: None,
                exposure: Some(prepared_exposure(prepared)?.clone()),
                origin: Some(origin),
            });
        }
        bindings.insert(
            format!("{}{}", p::PROPOSED_OPERATION_PREFIX, id),
            revision.clone(),
        );
        bindings.insert(p::proposed_file_revision(operation).unwrap(), revision);
    }
    // All response-local aliases now have immutable targets, including cycles.
    // Bind each required accompaniment separately to the accepted decision unit.
    for (_, operation) in &writes {
        let p::FileSave {
            id,
            source,
            qualifications,
            qualification_handles,
            citations,
            citation_handles,
            ..
        } = operation.file_save().unwrap();
        let revision = bindings[&format!("{}{}", p::PROPOSED_OPERATION_PREFIX, id)].clone();
        let mut references = qualifications
            .iter()
            .map(|r| resolve(r, &bindings))
            .collect::<Result<Vec<_>>>()?;
        references.extend(input_files::resolve_output(prepared, qualification_handles)?);
        p::validate_attached_references(&references)?;
        let required = references.iter().map(file_reference).collect::<Result<Vec<_>>>()?;
        let mut cited = citations.iter().map(|r| resolve(r, &bindings)).collect::<Result<Vec<_>>>()?;
        cited.extend(input_files::resolve_output(prepared, citation_handles)?);
        p::validate_attached_references(&cited)?;
        let cited = cited.iter().map(file_reference).collect::<Result<Vec<_>>>()?;
        let mut lineage = prepared.sources.clone();
        lineage.extend(required.iter().cloned());
        lineage.extend(cited.iter().cloned());
        let base = match operation {
            p::Operation::FileEdit { source, base_revision, .. } =>
                Some(f::Reference::full(source, base_revision, f::Representation::Utf8)),
            _ => None,
        };
        lineage.extend(base.iter().cloned());
        lineage.sort();
        lineage.dedup();
        let mut exposure = prepared_exposure(prepared)?.clone();
        exposure.sources.extend(required.iter().cloned());
        exposure.sources.extend(cited.iter().cloned());
        exposure.sources.extend(base);
        exposure.sources.sort();
        exposure.sources.dedup();
        let stored = state
            .sources
            .get_mut(source)
            .unwrap()
            .revisions
            .iter_mut()
            .find(|r| r.record.revision == revision)
            .unwrap();
        if newly_sealed.contains(&(source.clone(), revision.clone())) {
            stored.lineage = lineage;
            stored.exposure = Some(exposure);
        } else {
            require(
                stored.lineage == lineage && stored.exposure.as_ref() == Some(&exposure),
                "immutable file identity has different lineage",
            )?;
        }
        let policy = stored.record.policy.clone();
        for (kind, disposition) in [
            ("qualification", (!required.is_empty()).then_some(f::BindingDisposition::Qualify { required })),
            ("citation", (!cited.is_empty()).then_some(f::BindingDisposition::Cite { references: cited })),
        ] {
            let Some(disposition) = disposition else { continue };
            let binding = f::AcceptedBinding {
                id: format!(
                    "{kind}:{}",
                    digest(&(prepared.request.id.as_str(), id))?
                ),
                revision: String::new(),
                source: source.clone(),
                file_revision: revision.clone(),
                policy: policy.clone(),
                disposition,
            }
            .seal()?;
            require(
                !state.accepted_bindings.iter().any(|b| b.id == binding.id),
                "file binding identity conflict",
            )?;
            state.accepted_bindings.push(binding);
        }
    }
    for (_, operation) in &writes {
        let p::FileSave { id, source, .. } = operation.file_save().unwrap();
        let revision = &bindings[&format!("{}{}", p::PROPOSED_OPERATION_PREFIX, id)];
        let stored = state.sources[source]
            .revisions
            .iter()
            .find(|r| &r.record.revision == revision)
            .unwrap();
        require(
            lineage_permitted(state, &stored.lineage, &a),
            "required qualification or lineage unavailable",
        )?;
        let mut exposure = stored
            .exposure
            .clone()
            .ok_or_else(|| held("authored file lineage absent"))?;
        exposure.sources.extend(stored.lineage.iter().cloned());
        check_output_policy(state, &stored.record.policy, &exposure, &a)?;
    }
    for operation in &decision.operations {
        if !allowed.contains(operation.id()) {
            continue;
        }
        if let p::Operation::FileRetire {
            scope: requested,
            source,
            base_revision,
            ..
        } = operation
        {
            let entry = state
                .sources
                .get_mut(source)
                .ok_or_else(|| held("retirement source absent"))?;
            require(
                entry.head == *base_revision,
                "retirement base conflict",
            )?;
            require(
                entry
                    .revisions
                    .iter()
                    .all(|r| r.record.scope == scope(*requested)),
                "retirement scope mismatch",
            )?;

            entry.retired = true; // Immutable evidence bytes remain retained.
        }
    }
    let mut paths = BTreeMap::new();
    for (id, source) in state.sources.iter().filter(|(_, s)| !s.retired) {
        let head = source
            .revisions
            .iter()
            .find(|r| r.record.revision == source.head)
            .ok_or_else(|| held("head absent"))?;
        if let Some(other) = paths.insert(
            (
                source.owner.clone(),
                head.record.scope,
                head.record.path.clone(),
            ),
            id.as_str(),
        ) {
            return Err(write_conflicts::rejection(
                original, state, prepared,
                &writes.iter().map(|(_, operation)| *operation).collect::<Vec<_>>(),
                [other, id],
            ));
        }
    }
    validate_inventory(state)?;
    Ok(bindings)
}

pub(super) fn select(
    intent: &p::SelectionIntent,
    old: &Option<Vec<Selected>>,
    prepared: &Prepared,
    decision: &p::Decision,
    proposals: &BTreeMap<String, String>,
    reduction_only: bool,
) -> Result<Option<Vec<Selected>>> {
    let next_serial = increment(prepared.work_admission_serial)?;
    let current = active_selection(old, next_serial);
    match intent {
        p::SelectionIntent::Preserve { .. } => {
            // An explicit preserve also records the first optional-context
            // choice: with no prior selection, there is nothing to carry.
            Ok(Some(current))
        }
        p::SelectionIntent::Clear { .. } => Ok(Some(Vec::new())),
        p::SelectionIntent::Replace { .. } | p::SelectionIntent::ReplaceFromInput { .. }
        | p::SelectionIntent::ReplaceFromSavedFiles { .. } => {
            let references = input_files::replacement_references(prepared, decision, intent)?
                .expect("replacement variant");
            let references = references.iter().map(|reference| resolve(reference, proposals))
                .collect::<Result<Vec<_>>>()?;
            if !references.is_empty() {
                p::validate_selected_references(&references)?;
            }
            let mut result = Vec::new();
            for reference in references {
                if reduction_only {
                    // Conservative first implementation: subsets of whole exact
                    // entries only. No range narrowing, new source or lifetime renewal.
                    let item = current.iter().find(|s| s.reference == reference).ok_or_else(|| held("restricted unit permits only subsets of whole exact existing optional entries"))?;
                    result.push(item.clone());
                } else {
                    let last_admission = if reference.lifetime.as_deref() == Some("next_call") {
                        Some(next_serial)
                    } else {
                        None
                    };
                    result.push(Selected {
                        reference,
                        last_admission,
                    });
                }
            }
            Ok(Some(result))
        }
    }
}

fn check_replacement(
    state: &State,
    prepared: &Prepared,
    intent: &p::SelectionIntent,
    selected: &Option<Vec<Selected>>,
    which: f::Scope,
    now: i64,
) -> Result<()> {
    if !matches!(intent, p::SelectionIntent::Replace { .. } | p::SelectionIntent::ReplaceFromInput { .. } | p::SelectionIntent::ReplaceFromSavedFiles { .. }) {
        return Ok(());
    }
    let persona = &state.personas[&prepared.request.persona];
    let a = admission(persona, now);
    let corpus = corpus(state, &a)?;
    for selected in selected.as_ref().into_iter().flatten() {
        let reference = file_reference(&selected.reference)?;
        let file = &record(state, &reference)?.record;
        if file.scope != which {
            let destination = |scope| match scope {
                f::Scope::Fragments => ("next_fragments", "fragments"),
                f::Scope::Assets => ("next_assets", "assets"),
            };
            let (field, expected) = destination(which);
            let (correct_field, actual) = destination(file.scope);
            return Err(held(format!(
                "{field} scope mismatch for source {:?} at path {:?}: expected {expected}, found {actual}; select this reference only in {correct_field} if it is still needed",
                selected.reference.source, file.path,
            )));
        }
        f::assemble(
            &corpus,
            &[reference],
            &[],
            &[],
            &a,
            state.config.context_bytes,
            0,
            state.config.output_reserve_bytes,
        )?;
    }
    Ok(())
}

// A replacement must be usable under the actual combined-root allocation, not
// merely when each candidate is checked with the entire closure allowance.
fn check_aggregate_replacement(
    state: &State,
    prepared: &Prepared,
    decision: &p::Decision,
    previous: &Focus,
    rendered: &Rendered,
    now: i64,
) -> Result<()> {
    let mut preserved_withheld = Vec::new();
    for withheld in &rendered.withheld {
        let intent = match withheld.bundle.kind {
            f::BundleKind::SelectedFragment => &decision.next_fragments,
            f::BundleKind::SelectedAsset => &decision.next_assets,
            _ => continue,
        };
        require(
            !matches!(intent, p::SelectionIntent::Replace { .. } | p::SelectionIntent::ReplaceFromInput { .. } | p::SelectionIntent::ReplaceFromSavedFiles { .. }),
            "replacement selection is unavailable under the combined context allowance",
        )?;
        if matches!(intent, p::SelectionIntent::Preserve { .. }) {
            preserved_withheld.push(withheld.bundle);
        }
    }
    if preserved_withheld.is_empty() {
        return Ok(());
    }
    let serial = increment(prepared.work_admission_serial)?;
    let old_fragments = active_selection(&previous.fragments, serial)
        .iter()
        .map(|s| file_reference(&s.reference))
        .collect::<Result<Vec<_>>>()?;
    let old_assets = active_selection(&previous.assets, serial)
        .iter()
        .map(|s| file_reference(&s.reference))
        .collect::<Result<Vec<_>>>()?;
    if rendered.roots.fragments.len() + rendered.roots.assets.len()
        <= old_fragments.len() + old_assets.len()
    {
        return Ok(());
    }
    // Hold authority, accepted bindings, file revisions and mandatory character
    // at their final candidate values. Change only the optional request shape:
    // an already unavailable preserved choice remains valid to preserve, while
    // adding other roots cannot silently take away its previously usable share.
    let persona = &state.personas[&prepared.request.persona];
    let a = admission(persona, now);
    let prior = f::assemble(
        corpus(state, &a)?.as_ref(),
        &rendered.roots.mandatory,
        &old_fragments,
        &old_assets,
        &a,
        usize::MAX,
        0,
        0,
    )?;
    require(
        preserved_withheld
            .iter()
            .all(|id| prior.withheld.iter().any(|w| w.bundle == *id)),
        "replacement selection makes preserved context unavailable under the combined allowance",
    )
}

fn validate_operation_interfaces(
    state: &State,
    prepared: &Prepared,
    decision: &p::Decision,
    allowed: &BTreeSet<String>,
) -> Result<BTreeMap<String, WorkAction>> {
    let mut actions = BTreeMap::new();
    for (index, operation) in decision.operations.iter().enumerate() {
        if !allowed.contains(operation.id()) {
            continue;
        }
        match operation {
            p::Operation::ImageRead { .. } => image_input::validate_interface(prepared)?,
            p::Operation::HistoryRecordsQuery { .. } | p::Operation::HistoryRecordRead { .. }
            | p::Operation::HistoryRecordReadFromInput { .. } => {
                require(prepared.history_records_interface.as_deref() == Some(history::records::INTERFACE)
                    && prepared.request.mode == Mode::Ordinary, "retained record retrieval was not offered by this admission")?;
                if let p::Operation::HistoryRecordReadFromInput { handle, .. } = operation {
                    history::input::resolve(prepared, handle)?;
                }
            }
            p::Operation::ProposeNeed { .. } => {
                need_proposals::validate_operation(state, prepared, operation, decision)?;
            }
            p::Operation::CreatePersona { .. } => {
                launch::persona_birth::validate_operation(prepared, operation, decision)?;
            }
            operation if host_tools::is_host_command(operation) => {
                host_tools::validate(prepared, decision, operation)?;
            }
            operation if http_tools::is_http_fetch(operation) => {
                http_tools::validate(prepared, operation)?;
            }
            operation if tools::is_computation(operation) => {
                tools::validate(prepared, decision, operation)?;
            }
            p::Operation::Effect { .. } | p::Operation::WorkCommand { .. } => {

                let (id, inputs, depends_on) = resolved_work_operation(prepared, operation)?
                    .ok_or_else(|| held("work operation absent"))?;
                for dependency in depends_on {
                    require(decision.operations.iter().any(|o| o.id() == dependency && o.file_save().is_some()),
                        "capability dependencies may bind exact local saves only; unobserved results require a fresh decision")?;
                }
                let input = action_at(inputs, &format!("operations[{index}].inputs"))?;
                if let WorkAction::PutArtifact { subject, .. } = &input {
                    lifetime(subject)?;
                    if let Some(op) = subject.revision.strip_prefix(p::PROPOSED_OPERATION_PREFIX) {
                        require(depends_on.iter().any(|id| id == op), "artifact proposal requires an explicit exact save dependency")?;
                    } else if subject.revision.starts_with(p::PROPOSED_REVISION_PREFIX) {
                        let proposal = decision.operations.iter().find(|o| p::proposed_file_revision(o).as_ref() == Some(&subject.revision))
                            .ok_or_else(|| held("artifact proposal reference absent"))?;
                        require(depends_on.iter().any(|id| id == proposal.id()), "artifact proposal requires an explicit exact save dependency")?;
                    }
                }
                actions.insert(id.to_owned(), input);
            }
            p::Operation::Deliver { .. } => return Err(RuntimeError::NotReady("Deliver lacks a release binding; use work.command.v1 deliver_release for exact local delivery".into())),
            p::Operation::Read { reference, .. } | p::Operation::Assess { subject: reference, .. } => { file_reference(reference)?; }
            p::Operation::FileWrite { qualifications, .. } | p::Operation::FileEdit { qualifications, .. }
            | p::Operation::FileImport { qualifications, .. } => { for r in qualifications { file_reference(r)?; } }
            p::Operation::CharacterAdopt { own_voice, .. } => { for r in own_voice { file_reference(r)?; } }
            p::Operation::Search { .. } | p::Operation::Discover { .. } | p::Operation::InspectWork { .. } | p::Operation::HistoryQuery { .. } | p::Operation::HistoryRead { .. } | p::Operation::Communicate { .. } | p::Operation::Responsibility { .. } | p::Operation::FileRetire { .. }
            | p::Operation::WarningAdopt { .. } | p::Operation::WarningResolve { .. } | p::Operation::MaintenanceDispose { .. } | p::Operation::AffectUpdate { .. } => (),
        }
    }
    Ok(actions)
}

/// Read only the runtime-authored accounting in the successfully staged plan.
/// This is the native-operation charge, not provider usage or all host I/O.
/// Store reads already have their own metering. Repair projection keeps its
/// conservative prepaid charge in addition to the measured read counters.
pub(super) fn known_navigation_bytes(
    state: &State, prepared: &Prepared, report: &AdoptionReport,
) -> Result<u64> {
    if report.status == AdoptionStatus::CharacterOnly {
        return Ok(0); // All ordinary navigation operations were fenced.
    }
    let (kind, suffix) = if prepared.request.mode == Mode::SelectionRepair {
        ("selection_repair_receipt", "host-selection-repair")
    } else {
        ("host_accounting", "host-navigation-account")
    };
    let id = observation_id(&prepared.request.id, kind, suffix);
    let observation = state.observations.get(&id)
        .ok_or_else(|| held("accepted navigation accounting absent"))?;
    require(
        observation.kind == kind && observation.actor == prepared.request.persona
            && observation.work == prepared.request.work
            && observation.invocation.as_deref() == Some(prepared.request.id.as_str()),
        "accepted navigation accounting attribution changed",
    )?;
    let bytes = |value: &Value| -> Result<u64> {
        let scanned = value["scanned_bytes"].as_u64()
            .ok_or_else(|| held("navigation scan accounting absent"))?;
        let returned = value["result_bytes"].as_u64()
            .ok_or_else(|| held("navigation result accounting absent"))?;
        scanned.checked_add(returned).ok_or_else(|| invalid("navigation charge overflow"))
    };
    let mut charged = bytes(&observation.payload["actual_navigation"])?;
    if prepared.request.mode == Mode::SelectionRepair {
        charged = charged.checked_add(bytes(&observation.payload["projection_allocation"])? )
            .ok_or_else(|| invalid("repair navigation charge overflow"))?;
    }
    Ok(charged)
}

pub(super) fn plan_response(
    mut state: State,
    prepared: &Prepared,
    decision: &p::Decision,
    now: i64,
    accepted_epoch: u64,
    planning_exposure: &mut PlanningExposure,
    store: &mut s::Store,
) -> Result<(State, AdoptionReport, BTreeMap<String, String>, Vec<s::Intent>)> {
    let mut history_material = history::records::Material::pending(
        store,
        &state,
        &prepared.request.persona,
        &prepared.request.work,
        now,
    );
    if matches!(decision.continuation, p::Continuation::ReconsiderAt { .. }) {
        require(
            prepared.request.mode == Mode::Ordinary
                && prepared.reconsideration_interface.as_deref() == Some(RECONSIDERATION_INTERFACE),
            "timed reconsideration was not offered by this admitted interface",
        )?;
    }
    let admitted_exposure = planning_exposure.clone();
    // Ordinary mutation/authority checks do not yet provide a complete derived
    // exposure manifest. Their failures are explicitly unknown until a complete
    // render establishes the candidate context used by requested navigation.
    planning_exposure.unknown();
    if prepared.request.mode == Mode::SelectionRepair {
        let (state, report) =
            plan_selection_repair(state, prepared, decision, now, accepted_epoch, &history_material)?;
        return Ok((state, report, BTreeMap::new(), Vec::new()));
    }
    let actor = &prepared.request.persona;
    let work_id = &prepared.request.work;
    let original = state.clone();
    let mut allowed: BTreeSet<String> = decision
        .operations
        .iter()
        .map(|o| o.id().to_owned())
        .collect();
    let character_operation = decision
        .operations
        .iter()
        .find(|o| matches!(o, p::Operation::CharacterAdopt { .. }));
    let mut character_changed = false;
    let mut proposals = BTreeMap::new();
    if let Some(p::Operation::CharacterAdopt {
        id,
        base_revision,
        ocean,
        vad,
        own_voice,
        ..
    }) = character_operation
    {

        require(
            state.personas[actor]
                .character
                .as_ref()
                .map(|c| &c.revision)
                == base_revision.as_ref(),
            "character base conflict",
        )?;
        let necessary = necessary_character_writes(decision, own_voice)?;
        proposals = apply_writes(&mut state, &original, prepared, decision, &necessary, now)?;
        let voice = own_voice
            .iter()
            .map(|r| resolve(r, &proposals))
            .collect::<Result<Vec<_>>>()?;
        for r in &voice {
            require(
                r.lifetime.as_deref().is_none_or(|l| l == "work"),
                "mandatory character cannot expire on next_call",
            )?;
            require(
                record(&state, &file_reference(r)?)?.record.scope == f::Scope::Fragments,
                "own voice must bind exact fragments",
            )?;
        }
        let mut character = make_character(
            ocean.clone(),
            vad.clone(),
            voice,
            format!("persona:{actor}/invocation:{}", prepared.request.id),
        )?;
        let mut exposure = prepared_exposure(prepared)?.clone();
        exposure.sources.extend(
            character
                .own_voice
                .iter()
                .map(file_reference)
                .collect::<Result<Vec<_>>>()?,
        );
        character.exposure = Some(expanded_exposure(&state, &exposure)?);
        character_changed = state.personas[actor]
            .character
            .as_ref()
            .map(|c| &c.revision)
            != Some(&character.revision);
        if character_changed {
            allowed = necessary;
            allowed.insert(id.clone());
            state.personas.get_mut(actor).unwrap().character = Some(character);
        } else {
            state = original.clone();
        }
    }
    if !character_changed {
        require(
            state.personas[actor].character.is_some(),
            "initialization requires a coherent character proposal",
        )?;
        // Existing current-character sources cannot be revised through ordinary maintenance.
        let current_sources: BTreeSet<_> = state.personas[actor]
            .character
            .as_ref()
            .unwrap()
            .own_voice
            .iter()
            .map(|r| r.source.clone())
            .collect();
        if character_operation.is_none() {
            for op in &decision.operations {
                if let p::Operation::FileWrite { source, .. }
                | p::Operation::FileEdit { source, .. }
                | p::Operation::FileImport { source, .. }
                | p::Operation::FileRetire { source, .. } = op
                {
                    require(
                        !current_sources.contains(source),
                        "current own-voice mutation requires CharacterAdopt",
                    )?;
                }
            }
        }
    }
    // Validate every admitted interface before navigation or any model communication.
    let actions = validate_operation_interfaces(&state, prepared, decision, &allowed)?;
    if !character_changed {
        proposals = apply_writes(&mut state, &original, prepared, decision, &allowed, now)?;
        warnings::apply(&mut state, prepared, decision, now)?;
    }
    let mut intents = tools::stage(&mut state, prepared, decision, &allowed, &proposals, now)?;
    intents.extend(http_tools::stage(&mut state, prepared, decision, &allowed, now)?);
    intents.extend(host_tools::stage(&mut state, prepared, decision, &allowed, &proposals, now)?);
    let previous_focus = original.personas[actor].focus[work_id].clone();
    let fragments = select(
        &decision.next_fragments,
        &previous_focus.fragments,
        prepared,
        decision,
        &proposals,
        character_changed,
    )?;
    let assets = select(
        &decision.next_assets,
        &previous_focus.assets,
        prepared,
        decision,
        &proposals,
        character_changed,
    )?;
    let images = image_input::selection::select(
        &state, prepared, &decision.next_assets, &previous_focus.images, character_changed,
    )?;
    let provider_context = provider_continuation::select(
        store, &state, prepared, &decision.next_assets, previous_focus.provider_context.as_ref(),
        character_changed, &mut history_material.continuation,
    )?;
    with_read_validation(&state, || -> Result<()> {
        check_replacement(
            &state,
            prepared,
            &decision.next_fragments,
            &fragments,
            f::Scope::Fragments,
            now,
        )?;
        check_replacement(
            &state,
            prepared,
            &decision.next_assets,
            &assets,
            f::Scope::Assets,
            now,
        )
    })?;
    if !character_changed {
        // Stage provenance before consuming supplied observations, including on
        // no-op adoption. Later failure rolls this back with the candidate state.
        closure_readiness::retain_supplied(&mut state, prepared)?;
    }
    // The response's current-authority check preserves its admitted mandate,
    // including for task-scoped calls that allow independent peer progress.
    let judgment_mandate = original.board.work(&w::WorkId(work_id.clone()))?.current_mandate;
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
        focus.provider_context = provider_context;
        if !character_changed {
            focus
                .pending_observations
                .retain(|id| !prepared.supplied_observations.contains(id));
            provider_context_recovery::consumed(focus);
            discovery::retain_for_response(focus, prepared, decision);
            history::retain_for_response(focus, prepared, decision);
            focus.last_judgment = Some(decision.work.clone());
            focus.judgment_origin = Some(WorkJudgmentOrigin {
                invocation: prepared.request.id.clone(),
                admitted_work_version: prepared.work_version,
                mandate_revision: judgment_mandate,
                admission_serial: Some(prepared.admission_serial),
                admitted_at_unix: Some(prepared.at_unix),
            });
            focus.judgment_exposure = Some(prepared_exposure(prepared)?.clone());
            focus.continuation = Some(decision.continuation.clone());
            focus.authored_continuation = Some(AuthoredContinuation {
                invocation: prepared.request.id.clone(),
                value: decision.continuation.clone(),
                exposure: prepared_exposure(prepared)?.clone(),
            });
            focus.permit = matches!(decision.continuation, p::Continuation::Immediate { .. });
            focus.explicit_resume_permit = false;
            focus.ordinary_continuation = matches!(
                decision.continuation,
                p::Continuation::Immediate { .. }
                    | p::Continuation::Wait { .. }
                    | p::Continuation::ReconsiderAt { .. }
            );
        } else {
            // Complete this actual ordinary character transition with one fresh
            // decision under the accepted character. Explicit reconsideration
            // remains pending until that decision; it does not rearm an elapsed timer or accept the fenced
            // response's continuation. A further accepted character change needs
            // its own fresh decision. Initialization keeps its separate handover,
            // and every subsequent admission still checks current work controls.
            focus.permit = prepared.character_revision.is_some();
            focus.explicit_resume_permit = focus.permit
                && prepared.explicit_resume_at_admission;
            // Fence this response, not an earlier accepted ordinary continuation.
            // Its existing board eligibility must still authorize a fresh request
            // under the accepted character. Initialization gets no new route here.
            focus.ordinary_continuation =
                prepared.character_revision.is_some() && previous_focus.ordinary_continuation;
        }
    }
    character_development::adopt(&mut state, prepared, decision, &allowed, &proposals, character_changed, now)?;
    if !character_changed {
        affect::apply(&mut state, prepared, decision, now)?;
        maintenance::apply(&mut state, prepared, decision, &actions, now)?;
        maintenance::retain_outcomes(&mut state, prepared, decision, now)?;
        observability::accepted_writes(&mut state, prepared, decision, &allowed, &proposals, now)?;
        apply_work_actions(
            &mut state, &original, prepared, decision, &actions, &proposals, now,
        )?;
        questions::deliver_changes(&mut state, &original, prepared, now)?;
        // These checks share one immutable candidate. End the validation scope
        // before navigation can append observations or change source metadata.
        let (a, navigation_context_base, corpus) = with_read_validation(&state, || -> Result<_> {
            validate_messages(&state, prepared, decision, now)?;
            // A failed render can itself depend on a newly selected private source.
            // Successful rendering yields its exact bounded exposure; otherwise the
            // failed diagnostic remains conservatively unavailable to inference.
            planning_exposure.unknown();
            // Verify resulting mandatory/selected state before performing requested navigation.
            let navigation_context_base = render_mode_with_history(
                &state,
                &history_material,
                actor,
                work_id,
                &prepared.request.id,
                accepted_epoch,
                now,
                false,
                None,
                Some(prepared.navigation),
                prepared.launch_step_allowance.as_ref(),
                prepared.provider_preparation.as_ref().and_then(|audit| audit["transport_profile"].as_str()),
            )?;
            *planning_exposure = admitted_exposure;
            planning_exposure.include(&navigation_context_base.exposure);
            // A completely rendered but oversized candidate has known disclosure
            // restrictions. Retain them before refusing its size; never replay the
            // proposal later merely to reconstruct that diagnostic.
            require_render_fit(&navigation_context_base, state.config.context_bytes)?;
            let a = admission(&state.personas[actor], now);
            let before_corpus = planning_exposure.clone();
            planning_exposure.unknown();
            let corpus = corpus(&state, &a)?;
            *planning_exposure = before_corpus;
            Ok((a, navigation_context_base, corpus))
        })?;
        let mut navigation = f::NavigationBudget::new(prepared.navigation);
        let mut navigation_sources = BTreeSet::new();
        let mut navigation_exposure = Exposure::default();
        for operation in &decision.operations {
            // Discovery and history may emit no result when even their fixed
            // fallback cannot fit. Other navigation paths promise a receipt.
            let mut navigation_observation_emitted = true;
            let before_operation_exposure = planning_exposure.clone();
            let opaque_navigation = matches!(
                operation,
                p::Operation::Read { .. }
                    | p::Operation::Search { .. }
                    | p::Operation::Discover { .. }
                    | p::Operation::HistoryQuery { .. }
                    | p::Operation::HistoryRead { .. }
                    | p::Operation::HistoryRecordsQuery { .. }
                    | p::Operation::HistoryRecordRead { .. }
                    | p::Operation::HistoryRecordReadFromInput { .. }
            );
            // Until one of these operations emits its exact observation, an
            // error may have consulted authority not represented by Prepared.
            if opaque_navigation
                || matches!(
                    operation,
                    p::Operation::Assess { .. } | p::Operation::Communicate { .. }
                )
            {
                planning_exposure.unknown();
            }
            match operation {
                p::Operation::ImageRead { id, host_path, expected_sha256, detail } => {
                    image_input::read(&mut state, prepared, id, host_path,
                        expected_sha256.as_deref(), *detail, now)?;
                }
                p::Operation::Read { id, reference } => {
                    let reference = file_reference(&resolve(reference, &proposals)?)?;
                    let scanned_before = navigation.used().scanned_bytes;
                    let mut resolved_resource_limit = false;
                    let (mut payload, sources) = match corpus.read(
                        &reference,
                        &a,
                        &mut navigation,
                        state.config.navigation_per_call.result_bytes,
                    ) {
                        Ok(bundle) => (
                            json!({"result":bundle}),
                            bundle.entries.iter().map(|e| e.reference.clone()).collect(),
                        ),
                        Err(f::FilesError::NavigationExhausted) => {
                            // read reserves a positive worst-case scan before resolution.
                            // After that reservation, only a resolved bundle's result
                            // charge can produce NavigationExhausted.
                            resolved_resource_limit =
                                navigation.used().scanned_bytes > scanned_before;
                            (
                                json!({"status":"navigation_exhausted","text_supplied":false,"semantic_warnings":[]}),
                                Vec::new(),
                            )
                        }
                        Err(f::FilesError::ReadOverflow { .. }) => {
                            resolved_resource_limit = true;
                            (
                                json!({"status":"read_overflow","text_supplied":false,"semantic_warnings":[]}),
                                Vec::new(),
                            )
                        }
                        // This variant follows successful call/scan reservation.
                        // Resource and malformed-reference failures grant no diagnostic read.
                        Err(f::FilesError::ReadUnavailable(f::WithholdReason::Unavailable)) => {
                            warnings::unavailable_read(
                                &state,
                                &reference,
                                &a,
                                &mut navigation,
                                state.config.navigation_per_call.result_bytes,
                            )?
                        }
                        Err(_) => (
                            json!({"status":"unavailable","text_supplied":false,"semantic_warnings":[]}),
                            Vec::new(),
                        ),
                    };
                    // A post-resolution resource category depends on the complete
                    // permitted bundle. Retain that lineage without claiming supplied
                    // bodies or reassembling the bundle just to deliver its diagnostic.
                    let resource_exposure = if resolved_resource_limit {
                        match expanded_exposure(
                            &state,
                            &Exposure::new(
                                vec![reference.clone()],
                                Vec::new(),
                            ),
                        ) {
                            Ok(exposure) => Some(exposure),
                            Err(_) => {
                                // Failure to retain diagnostic lineage must not turn
                                // a recoverable read limit into a held decision.
                                payload = json!({"status":"unavailable","text_supplied":false,"semantic_warnings":[]});
                                None
                            }
                        }
                    } else {
                        None
                    };
                    let roots = if sources.iter().any(|supplied| covers(supplied, &reference)) {
                        vec![reference]
                    } else {
                        // An ineligible target can expose a permitted warning receipt
                        // without supplying, or attempting to reassemble, its bytes.
                        sources.clone()
                    };
                    navigation_sources.extend(sources.iter().cloned());
                    add_observation(
                        &mut state,
                        prepared,
                        id,
                        "qualified_read",
                        payload,
                        sources,
                        roots,
                        now,
                    )?;
                    if let Some(resource_exposure) = resource_exposure {
                        let observation = state
                            .observations
                            .get_mut(&observation_id(&prepared.request.id, "qualified_read", id))
                            .ok_or_else(|| held("read observation is missing"))?;
                        let exposure = observation
                            .exposure
                            .as_mut()
                            .ok_or_else(|| held("read observation has unknown exposure"))?;
                        extend_exposure(exposure, &resource_exposure);
                    }
                }
                p::Operation::HistoryRecordsQuery { .. }
                | p::Operation::HistoryRecordRead { .. }
                | p::Operation::HistoryRecordReadFromInput { .. } => {
                    navigation_observation_emitted = history::records::apply(
                        &mut state,
                        prepared,
                        operation,
                        &mut navigation,
                        navigation_context_base.total,
                        &navigation_context_base.exposure,
                        planning_exposure,
                        now,
                        store,
                        &mut history_material,
                    )?;
                }
                p::Operation::HistoryQuery { .. } | p::Operation::HistoryRead { .. } => {
                    navigation_observation_emitted = history::apply(
                        &mut state,
                        prepared,
                        operation,
                        &mut navigation,
                        navigation_context_base.total,
                        &navigation_context_base.exposure,
                        planning_exposure,
                        now,
                    )?;
                }
                p::Operation::InspectWork {
                    id,
                    collection,
                    limit,
                    cursor,
                } => {
                    work_inspection::apply(
                        &mut state,
                        prepared,
                        id,
                        *collection,
                        *limit,
                        cursor.as_deref(),
                        &mut navigation,
                        navigation_context_base.total,
                        &navigation_context_base.exposure,
                        planning_exposure,
                        now,
                    )?;
                }
                p::Operation::Search {
                    id,
                    scope: requested,
                    query,
                    regex,
                    limit,
                } => {
                    let request = f::DiscoveryRequest {
                        scope: scope(*requested),
                        surface: f::SearchSurface::Text {
                            representation: f::Representation::Utf8,
                        },
                        mode: if *regex {
                            f::SearchMode::Regex {
                                pattern: query.clone(),
                                dialect: f::RegexDialect::RustRegex1,
                            }
                        } else {
                            f::SearchMode::Literal {
                                needle: query.clone(),
                            }
                        },
                        hidden_paths: f::HiddenPaths::Include,
                        retirement: f::RetirementFilter::AllRetained,
                    };
                    // Retain exact consulted provenance even for zero hits or
                    // failed scans, including retired and annotated revisions.
                    let consulted = state
                        .sources
                        .values()
                        .flat_map(|s| &s.revisions)
                        .filter(|r| r.record.scope == scope(*requested))
                        .map(|r| r.record.reference(f::Representation::Utf8))
                        .filter(|r| lineage_permitted(&state, std::slice::from_ref(r), &a))
                        .collect::<Vec<_>>();
                    navigation_sources.extend(consulted.iter().cloned());
                    let page = corpus.discover(
                        &request,
                        &a,
                        f::PageLimits {
                            scan_bytes: prepared.navigation.scanned_bytes,
                            matches: prepared.navigation.matches,
                            result_bytes: prepared.navigation.result_bytes,
                            results: *limit,
                        },
                        &mut navigation,
                        None,
                    );
                    let (payload, sources) = match page {
                        Ok(page) => (
                            json!({"request":request,"page":page.rendered_json()?,"cursor_retained":false,
                            "continuation_requires_explicit_new_query":true}),
                            consulted.clone(),
                        ),
                        Err(error) => (
                            json!({"request":request,"status":"failed","error":error.to_string(),"coverage_complete":false}),
                            consulted,
                        ),
                    };
                    add_observation(
                        &mut state,
                        prepared,
                        id,
                        "discovery",
                        payload,
                        sources,
                        Vec::new(),
                        now,
                    )?;
                }
                p::Operation::Discover {
                    id,
                    request,
                    limit,
                    cursor,
                } => {
                    navigation_observation_emitted = discovery::execute(
                        &mut state,
                        prepared,
                        id,
                        request,
                        *limit,
                        cursor.as_deref(),
                        &corpus,
                        &a,
                        &mut navigation,
                        now,
                    )?;
                }
                p::Operation::Assess {
                    id,
                    subject,
                    criteria,
                    evidence,
                    judgment,
                } => {
                    let subject = resolve(subject, &proposals)?;
                    let reference = file_reference(&subject)?;
                    f::assemble(
                        &corpus,
                        &[reference],
                        &[],
                        &[],
                        &a,
                        state.config.context_bytes,
                        0,
                        0,
                    )?;
                    let interpretation_id =
                        composite_id("interpretation", &[&prepared.request.id, id]);
                    require(
                        !state.interpretations.contains_key(&interpretation_id),
                        "interpretation identity conflict",
                    )?;
                    state.interpretations.insert(interpretation_id, json!({
                        "actor":actor,"work":work_id,"invocation":prepared.request.id,"subject":subject,
                        "criteria":criteria,"cited_identifiers":evidence,"judgment":judgment,
                        "source":"model_judgment","formal_review":false,"evidence_authenticated":false}));
                }
                p::Operation::Communicate {
                    id,
                    recipient,
                    subject,
                    text,
                    reference_handles,
                    reference_operations,
                } => {
                    let references = message_references::resolve(
                        prepared, decision, &proposals, reference_handles, reference_operations,
                    )?;
                    deposit_message(
                        &mut state, prepared, &composite_id("operation", &[id]),
                        recipient, subject, text, &references, now,
                    )?;
                }
                _ => (),
            }
            if opaque_navigation && !navigation_observation_emitted {
                *planning_exposure = before_operation_exposure.clone();
            }
            let navigation_kind = match operation {
                p::Operation::Read { .. } => Some("qualified_read"),
                p::Operation::InspectWork { .. } => Some("work_inspection"),
                p::Operation::HistoryRecordsQuery { .. } if navigation_observation_emitted => {
                    Some("history_records_query")
                }
                p::Operation::HistoryRecordRead { .. }
                | p::Operation::HistoryRecordReadFromInput { .. } if navigation_observation_emitted => {
                    Some("history_record_read")
                }
                p::Operation::HistoryQuery { .. } if navigation_observation_emitted => {
                    Some("history_query")
                }
                p::Operation::HistoryRead { .. } if navigation_observation_emitted => {
                    Some("history_read")
                }
                p::Operation::Search { .. } => Some("discovery"),
                p::Operation::Discover { .. } if navigation_observation_emitted => {
                    Some("discovery")
                }
                _ => None,
            };
            if let Some(kind) = navigation_kind {
                // Later results and accounting depend on the remaining shared
                // budget, which earlier consulted private metadata can affect.
                // Preserve that causality without supplying additional bodies.
                let id = observation_id(&prepared.request.id, kind, operation.id());
                let observation = state
                    .observations
                    .get_mut(&id)
                    .ok_or_else(|| held("navigation observation is missing"))?;
                if matches!(operation, p::Operation::Discover { .. }) {
                    navigation_sources.extend(observation.sources.iter().cloned());
                }
                let exposure = observation
                    .exposure
                    .as_mut()
                    .ok_or_else(|| held("navigation observation has unknown exposure"))?;
                extend_exposure(exposure, &navigation_exposure);
                extend_exposure(&mut navigation_exposure, exposure);
                if opaque_navigation {
                    *planning_exposure = before_operation_exposure;
                }
                planning_exposure.include(exposure);
            }
        }
        if let p::ReplyDisposition::Authored { audience, text, reference_handles, reference_operations } = &decision.reply {
            let references = message_references::resolve(
                prepared, decision, &proposals, reference_handles, reference_operations,
            )?;
            planning_exposure.unknown();
            for (index, recipient) in audience.iter().enumerate() {
                deposit_message(
                    &mut state,
                    prepared,
                    &composite_id("reply", &[&index.to_string()]),
                    recipient,
                    "Authored reply",
                    text,
                    &references,
                    now,
                )?;
            }
        }
        discovery::retain_pending(
            state
                .personas
                .get_mut(actor)
                .unwrap()
                .focus
                .get_mut(work_id)
                .unwrap(),
        );
        history::retain_pending(
            state
                .personas
                .get_mut(actor)
                .unwrap()
                .focus
                .get_mut(work_id)
                .unwrap(),
        );
        // Every scan/read allowance was durably removed from the work account at
        // preparation. A failed save cannot refund or repeat that allowance.
        add_observation(
            &mut state,
            prepared,
            "host-navigation-account",
            "host_accounting",
            json!({"actual_navigation":navigation.used(),"reserved_allowance":prepared.navigation,
                "allowance_refunded":false,"scope":observability::NAVIGATION_ACCOUNTING_SCOPE}),
            navigation_sources.into_iter().collect(),
            Vec::new(),
            now,
        )?;
        let accounting_id = observation_id(
            &prepared.request.id,
            "host_accounting",
            "host-navigation-account",
        );
        let accounting = state.observations.get_mut(&accounting_id).unwrap();
        extend_exposure(accounting.exposure.as_mut().unwrap(), &navigation_exposure);
    }
    // The final render and aggregate selection checks see exactly the same
    // state. Drop their catalogue and ancestry cache before updating the focus.
    let fitted = with_read_validation(&state, || -> Result<_> {
        let before_final_render = planning_exposure.clone();
        planning_exposure.unknown();
        image_input::selection::validate_replacement(&state, prepared, &decision.next_assets, now)?;
        let fitted = render_mode_with_history(
            &state,
            &history_material,
            actor,
            work_id,
            &prepared.request.id,
            accepted_epoch,
            now,
            false,
            None,
            None,
            prepared.launch_step_allowance.as_ref(),
            prepared.provider_preparation.as_ref().and_then(|audit| audit["transport_profile"].as_str()),
        )?;
        *planning_exposure = before_final_render;
        planning_exposure.include(&fitted.exposure);
        require_render_fit(&fitted, state.config.context_bytes)?;
        // Aggregate-replacement checks may consult more than the successful final
        // rendering. Preserve their existing conservative failure boundary.
        let before_aggregate_check = planning_exposure.clone();
        planning_exposure.unknown();
        check_aggregate_replacement(&state, prepared, decision, &previous_focus, &fitted, now)?;
        *planning_exposure = before_aggregate_check;
        Ok(fitted)
    })?;
    let persona = state.personas.get_mut(actor).unwrap();
    let focus = persona.focus.get_mut(work_id).unwrap();
    focus.selection_fit = Some(fit_checkpoint(&fitted));
    focus.repair_trigger = None;
    persona.active_invocation = None;
    persona.owner_epoch = increment(persona.owner_epoch)?;
    let report = AdoptionReport {
        status: if character_changed {
            AdoptionStatus::CharacterOnly
        } else {
            AdoptionStatus::Adopted
        },
        invocation_id: prepared.request.id.clone(),
        accepted_epoch: None,
        applied: decision
            .operations
            .iter()
            .filter(|o| allowed.contains(o.id()))
            .map(|o| o.id().to_owned())
            .collect(),
        fenced: decision
            .operations
            .iter()
            .filter(|o| !allowed.contains(o.id()))
            .map(|o| o.id().to_owned())
            .collect(),
        reason: if character_changed {
            Some("Character unit accepted; every other operation, reply, work judgment, and newly proposed continuation fenced. For an already initialized persona, this transition permits one fresh decision under current work controls without rearming an elapsed timer or creating a new operator resume. Initialization retains its separate handover.".into())
        } else {
            warnings::adoption_reason(decision)
        },
        synthetic: prepared.request.profile == Profile::Synthetic,
        usage_is_unknown: true,
    };
    Ok((state, report, proposals, intents))
}

