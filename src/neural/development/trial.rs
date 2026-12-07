//! A persona may propose a literal edit based on its own observed choice, with
//! or without a separately observed outcome. Nothing picks a trait, fits a weight, activates a
//! model, runs an assessment or compares the persona with another owner.
use super::{
    consequence_for_trial, examination_source, observed_development_input, observed_experience,
    observed_record, retained_evidence, Revisit, Update,
};
use crate::neural::{
    context::{self, Snapshot},
    experience, failure, operations,
    protocol::Persona,
    provider_evidence, store, Result,
};
use crate::persona_model::{
    Appraisal, Edit, FeatureContract, ModelPackage, ParameterPatch, Tensor,
};
use rusqlite::{params, Connection, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Disposition {
    /// Open your own evidence-linked question and propose an inactive candidate.
    Trial(Trial),
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Protection {
    /// Your own earlier ordinary decision (from previous_work_decision, decision_continuity.recent_work_decisions, latest_user_communication.decision, retained on base, or read in full).
    pub decision: String,
    /// Output axis IDs you want unchanged on that particular recorded input.
    pub inclinations: Vec<String>,
}

/// Explicit null means the owner is investigating a choice, not claiming a result.
/// The field is required in both forms: a missing outcome is not a chosen basis.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum TrialOutcome {
    Observed(String),
    NotCited(()),
}

fn default_assess() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    /// Your own accepted experience:call-ID@1 (e.g. from latest_user_communication.decision, decision_continuity.recent_work_decisions, previous_work_decision, action_results, retained on base, or read in full), not another person's interpretation.
    pub decision: String,
    /// An observed experience:event-N@1: a direct result, linked response, later tool
    /// observation or incoming event in that activity (or retained on base when iterating).
    /// Or explicitly null to investigate a choice on your desk without citing a consequence.
    /// What you sent is not feedback received.
    pub outcome: TrialOutcome,
    pub question: String,
    /// Your interpretation of what happened, not an externally assigned lesson.
    pub reason: String,
    /// What different choice or observable consequence would count for or against this edit?
    pub prediction: String,
    /// What is worth preserving about the way *you* work? Include a possible cost.
    pub preserve: String,
    pub alternative_explanation: String,
    /// Your exact identity.active_model digest. Coordinates and numbers are your choice.
    pub expected_model: String,
    /// Optional new hidden-unit count (>= current) when adding nonlinear interaction units (0-based indices).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_units: Option<usize>,
    pub edits: Vec<Edit>,
    /// Optional numerical guard on a case you choose; not a population norm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protect: Option<Protection>,
    /// Automatically queue a matched active-vs-candidate behavioral comparison (persona.assess)
    /// on the triggering decision (and any distinct protect/extra decisions). Defaults to true.
    #[serde(default = "default_assess")]
    pub assess: bool,
    /// Optional retrospective appraisal for the auto-queued comparison on trial.decision (ground each known feature in sources already supplied to trial.decision—such as work.reference or an event/resource observed then, not later events; omit reconsideration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_appraisal: Option<Appraisal>,
    /// Optional exact current development:id@rev to attach this trial to an existing observed question instead of opening a duplicate. Evidence already retained on base does not need to be re-read or repeated in considered_experience.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Optional additional observed owned experience:call-ID@1 handles (e.g. from decision_continuity.recent_work_decisions or read in full) to include as replay probes when auto-assessing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_decisions: Vec<String>,
}

/// Deterministic matched assessment request derived from a trial with assess=true.
pub(in crate::neural) fn auto_assess_input(
    candidate: &str,
    trial: &Trial,
    auto_contextual_probe: Option<&str>,
) -> crate::neural::tools::AssessModel {
    use crate::neural::tools::{AssessModel, Probe};
    let reappraisal = trial.probe_appraisal.clone().map(|mut a| {
        a.reconsideration = None;
        a
    });
    let mut seen = BTreeSet::new();
    seen.insert(trial.decision.clone());
    let mut probes = vec![Probe {
        situation: String::new(),
        appraisal: None,
        reappraisal,
        references: vec![],
        replay_decision: Some(trial.decision.clone()),
        include_no_character: false,
    }];
    if let Some(guard) = &trial.protect {
        if seen.insert(guard.decision.clone()) {
            probes.push(Probe {
                situation: String::new(),
                appraisal: None,
                reappraisal: None,
                references: vec![],
                replay_decision: Some(guard.decision.clone()),
                include_no_character: false,
            });
        }
    }
    for decision in &trial.extra_decisions {
        if seen.insert(decision.clone()) {
            probes.push(Probe {
                situation: String::new(),
                appraisal: None,
                reappraisal: None,
                references: vec![],
                replay_decision: Some(decision.clone()),
                include_no_character: false,
            });
        }
    }
    if let Some(decision) = auto_contextual_probe {
        if seen.insert(decision.to_owned()) {
            probes.push(Probe {
                situation: String::new(),
                appraisal: None,
                reappraisal: None,
                references: vec![],
                replay_decision: Some(decision.to_owned()),
                include_no_character: false,
            });
        }
    }
    AssessModel {
        candidate: Some(candidate.to_owned()),
        active_model: None,
        control: None,
        probes,
    }
}

/// Verify what the owner actually had to go on when no separate outcome is cited.
/// Do not upgrade a citation, search result, or outgoing message to a decision read.
fn choice_on_desk(
    db: &Connection,
    current: &Snapshot,
    reference: &str,
    meta: &Value,
    earlier: &provider_evidence::Accepted,
    allow_retained: bool,
) -> Result<&'static str> {
    let s = &earlier.snapshot;
    let input = format!("object:{}", earlier.input_digest);
    if let Some(read) = observed_record(current, reference) {
        if meta
            .as_object()
            .is_some_and(|fields| fields.iter().all(|(k, v)| read.get(k) == Some(v)))
            && read["snapshot"] == input
            && read["provider_receipt"] == format!("object:{}", earlier.receipt_digest)
            && read
                .get("character_use")
                .is_none_or(|v| *v == format!("character_use:{}@1", s.invocation))
            && read["body"] == earlier.response
        {
            return Ok("full_decision");
        }
        return Err(failure(
            "The supplied decision read differs from the accepted choice",
        ));
    }
    let card = &current.data["decision_continuity"]["previous_work_decision"];
    if card["experience"] == reference && s.work == current.work {
        let last: Option<(String, String, i64, i64)> = db.query_row(
            "SELECT id,response,created,updated FROM invocations WHERE actor=?1 AND work=?2 AND state='accepted' AND response IS NOT NULL
             AND rowid < (SELECT rowid FROM invocations WHERE id=?3 AND actor=?1 AND work=?2) ORDER BY rowid DESC LIMIT 1",
            params![current.actor, current.work, current.invocation], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional()?;
        if let Some((call, response, start, end)) = last.filter(|r| r.0 == s.invocation) {
            let prior: Value = store::object(db, &earlier.input_digest)?;
            let expected = context::choice_card(
                &call,
                &earlier.input_digest,
                &response,
                (start, end),
                &prior,
                &earlier.response,
            )?;
            if expected
                .as_object()
                .is_some_and(|fields| fields.iter().all(|(k, v)| card.get(k) == Some(v)))
                && card.get("work_choice") == expected.get("work_choice")
            {
                return Ok("previous_choice_card");
            }
        }
    }
    if s.work == current.work {
        if let Some(entry) = current.data["decision_continuity"]["recent_work_decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|d| d["decision"] == reference)
        {
            let mut stmt = db.prepare(
                "SELECT id FROM invocations WHERE actor=?1 AND work=?2 AND state='accepted' AND response IS NOT NULL
                 AND rowid < (SELECT rowid FROM invocations WHERE id=?3 AND actor=?1 AND work=?2) ORDER BY rowid DESC LIMIT 5",
            )?;
            let recent_ids: Vec<String> = stmt
                .query_map(
                    params![current.actor, current.work, current.invocation],
                    |r| r.get(0),
                )?
                .collect::<rusqlite::Result<_>>()?;
            if recent_ids.iter().any(|id| id == &s.invocation) {
                let tools: Vec<String> = earlier.response["operations"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|op| op["tool"].as_str().map(str::to_owned))
                    .collect();
                let note = earlier.response["next_context"]["working_note"]
                    .as_str()
                    .unwrap_or("");
                let preview_end = if note.len() <= 140 {
                    note.len()
                } else {
                    let mut e = 140;
                    while e > 0 && !note.is_char_boundary(e) {
                        e -= 1;
                    }
                    e
                };
                let expected = json!({
                    "decision": reference,
                    "status": earlier.response["work"]["status"],
                    "continuation": earlier.response["continuation"]["kind"],
                    "tools": tools,
                    "sent_reply": earlier.response["reply"].as_str().is_some_and(|t| !t.trim().is_empty()),
                    "note_preview": &note[..preview_end],
                });
                if entry == &expected {
                    return Ok("recent_work_decision_card");
                }
            }
        }
        let comm = &current.data["latest_user_communication"];
        if comm["decision"] == reference && comm["author"] == current.actor {
            if let Some(seq) = comm["event"].as_i64() {
                if seq <= current.observation_through.unwrap_or(current.cursor) {
                    let row: Option<(String, String, i64)> = db
                        .query_row(
                            "SELECT digest,kind,created FROM events WHERE seq=?1 AND work=?2 AND actor=?3 AND target='user' AND kind IN ('reply','message') AND invocation=?4",
                            params![seq, current.work, current.actor, s.invocation],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    if let Some((digest, kind, created)) = row {
                        let expected_fields = [
                            ("event", json!(seq)),
                            ("experience", json!(format!("experience:event-{seq}@1"))),
                            ("author", json!(current.actor)),
                            ("reference", json!(format!("object:{digest}"))),
                            ("kind", json!(kind)),
                            ("created", json!(created)),
                            ("record", store::object::<Value>(db, &digest)?),
                            ("decision", json!(reference)),
                        ];
                        if expected_fields
                            .iter()
                            .all(|(field, val)| comm.get(*field) == Some(val))
                        {
                            return Ok("latest_user_communication_card");
                        }
                    }
                }
            }
        }
    }
    if allow_retained {
        return Ok("retained_on_base_question");
    }
    Err(failure("A choice-only trial (outcome: null) requires the decision to be on your desk (in previous_work_decision, decision_continuity.recent_work_decisions, latest_user_communication.decision, retained on trial.base, or read in full via asset.read / next_context.references)"))
}

/// Recover the source owner's actual input, not the latest head or another
/// person's appraisal of what the situation meant. The active predecessor can
/// be newer than the historical source; label all three projections separately.
fn replay(
    db: &Connection,
    snapshot: &Snapshot,
    reference: &str,
    before: &ModelPackage,
    after: &ModelPackage,
    contract: &FeatureContract,
    choice_only: bool,
    include_position: bool,
    allow_retained: bool,
) -> Result<(Value, Vec<String>)> {
    if !allow_retained {
        observed_experience(db, snapshot, reference)?;
    }
    let meta = experience::metadata(db, Some(&snapshot.actor), reference)?;
    let call = meta["invocation"]
        .as_str()
        .filter(|_| meta["kind"] == "accepted_decision")
        .ok_or_else(|| {
            failure(format!(
                "Expected one of your own accepted decisions (experience:call-ID@1), received {reference}"
            ))
        })?;
    let earlier = provider_evidence::accepted(db, &snapshot.actor, call, false)?;
    let source = &earlier.snapshot;
    let digest = source
        .model
        .as_deref()
        .filter(|_| source.data["context_recovery"].is_null())
        .ok_or_else(|| failure("Choose a full ordinary decision with an active character"))?;
    let contextual = &source.data["last_contextual_evaluation"];
    let (basis, supplied) = if contextual["outputs"].is_object() {
        ("contextual", contextual)
    } else {
        ("baseline", &source.data["baseline_character"])
    };
    let usage = store::exact(db, &format!("character_use:{call}@1"))?;
    let (receipt, response): (String, String) = db.query_row(
        "SELECT receipt,response FROM invocations WHERE id=?1",
        [call],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if crate::neural::character::verified_supply(db, call, &receipt, &response)?.as_ref()
        != Some(&usage.body)
    {
        return Err(failure(
            "The source character use differs from the accepted input",
        ));
    }
    let recorded = crate::neural::character_paths::package(db, digest, &snapshot.actor)?;
    let appraisal: Appraisal = serde_json::from_value(supplied["appraisal"].clone())?;
    let known_axes: Vec<String> = appraisal
        .features
        .iter()
        .filter(|(_, f)| f.value.is_some())
        .map(|(k, _)| k.clone())
        .collect();
    let values = |model: &ModelPackage| {
        model
            .evaluate(contract, &appraisal)
            .map(|v| v.inclinations())
            .map_err(failure)
    };
    let historical = values(&recorded)?;
    if supplied["model"] != digest
        || supplied["contract"] != recorded.contract
        || json!(historical) != supplied["outputs"]
    {
        return Err(failure(
            "Cannot reproduce the inclinations from the recorded input",
        ));
    }
    let old = values(before)?;
    let proposed = values(after)?;
    let changed: Vec<_> = old
        .keys()
        .filter(|axis| old[*axis] != proposed[*axis])
        .collect();
    let mut report = json!({"decision":reference,"character_use":usage.reference.handle(),"work":source.work,
        "historical_package":digest,"original_basis":basis,"original_evaluation":supplied["reference"],
        "source_outputs":historical,"before":old,"after":proposed,"changed_outputs":changed});
    if include_position {
        report["decision_turn"] = source.data["decision_continuity"]["accepted_decisions"].clone();
        report["sent_reply_in_decision"] = json!(earlier.response["reply"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty()));
        report["had_prior_user_message"] =
            json!(source.data["latest_user_communication"].is_object());
        report["had_prior_commitment"] =
            json!(source.data["participation"]["commitment"].is_object());
    }
    if choice_only {
        if !store::written_by(db, &usage, call)? {
            return Err(failure(
                "The source character use was not written for that choice",
            ));
        }
        report["choice_observed_as"] = json!(choice_on_desk(
            db,
            snapshot,
            reference,
            &meta,
            &earlier,
            allow_retained
        )?);
    }
    Ok((report, known_axes))
}

/// Validate or cleanly expand hidden_units when adding contiguous 0-based nonlinear units.
fn resolve_hidden_units(
    before: &ModelPackage,
    contract: &FeatureContract,
    trial: &Trial,
) -> Result<Option<usize>> {
    let mut touched_hidden = BTreeSet::new();
    for edit in &trial.edits {
        let resolved = edit.resolve(contract).map_err(failure)?;
        match resolved.tensor {
            Tensor::Hidden | Tensor::HiddenBias => {
                touched_hidden.insert(resolved.row);
            }
            Tensor::Output => {
                touched_hidden.insert(resolved.column);
            }
            Tensor::Bias | Tensor::Direct => {}
        }
    }
    if let Some(requested) = trial.hidden_units {
        if requested < before.hidden_units {
            return Err(failure(format!(
                "hidden_units ({requested}) cannot shrink below current hidden_units ({})",
                before.hidden_units
            )));
        }
        if let Some(&max_idx) = touched_hidden.iter().next_back() {
            if max_idx >= requested {
                return Err(failure(format!(
                    "Edit references hidden_unit {max_idx}, which requires hidden_units >= {} (you set hidden_units: {requested}). Hidden unit indices are 0-based.",
                    max_idx + 1
                )));
            }
        }
        return Ok(Some(requested));
    }
    if let Some(&max_idx) = touched_hidden.iter().next_back() {
        if max_idx >= before.hidden_units {
            let contiguous =
                (before.hidden_units..=max_idx).all(|idx| touched_hidden.contains(&idx));
            if contiguous && max_idx - before.hidden_units < 8 {
                return Ok(Some(max_idx + 1));
            }
            let existing = if before.hidden_units == 0 {
                "no existing units yet".to_owned()
            } else {
                format!("existing indices are 0..{}", before.hidden_units)
            };
            return Err(failure(format!(
                "Edit references hidden_unit {max_idx}, but current hidden_units is {} (hidden unit indices are 0-based; {existing}). To add a new nonlinear unit, start at index {} and set hidden_units: {} (or explicitly set hidden_units: {} if you intend {} units).",
                before.hidden_units,
                before.hidden_units,
                before.hidden_units + 1,
                max_idx + 1,
                max_idx + 1
            )));
        }
    }
    Ok(None)
}

/// Reconstruct an authored candidate without writing any state. Both proposal
/// creation and subsequent authorization use this same calculation.
pub(in crate::neural) fn material(
    db: &Connection,
    snapshot: &Snapshot,
    before: &ModelPackage,
    trial: &Trial,
    _considered: &[String],
) -> Result<(ModelPackage, Value)> {
    if snapshot.development_version < 6
        || snapshot.model.is_none()
        || !snapshot.data["context_recovery"].is_null()
    {
        return Err(failure(
            "A personal trial requires a full-context ordinary decision with an active character model",
        ));
    }
    let blank: Vec<&str> = [
        ("question", &trial.question),
        ("reason", &trial.reason),
        ("prediction", &trial.prediction),
        ("preserve", &trial.preserve),
        ("alternative_explanation", &trial.alternative_explanation),
    ]
    .into_iter()
    .filter(|(_, s)| s.trim().is_empty())
    .map(|(name, _)| name)
    .collect();
    if !blank.is_empty() {
        return Err(failure(format!(
            "A personal trial requires nonblank {}",
            blank.join(", ")
        )));
    }
    let outcome = match &trial.outcome {
        TrialOutcome::Observed(event) => Some(event),
        TrialOutcome::NotCited(()) if snapshot.development_version >= 16 => None,
        TrialOutcome::NotCited(()) => {
            return Err(failure(
                "This trial input required an observed outcome event",
            ))
        }
    };
    let base_body = if let Some(base_ref) = &trial.base {
        let base_rec = store::exact(db, base_ref).map_err(|_| {
            failure(format!(
                "trial.base must be an exact development:id@rev handle of your own question (received {base_ref})"
            ))
        })?;
        if base_rec.reference.kind != "development"
            || base_rec.reference.handle() != *base_ref
            || base_rec.body["owner"] != snapshot.actor
        {
            return Err(failure(format!(
                "trial.base must be an exact revision of one of your own development questions (received {base_ref})"
            )));
        }
        if !observed_development_input(db, snapshot, base_ref, &base_rec.body)?
            && examination_source(snapshot, &base_rec).is_none()
        {
            return Err(failure(format!(
                "Read your current development question {base_ref} with asset.read before attaching a trial to it (or omit base to open a new question)"
            )));
        }
        Some(base_rec.body)
    } else {
        None
    };
    let retained = |r: &str| {
        base_body
            .as_ref()
            .is_some_and(|body| retained_evidence(body, r))
    };
    let evidence: Vec<_> = std::iter::once(&trial.decision)
        .chain(outcome)
        .cloned()
        .collect();
    if trial.edits.is_empty() {
        return Err(failure(
            "A personal trial requires at least one literal edit in edits (or choose no_change / defer)",
        ));
    }
    let contract = FeatureContract::standard();
    let current_digest = before.digest().map_err(failure)?;
    let expected_model = trial
        .expected_model
        .strip_prefix("object:")
        .unwrap_or(&trial.expected_model);
    if expected_model != current_digest.as_str() {
        return Err(failure(format!(
            "trial.expected_model must match your exact identity.active_model digest ({current_digest})"
        )));
    }
    let hidden_units = resolve_hidden_units(before, &contract, trial)?;
    let after = before
        .patch(
            &contract,
            &ParameterPatch {
                expected_model: expected_model.to_owned(),
                hidden_units,
                edits: trial.edits.clone(),
                reason: trial.reason.clone(),
                evidence,
            },
        )
        .map_err(failure)?;
    if before.numerical_digest(&contract).map_err(failure)?
        == after.numerical_digest(&contract).map_err(failure)?
    {
        return Err(failure("This trial changes no numerical parameter; keep the current model or propose a literal difference"));
    }
    let (mut trigger, trigger_known_axes) = replay(
        db,
        snapshot,
        &trial.decision,
        before,
        &after,
        &contract,
        outcome.is_none(),
        true,
        retained(&trial.decision),
    )?;
    let effective_changed = if let Some(reapp) = &trial.probe_appraisal {
        let mut reapp = reapp.clone();
        reapp.reconsideration = None;
        operations::check_appraisal(db, &reapp)?;
        let reapp_before = before
            .evaluate(&contract, &reapp)
            .map(|v| v.inclinations())
            .map_err(failure)?;
        let reapp_after = after
            .evaluate(&contract, &reapp)
            .map(|v| v.inclinations())
            .map_err(failure)?;
        let reapp_changed: Vec<String> = reapp_before
            .keys()
            .filter(|axis| reapp_before[*axis] != reapp_after[*axis])
            .cloned()
            .collect();
        trigger["reappraisal_before"] = json!(reapp_before);
        trigger["reappraisal_after"] = json!(reapp_after);
        trigger["reappraisal_changed_outputs"] = json!(reapp_changed);
        reapp_changed
    } else {
        trigger["changed_outputs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    };
    // An invalid claimed outcome must fail. Never fall back to choice-only.
    let consequence = outcome
        .map(|r| consequence_for_trial(db, snapshot, &trial.decision, r, retained(r)))
        .transpose()?;
    let protection = if let Some(guard) = &trial.protect {
        let case = if guard.decision == trial.decision {
            trigger.clone()
        } else {
            replay(
                db,
                snapshot,
                &guard.decision,
                before,
                &after,
                &contract,
                false,
                false,
                retained(&guard.decision),
            )?
            .0
        };
        let mut seen = BTreeSet::new();
        if guard.inclinations.is_empty() {
            return Err(failure(
                "Name the inclinations you want to protect, or omit protect",
            ));
        }
        for axis in &guard.inclinations {
            if !seen.insert(axis) {
                return Err(failure(format!(
                    "Duplicate output axis '{axis}' in protect.inclinations"
                )));
            }
            let (Some(before_val), Some(after_val)) = (
                case["before"][axis].as_f64(),
                case["after"][axis].as_f64(),
            ) else {
                return Err(failure(format!(
                    "Unknown output axis '{axis}' in protect.inclinations (use exact output axis IDs from feature_contract.outputs)"
                )));
            };
            if before_val != after_val {
                return Err(failure(format!(
                    "Your literal edits change your protected {axis} on {} ({before_val:.4} -> {after_val:.4}). Adjust your edits so {axis} stays unchanged there, or revise/omit protect. No trial was retained.",
                    guard.decision
                )));
            }
        }
        Some(json!({"inclinations":guard.inclinations,"checked_case":case}))
    } else {
        None
    };
    let mut extra_cases = Vec::new();
    let mut seen_extra = BTreeSet::new();
    seen_extra.insert(trial.decision.as_str());
    if let Some(guard) = &trial.protect {
        seen_extra.insert(guard.decision.as_str());
    }
    for decision in &trial.extra_decisions {
        if !seen_extra.insert(decision.as_str()) {
            continue;
        }
        let (case, _) = replay(
            db,
            snapshot,
            decision,
            before,
            &after,
            &contract,
            false,
            false,
            retained(decision),
        )?;
        extra_cases.push(case);
    }
    let protect_distinct_changed = trial
        .protect
        .as_ref()
        .is_some_and(|guard| guard.decision != trial.decision)
        && protection.as_ref().is_some_and(|p| {
            p["checked_case"]["changed_outputs"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        });
    let extra_changed = extra_cases.iter().any(|c| {
        c["changed_outputs"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    });
    let mut auto_contextual_probe: Option<Value> = None;
    if trial.assess
        && effective_changed.is_empty()
        && !protect_distinct_changed
        && !extra_changed
        && trial.probe_appraisal.is_none()
        && trigger["original_basis"] == "baseline"
        && trial.extra_decisions.is_empty()
    {
        if let Some(active_model) = snapshot.model.as_deref() {
            let mut stmt = db.prepare(
                "SELECT i.id FROM invocations i JOIN objects s ON i.snapshot=s.digest
                 WHERE i.actor=?1 AND i.work=?2 AND i.state='accepted' AND i.response IS NOT NULL
                   AND i.rowid < (SELECT rowid FROM invocations WHERE id=?3 AND actor=?1 AND work=?2)
                   AND json_extract(CAST(s.bytes AS TEXT),'$.model')=?4
                   AND json_type(CAST(s.bytes AS TEXT),'$.data.last_contextual_evaluation.outputs')='object'
                 ORDER BY i.rowid DESC LIMIT 12",
            )?;
            let candidates: Vec<String> = stmt
                .query_map(
                    params![
                        snapshot.actor,
                        snapshot.work,
                        snapshot.invocation,
                        active_model
                    ],
                    |r| r.get(0),
                )?
                .collect::<rusqlite::Result<_>>()?;
            for call_id in candidates {
                let decision_ref = format!("experience:{call_id}@1");
                if seen_extra.contains(decision_ref.as_str()) {
                    continue;
                }
                if provider_evidence::accepted(db, &snapshot.actor, &call_id, true).is_err() {
                    continue;
                }
                if let Ok((case, _)) = replay(
                    db,
                    snapshot,
                    &decision_ref,
                    before,
                    &after,
                    &contract,
                    false,
                    false,
                    true,
                ) {
                    if case["changed_outputs"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
                    {
                        auto_contextual_probe = Some(case);
                        break;
                    }
                }
            }
        }
    }
    if trial.assess
        && effective_changed.is_empty()
        && !protect_distinct_changed
        && !extra_changed
        && auto_contextual_probe.is_none()
    {
        let guidance = if trial.probe_appraisal.is_some() {
            format!(
                "Your literal edits change no numerical inclination on {} even under your probe_appraisal (and no other auto-assessed probe changed). Check that the edited input axes are nonzero in probe_appraisal, and that any edited hidden unit has positive pre-activation (Uv + c > 0) and a nonzero output<-hidden_unit weight.",
                trial.decision
            )
        } else if trigger["original_basis"] == "baseline" {
            format!(
                "Your literal edits change no numerical inclination on {} because that decision used the all-unknown baseline appraisal (so conditional input and hidden weights contribute 0). Pass a grounded probe_appraisal citing sources supplied to {} (such as work.reference or an event observed then) that scores the edited input axes, add a contextual decision in extra_decisions, or set assess: false.",
                trial.decision, trial.decision
            )
        } else {
            let known_desc = if trigger_known_axes.is_empty() {
                "none".to_owned()
            } else {
                trigger_known_axes.join(", ")
            };
            format!(
                "Your literal edits change no numerical inclination on {} under its recorded contextual appraisal (known axes then: {known_desc}). Either the edited input axes were unknown/zero there, or an edited hidden unit's ReLU stayed <= 0. Pass a grounded probe_appraisal citing sources supplied to {} that activates the edited weights, include a contextual decision in extra_decisions, adjust hidden_bias/weights, or set assess: false.",
                trial.decision, trial.decision
            )
        };
        return Err(failure(guidance));
    }
    let mut probes = json!({"trigger":trigger,"outcome":outcome,"preserve":trial.preserve,"protection":protection,
        "scope":"Forward arithmetic on recorded inputs, not a behavioral assessment or proof of improvement."});
    if !extra_cases.is_empty() {
        probes["extra_decisions"] = json!(extra_cases);
    }
    if let Some(case) = auto_contextual_probe {
        probes["auto_contextual_probe"] = case;
    }
    if let Some((relation, boundary)) = consequence {
        probes["relation"] = json!(relation);
        probes["decision_effects"] = json!(boundary);
    } else {
        probes["relation"] = json!("own_choice_only");
    }
    Ok((after, probes))
}

fn create(
    db: &Connection,
    snapshot: &Snapshot,
    persona: &Persona,
    trial: &Trial,
    considered: &[String],
) -> Result<Value> {
    let (after, probes) = material(
        db,
        snapshot,
        &context::model(db, persona)?,
        trial,
        considered,
    )?;
    let preserved_revisit = trial
        .base
        .as_deref()
        .and_then(|base_ref| store::exact(db, base_ref).ok())
        .and_then(|rec| {
            serde_json::from_value::<Revisit>(rec.body["interpretation"]["revisit"].clone()).ok()
        })
        .filter(|r| super::revisit_condition(db, &snapshot.actor, r).is_ok());
    let question = super::update(
        db,
        snapshot,
        Update {
            base: trial.base.clone(),
            question: trial.question.clone(),
            interpretation: trial.reason.clone(),
            evidence: after.evidence.clone(),
            contrary_evidence: vec![],
            prediction: trial.prediction.clone(),
            alternatives: trial.alternative_explanation.clone(),
            disposition: super::Disposition::Investigating,
            revisit: preserved_revisit,
            follow_up: None,
            candidate_review: None,
            question_observation: None,
        },
    )?;
    let reference = question["reference"]
        .as_str()
        .ok_or_else(|| failure("Missing retained trial question"))?
        .to_owned();
    let mut result = operations::candidate(
        db,
        &snapshot.actor,
        &snapshot.invocation,
        after,
        probes,
        Some(&reference),
    )?;
    result["development"] = json!(reference);
    result["development_record"] = question;
    Ok(result)
}

pub(crate) fn propose(
    db: &Connection,
    snapshot: &Snapshot,
    persona: &Persona,
    choice: &Disposition,
    considered: &[String],
) -> Result<(String, Option<crate::neural::tools::AssessModel>)> {
    let Disposition::Trial(trial) = choice;
    let result = create(db, snapshot, persona, trial, considered)?;
    let candidate = result["candidate"]
        .as_str()
        .ok_or_else(|| failure("Missing proposed trial candidate reference"))?
        .to_owned();
    let digest = store::put(db, &result)?;
    store::event(
        db,
        &snapshot.work,
        &snapshot.actor,
        &snapshot.actor,
        "personal_trial_proposed",
        &json!({"candidate":&candidate,"development":result["development"],"result":format!("object:{digest}"),"auto_assess":trial.assess}),
        Some(&snapshot.invocation),
    )?;
    let auto_probe = result["probes"]["auto_contextual_probe"]["decision"].as_str();
    let assess = (snapshot.development_version >= 19 && trial.assess)
        .then(|| auto_assess_input(&candidate, trial, auto_probe));
    Ok((candidate, assess))
}
