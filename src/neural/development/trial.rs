//! A persona may propose a literal edit based on its own observed choice, with
//! or without a separately observed outcome. Nothing picks a trait, fits a weight, activates a
//! model, runs an assessment or compares the persona with another owner.
use super::{consequence, observed_experience, observed_record, Update};
use crate::neural::{
    context::{self, Snapshot},
    experience, failure, operations,
    protocol::Persona,
    provider_evidence, store, Result,
};
use crate::persona_model::{Appraisal, Edit, FeatureContract, ModelPackage, ParameterPatch};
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
    /// Your own earlier ordinary decision, supplied on the previous-choice card or read in full.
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
    /// Your own accepted experience:call-ID@1, not another person's interpretation.
    pub decision: String,
    /// An observed experience:event-N@1: a direct result, linked response, later tool
    /// observation or incoming event in that activity. Or explicitly null to investigate
    /// your full read or immediately previous card of the choice itself, without citing
    /// a consequence. What you sent is not feedback received.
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
    /// Optional new hidden-unit count (>= current) when adding nonlinear interaction units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_units: Option<usize>,
    pub edits: Vec<Edit>,
    /// Optional numerical guard on a case you choose; not a population norm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protect: Option<Protection>,
    /// Automatically queue a matched active-vs-candidate behavioral comparison (persona.assess)
    /// on the triggering decision (and any distinct protect decision). Defaults to true.
    #[serde(default = "default_assess")]
    pub assess: bool,
    /// Optional grounded retrospective appraisal for the auto-queued comparison on trial.decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_appraisal: Option<Appraisal>,
    /// Optional exact current development:id@rev to attach this trial to an existing open question instead of opening a duplicate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Optional additional owned experience:call-ID@1 handles to include as replay probes when auto-assessing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_decisions: Vec<String>,
}

/// Deterministic matched assessment request derived from a trial with assess=true.
pub(in crate::neural) fn auto_assess_input(
    candidate: &str,
    trial: &Trial,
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
    Err(failure("A trial on your choice alone needs your immediately previous choice card or the full read of your own earlier decision"))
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
) -> Result<Value> {
    observed_experience(db, snapshot, reference)?;
    let meta = experience::metadata(db, Some(&snapshot.actor), reference)?;
    let call = meta["invocation"]
        .as_str()
        .filter(|_| meta["kind"] == "accepted_decision")
        .ok_or_else(|| failure("Choose an observed ordinary decision of your own"))?;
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
        report["choice_observed_as"] =
            json!(choice_on_desk(db, snapshot, reference, &meta, &earlier)?);
    }
    Ok(report)
}

/// Reconstruct an authored candidate without writing any state. Both proposal
/// creation and subsequent authorization use this same calculation.
pub(in crate::neural) fn material(
    db: &Connection,
    snapshot: &Snapshot,
    before: &ModelPackage,
    trial: &Trial,
    considered: &[String],
) -> Result<(ModelPackage, Value)> {
    if snapshot.development_version < 6
        || snapshot.model.is_none()
        || !snapshot.data["context_recovery"].is_null()
        || [
            &trial.question,
            &trial.reason,
            &trial.prediction,
            &trial.preserve,
            &trial.alternative_explanation,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
    {
        return Err(failure("A personal trial needs ordinary evidence, a question, interpretation, prediction, a strength to preserve and another possible explanation"));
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
    let evidence: Vec<_> = std::iter::once(&trial.decision)
        .chain(outcome)
        .cloned()
        .collect();
    if !evidence.iter().all(|r| considered.contains(r)) {
        return Err(failure(
            "Include the trial's choice and any cited outcome in considered_experience",
        ));
    }
    let contract = FeatureContract::standard();
    let after = before
        .patch(
            &contract,
            &ParameterPatch {
                expected_model: trial.expected_model.clone(),
                hidden_units: trial.hidden_units,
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
    let mut trigger = replay(
        db,
        snapshot,
        &trial.decision,
        before,
        &after,
        &contract,
        outcome.is_none(),
        true,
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
    if trial.assess && effective_changed.is_empty() {
        return Err(failure(
            "Your literal edits change no numerical inclination on trial.decision under its effective appraisal, so a matched active-vs-candidate comparison would test identical inclinations. Pick a decision whose appraisal exercises the edited inputs, or pass a grounded probe_appraisal that exercises them.",
        ));
    }
    // An invalid claimed outcome must fail. Never fall back to choice-only.
    let consequence = outcome
        .map(|r| consequence(db, snapshot, &trial.decision, r))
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
            )?
        };
        let mut seen = BTreeSet::new();
        if guard.inclinations.is_empty() {
            return Err(failure(
                "Name the inclinations you want to protect, or omit protect",
            ));
        }
        for axis in &guard.inclinations {
            if !seen.insert(axis) || !case["before"][axis].is_number() {
                return Err(failure("Protect distinct existing output axes"));
            }
            if case["before"][axis] != case["after"][axis] {
                return Err(failure(format!(
                    "Your literal edits change your protected {axis} on {}. No trial was retained.",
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
    for decision in &trial.extra_decisions {
        if !seen_extra.insert(decision.as_str()) {
            continue;
        }
        let case = replay(
            db,
            snapshot,
            decision,
            before,
            &after,
            &contract,
            false,
            false,
        )?;
        extra_cases.push(case);
    }
    let mut probes = json!({"trigger":trigger,"outcome":outcome,"preserve":trial.preserve,"protection":protection,
        "scope":"Forward arithmetic on recorded inputs, not a behavioral assessment or proof of improvement."});
    if !extra_cases.is_empty() {
        probes["extra_decisions"] = json!(extra_cases);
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
            revisit: None,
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
    let assess = (snapshot.development_version >= 19 && trial.assess)
        .then(|| auto_assess_input(&candidate, trial));
    Ok((candidate, assess))
}
