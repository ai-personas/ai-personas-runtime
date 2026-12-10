//! Exposure tracing, lineage attribution, file references, and selection helpers.
use super::*;

pub(super) fn current_policy<'a>(state: &'a State, id: &str) -> Result<&'a f::Policy> {
    state
        .config
        .policies
        .active_policies
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| held("policy absent"))
}

// Policies remain exact provenance records; UR-052 removes access and sharing gates.
pub(super) fn policy_permitted(_state: &State, _policy: &f::Policy, _a: &f::Admission) -> bool {
    true
}

pub(super) fn admission(persona: &Persona, now: i64) -> f::Admission {
    f::Admission {
        principal: persona.seed.id.clone(),
        destination: persona.seed.destination.clone(),
        audience: persona.seed.audience.clone(),
        now_unix: now,
    }
}

pub(super) fn record<'a>(state: &'a State, reference: &f::Reference) -> Result<&'a ManagedRevision> {
    let source = state
        .sources
        .get(&reference.source)
        .ok_or_else(|| held("exact source unavailable"))?;
    source
        .revisions
        .iter()
        .find(|r| r.record.revision == reference.revision)
        .ok_or_else(|| held("exact revision unavailable"))
}

pub(super) fn scoped_policy(kind: &str, source: &str, revision: &str, policy: &f::Policy) -> ScopedPolicy {
    ScopedPolicy::new(ScopedPolicyValue {
        source: composite_id(kind, &[source]),
        revision: revision.into(),
        policy: policy.clone(),
    })
}

pub(super) fn extend_exposure(target: &mut Exposure, source: &Exposure) {
    target.sources.extend(source.sources.iter().cloned());
    target.sources.sort();
    target.sources.dedup();
    extend_policies(&mut target.policies, &source.policies);
}

fn extend_policies(target: &mut Vec<ScopedPolicy>, source: &[ScopedPolicy]) {
    if source.is_empty() { return; }
    let mut policies = exposure::PolicyCollector::new(std::mem::take(target));
    policies.extend(source);
    *target = policies.into_vec();
}

pub(super) fn prepared_exposure(prepared: &Prepared) -> Result<&Exposure> {
    prepared
        .exposure
        .as_ref()
        .ok_or_else(|| held("request has unknown exposure lineage"))
}

pub(super) fn work_exposure(state: &State, work: &str) -> Result<Exposure> {
    let meta = state
        .work_meta
        .get(work)
        .ok_or_else(|| held("work metadata absent"))?;
    if let Some(exposure) = &meta.exposure {
        return Ok(exposure.clone());
    }
    require(
        matches!(&meta.original.origin, NeedOrigin::Human),
        "legacy persona-origin work has unknown lineage",
    )?;
    Ok(Exposure::new(
        Vec::new(),
        vec![scoped_policy(
            "work-need",
            work,
            &digest(&meta.original)?,
            current_policy(state, &meta.original.policy_id)?,
        )],
    ))
}

pub(super) fn character_exposure(character: &Character) -> Result<Exposure> {
    if let Some(exposure) = &character.exposure {
        return Ok(exposure.clone());
    }
    require(
        character.attribution.starts_with("operator-import:"),
        "legacy authored character has unknown lineage",
    )?;
    Ok(Exposure::new(
        character
            .own_voice
            .iter()
            .map(file_reference)
            .collect::<Result<_>>()?,
        Vec::new(),
    ))
}

pub(super) fn expanded_exposure(state: &State, input: &Exposure) -> Result<Exposure> {
    trace_exposure::<true>(state, &input.sources, &input.policies)
}

pub(super) fn check_exposure(state: &State, input: &Exposure) -> Result<()> {
    exposure::check_lineage(state, &input.sources)
}

pub(super) fn trace_exposure<const RETAIN: bool>(
    state: &State,
    sources: &[f::Reference],
    policies: &[ScopedPolicy],
) -> Result<Exposure> {
    trace_exposure_with_validated::<RETAIN>(state, sources, policies, None)
}

pub(super) fn trace_exposure_with_validated<'a, const RETAIN: bool>(
    state: &'a State,
    sources: &'a [f::Reference],
    policies: &[ScopedPolicy],
    validated: Option<&mut BTreeSet<f::Reference>>,
) -> Result<Exposure> {
    // The visited set is the complete final source list. Do not repeatedly
    // merge and sort an intermediate list that would be replaced at the end.
    // Validation follows every edge but needs no returned sources or policies.
    let mut policies = exposure::PolicyCollector::new(
        if RETAIN { policies.to_vec() } else { Vec::new() },
    );
    // The same ancestor can occur on many edges. Borrow references throughout
    // this immutable walk instead of cloning their strings on every edge.
    // Only the final unique manifest/cache needs owned references. A projected
    // warning may own its exposure, so keep that case owned without assuming
    // its source list is empty.
    let mut pending: Vec<std::borrow::Cow<'a, f::Reference>> = sources.iter()
        .map(std::borrow::Cow::Borrowed).collect();
    // Membership compares the complete reference. Traversal still follows the
    // same stack order; sort only the final source list, not every visited edge.
    let mut seen = std::collections::HashSet::new();
    while let Some(reference) = pending.pop() {
        if !seen.insert(reference.clone()) {
            continue;
        }
        // Validation can reuse a fully checked ancestry within one immutable
        // snapshot. Collection must still visit every source and policy.
        if !RETAIN && validated.as_ref().is_some_and(|known| known.contains(reference.as_ref())) {
            continue;
        }

        let stored = record(state, &reference)?;
        if let Some(inherited) = &stored.exposure {
            let inherited = warnings::inherited_exposure::<RETAIN>(state, &reference, inherited)?;
            if RETAIN {
                policies.extend(&inherited.policies);
            }
            match inherited {
                std::borrow::Cow::Borrowed(inherited) => pending.extend(inherited.sources.iter()
                    .map(std::borrow::Cow::Borrowed)),
                std::borrow::Cow::Owned(inherited) => pending.extend(inherited.sources.iter().cloned()
                    .map(std::borrow::Cow::Owned)),
            }
        } else {
            require(
                revision_importer(&state.sources[&reference.source], stored).is_some(),
                "revision has unknown exposure lineage",
            )?;
        }
        if RETAIN {
            let restriction = scoped_policy(
                "file",
                &reference.source,
                &reference.revision,
                &stored.record.policy,
            );
            policies.insert(&restriction);
        }
        pending.extend(stored.lineage.iter().map(std::borrow::Cow::Borrowed));
        pending.extend(stored.record.qualifications.iter().map(std::borrow::Cow::Borrowed));
        for binding in state
            .accepted_bindings
            .iter()
            .filter(|b| b.source == reference.source && b.file_revision == reference.revision)
        {
            if RETAIN {
                let restriction = scoped_policy(
                    "accepted-binding",
                    &binding.id,
                    &binding.revision,
                    &binding.policy,
                );
                policies.insert(&restriction);
            }
            match &binding.disposition {
                f::BindingDisposition::Qualify { required }
                | f::BindingDisposition::Cite { references: required } => {
                    pending.extend(required.iter().map(std::borrow::Cow::Borrowed))
                }
                _ => (),
            }
        }

    }
    let mut result = Exposure::default();
    if RETAIN {
        result.sources = seen.into_iter().map(std::borrow::Cow::into_owned).collect();
        result.sources.sort();
        result.policies = policies.into_vec();
    } else if let Some(validated) = validated {
        // Commit only after the complete traversal succeeds. In particular,
        // nodes visited before a missing edge or invalid receipt are not valid.
        validated.extend(seen.into_iter().map(std::borrow::Cow::into_owned));
    }

    Ok(result)
}

pub(super) fn exposure_permitted(state: &State, exposure: &Exposure, _a: &f::Admission) -> bool {
    // Policies retain attribution but impose no access gate (UR-052).
    check_exposure(state, exposure).is_ok()
}

pub(super) fn lineage_permitted(state: &State, roots: &[f::Reference], _a: &f::Admission) -> bool {
    exposure::check_lineage(state, roots).is_ok()
}

pub(super) fn revision_importer<'a>(source: &'a Source, stored: &'a ManagedRevision) -> Option<&'a str> {
    match &stored.origin {
        Some(RevisionOrigin::OperatorImport { operator, .. }) => Some(operator.as_str()),
        Some(RevisionOrigin::HostFileImport { persona, .. }) => Some(persona.as_str()),
        // Historical imports created the first revision. Source-level provenance
        // cannot establish the origin of any later revision of that source.
        None if source
            .revisions
            .first()
            .is_some_and(|first| first.record.revision == stored.record.revision) =>
        {
            source.imported_by.as_deref()
        }
        _ => None,
    }
}

pub(super) fn attributed_context(
    state: &State,
    rendered: &str,
    references: &[f::Reference],
) -> Result<String> {
    let mut value: Value = serde_json::from_str(rendered)?;
    observability::actionable_context(&mut value)?;
    let attribution = references
        .iter()
        .map(|reference| {
            let source = &state.sources[&reference.source];
            let stored = record(state, reference)?;
            let imported_by = revision_importer(source, stored);
            let author_status = match &stored.origin {
                Some(RevisionOrigin::OperatorImport { .. }) => "operator-imported author assertion",
                Some(RevisionOrigin::PersonaInvocation { .. }) => "accepted persona authorship",
                Some(RevisionOrigin::NativeFileEdit { .. }) => {
                    "accepted persona-authored edits; untouched bytes retain their exact base provenance"
                }
                Some(RevisionOrigin::HostFileImport { .. }) => {
                    "host-file bytes imported at the persona's request; content authorship and skill use are not established"
                }
                Some(RevisionOrigin::HostCommandResult { .. }) => {
                    "host-retained historical command result; only the selected representation and range are supplied"
                }
                Some(RevisionOrigin::HttpFetchResult { .. }) => {
                    "host-retained HTTPS response; untrusted remote text, server build unknown"
                }
                Some(RevisionOrigin::ComputationResult { .. }) => {
                    "host-retained computation result; no persona authorship or correctness claim"
                }
                Some(RevisionOrigin::LocalEvidence { .. }) => {
                    "host-retained local mock evidence; no persona authorship or goal-success claim"
                }
                None if imported_by.is_some() => {
                    "legacy operator-imported author assertion; exact event unavailable"
                }
                None => "legacy revision origin unavailable",
            };
            let mut actionable = serde_json::to_value(reference)?;
            observability::actionable_reference(&mut actionable)?;
            let mut attribution = json!({"reference":actionable,"imported_by":imported_by,
            "recorded_author":stored.record.author,"origin":stored.origin,
            "author_status":author_status});
            if let Some(RevisionOrigin::HostCommandResult {
                actor, work, invocation_id, intent_id, ..
            }) = &stored.origin {
                let observation = state.host_command_jobs.get(intent_id)
                    .filter(|job| job.result_source.as_ref().is_some_and(|result|
                        result.source == reference.source && result.revision == reference.revision))
                    .and_then(|job| job.observation.as_ref())
                    .and_then(|id| state.observations.get(id))
                    .filter(|observation| observation.kind == "host_command_result"
                        && &observation.actor == actor && &observation.work == work
                        && observation.invocation.as_ref() == Some(invocation_id)
                        && observation.payload["intent"].as_str() == Some(intent_id.as_str()));
                attribution["observation"] = json!({
                    "id":observation.map(|value| &value.id),
                    "recorded_at_unix":observation.map(|value| value.at_unix),
                    "meaning":"Immutable output from the originating command, not a fresh observation of host paths. Selecting or rereading this record does not run the command again. The timestamp is when the runtime recorded the outcome, not when every output byte was produced; null means that recording metadata is unavailable."
                });
            }
            Ok(attribution)
        })
        .collect::<Result<Vec<_>>>()?;
    value
        .as_object_mut()
        .ok_or_else(|| held("qualified context is not an object"))?
        .insert(
            "source_attribution".into(),
            serde_json::to_value(attribution)?,
        );
    Ok(serde_json::to_string(&value)?)
}

pub(super) fn corpus(state: &State, _a: &f::Admission) -> Result<std::sync::Arc<f::Corpus>> {
    exposure::cached_corpus(state, || phase_timing::measure("runtime.build_corpus", || {
        // This cache never crosses a catalogue build or a runtime-state change.
        let mut validated = BTreeSet::new();
        let records = state
            .sources
            .values()
            .flat_map(|s| s.revisions.iter())
            .filter(|r| trace_exposure_with_validated::<false>(
                state,
                &[r.record.reference(f::Representation::Utf8)],
                &[],
                Some(&mut validated),
            ).is_ok())
            .map(|r| r.record.clone())
            .collect::<Vec<_>>();
        let mut bindings = state.accepted_bindings.clone();
        bindings.extend(tools::result_bindings(state, &records)?);
        Ok(f::Corpus::from_shared_revisions(
            records,
            state.config.policies.clone(),
            state.config.corpus.clone(),
        )?
        .with_bindings(bindings)?
        .with_retired_sources(state.sources.iter().filter(|(_, source)| source.retired)
            .map(|(id, _)| id.clone()).collect()))
    }))
}

pub(super) fn validate_inventory(state: &State) -> Result<()> {
    f::Corpus::from_shared_revisions(
        state
            .sources
            .values()
            .flat_map(|s| s.revisions.iter().map(|r| r.record.clone())),
        state.config.policies.clone(),
        state.config.corpus.clone(),
    )?
    .with_bindings(state.accepted_bindings.clone())?;
    Ok(())
}

pub(super) fn file_reference(reference: &p::ExactRef) -> Result<f::Reference> {
    lifetime(reference)?;
    let representation = if reference.representation == "utf8" {
        f::Representation::Utf8
    } else if reference.representation == "bytes_metadata" {
        require(reference.start.is_none() && reference.end.is_none(),
            "byte metadata names a complete retained file and has no range")?;
        f::Representation::BytesMetadata
    } else if let Some(pointer) = reference.representation.strip_prefix("json_string:") {
        f::Representation::JsonString {
            pointer: pointer.into(),
        }
    } else {
        return Err(RuntimeError::NotReady(
            "unsupported exact representation".into(),
        ));
    };
    Ok(f::Reference::new(f::ReferenceValue {
        source: reference.source.clone(),
        revision: reference.revision.clone(),
        representation,
        start: reference
            .start
            .map(usize::try_from)
            .transpose()
            .map_err(|_| invalid("range overflow"))?,
        end: reference
            .end
            .map(usize::try_from)
            .transpose()
            .map_err(|_| invalid("range overflow"))?,
    }))
}

/// A host-owned reference is actionable only if the strict wire profile can
/// name the same representation and range. Never rewrite authored JSON to fit.
pub(super) fn checked_wire_reference(reference: &f::Reference, path: &str) -> Result<p::ExactRef> {
    let wire = wire_reference(reference);
    p::check_reference(&wire, path)?;
    require(
        file_reference(&wire).is_ok_and(|decoded| decoded == *reference),
        "unsupported Decision reference representation",
    )?;
    Ok(wire)
}

pub(super) fn check_import_references(record: &f::FileRevision, path: &str) -> Result<()> {
    checked_wire_reference(&record.reference(f::Representation::Utf8), path)?;
    for (index, qualification) in record.qualifications.iter().enumerate() {
        checked_wire_reference(qualification, &format!("import.qualifications[{index}]"))?;
    }
    Ok(())
}

pub(super) fn wire_reference(reference: &f::Reference) -> p::ExactRef {
    p::ExactRef {
        source: reference.source.clone(),
        revision: reference.revision.clone(),
        representation: match &reference.representation {
            f::Representation::Utf8 => "utf8".into(),
            f::Representation::BytesMetadata => "bytes_metadata".into(),
            f::Representation::JsonString { pointer } => format!("json_string:{pointer}"),
            f::Representation::Unsupported { name } => name.clone(),
        },
        start: reference.start.map(|n| n as u64),
        end: reference.end.map(|n| n as u64),
        lifetime: None,
    }
}

pub(super) fn lifetime(reference: &p::ExactRef) -> Result<()> {
    require(
        matches!(
            reference.lifetime.as_deref(),
            None | Some("work") | Some("next_call")
        ),
        "unsupported selection lifetime",
    )
}

pub(super) fn character_refs(persona: &Persona) -> Result<Vec<f::Reference>> {
    persona
        .character
        .as_ref()
        .map(|c| c.own_voice.iter().map(file_reference).collect())
        .unwrap_or_else(|| Ok(Vec::new()))
}

pub(super) fn active_selection(selection: &Option<Vec<Selected>>, serial: u64) -> Vec<Selected> {
    selection
        .as_ref()
        .into_iter()
        .flatten()
        .filter(|s| s.last_admission.is_none_or(|last| serial <= last))
        .cloned()
        .collect()
}

pub(super) fn selection_digest(
    character: Option<&str>,
    fragments: &[Selected],
    assets: &[Selected],
    images: &[image_input::selection::Selected],
    provider_context: Option<&provider_continuation::Selected>,
) -> Result<String> {
    if let Some(provider_context) = provider_context {
        digest(&("provider-context-selection-v1", character, fragments, assets, images, provider_context))
    } else if images.is_empty() {
        digest(&(character, fragments, assets))
    } else {
        digest(&("multimodal-selection-v1", character, fragments, assets, images))
    }
}

/// Carry measured evidence through only mechanical expiry of retained entries.
/// Retained deadlines bound the candidate sets; an exact old witness hash proves
/// their character, references, ranges and lifetimes without guessing past state.
/// No reference, lifetime, byte measurement, permission or allowance is changed.
pub(super) fn carry_expiry_witness(
    focus: &mut Focus,
    character_revision: Option<&str>,
) -> Result<()> {
    let serial = focus.work_admission_serial;
    let next = increment(serial)?;
    if focus.selection_fit.is_none() && focus.repair_trigger.is_none() {
        return Ok(());
    }
    let deadlines: BTreeSet<_> = focus
        .fragments
        .iter()
        .chain(focus.assets.iter())
        .flatten()
        .filter_map(|selected| selected.last_admission)
        .chain(focus.images.iter().filter_map(|selected| selected.last_admission))
        .chain(focus.provider_context.iter().filter_map(|selected| selected.last_admission))
        .filter(|last| *last <= serial)
        .collect();
    if deadlines.is_empty() {
        return Ok(());
    }
    let remaining = selection_digest(
        character_revision,
        &active_selection(&focus.fragments, next),
        &active_selection(&focus.assets, next),
        &image_input::selection::active(&focus.images, next),
        focus.provider_context.as_ref().filter(|selected| selected.active(next)),
    )?;
    for deadline in deadlines {
        let previous = selection_digest(
            character_revision,
            &active_selection(&focus.fragments, deadline),
            &active_selection(&focus.assets, deadline),
            &image_input::selection::active(&focus.images, deadline),
            focus.provider_context.as_ref().filter(|selected| selected.active(deadline)),
        )?;
        if let Some(fit) = &mut focus.selection_fit {
            if fit.selection_sha256 == previous {
                fit.selection_sha256.clone_from(&remaining);
            }
        }
        if let Some(trigger) = &mut focus.repair_trigger {
            if trigger.selection_sha256 == previous {
                trigger.selection_sha256.clone_from(&remaining);
            }
        }
    }
    Ok(())
}

pub(super) fn allocate_navigation(
    _remaining: &mut f::NavigationLimits,
    requested: f::NavigationLimits,
) -> f::NavigationLimits {
    // Preserve the old per-call accounting estimate without draining a work quota.
    // NavigationBudget records actual usage without a cumulative ceiling.
    requested
}

pub(super) fn corpus_for_delivery(state: &State, a: &f::Admission) -> Result<std::sync::Arc<f::Corpus>> {
    corpus(state, a)
}

