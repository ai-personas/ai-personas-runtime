//! A persona's development questions outlive their originating task. Updates
//! preserve the prior version and keep observed experience apart from interpretation.
use super::{
    context::Snapshot,
    experience, failure, id,
    protocol::{DecisionV4, Maintenance, PersonalMaintenance},
    store, Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) mod deliberation;
mod observation;
pub mod practice;
pub(super) mod tested;
pub mod trial;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Application {
    /// Exact owned development revision.
    pub question: String,
    /// An observable choice or consequence to look for on this occasion.
    pub watch_for: String,
    /// Optional: try the question in this actual reply or named operation. Only its returns will count as direct results.
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub action: Option<practice::Action>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    Consistent,
    Contrary,
    Inconclusive,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuestionObservation {
    /// Exact question_use revision for the ordinary choice that examined this question.
    pub application: String,
    /// Exact received event or tool result that you observed for this application.
    pub outcome: String,
    pub finding: Finding,
    /// What this occasion shows and the limits of that inference.
    pub interpretation: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Close {
    /// Exact current FULL development record you have read.
    pub base: String,
    /// Why you choose to stop pursuing this question. Uncertainty is a valid outcome.
    pub reason: String,
    /// Optional exact experiences you actually observed for this choice.
    #[serde(default)]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Investigating,
    AwaitingEvidence,
    Assessed,
    Rejected,
    NoChange,
    /// A consistent, contrary or inconclusive return on one named practice, not a claim about weights.
    PracticeObserved,
    Supported,
    NoEffect,
    Regressed,
    Uncertain,
    Closed,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Revisit {
    /// The situation, observation or recurrence that makes another look worthwhile.
    pub condition: String,
    #[serde(default)]
    pub at_unix: Option<i64>,
    /// Optional exact event kind to surface when it next arrives in the named work.
    #[serde(default)]
    pub event_kind: Option<String>,
    /// Optional bare activity ID you participate in (e.g. work-..., not a work:...@rev handle).
    #[serde(default)]
    pub work: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Update {
    /// Exact current development revision to revise, or null/omitted to open a question.
    #[serde(default)]
    pub base: Option<String>,
    pub question: String,
    pub interpretation: String,
    /// Exact experience:event-N@1 or experience:call-ID@1 observations. Put candidate/assessment handles in candidate_review and character-use receipts in follow_up.character_use.
    pub evidence: Vec<String>,
    #[serde(default)]
    pub contrary_evidence: Vec<String>,
    /// Expected change in behavior, including scope and possible adverse effects.
    pub prediction: String,
    /// Alternatives such as new knowledge, a different tool or transient affect.
    pub alternatives: String,
    /// practice_observed records a question_observation on a named action. With no adoption, supported plus a consistent observation alone supports only that practice. For an inactive candidate comparison, use assessed, rejected, or no_effect with candidate_review. A judgment about an adopted character (supported/regressed/no_effect) needs follow_up.
    pub disposition: Disposition,
    #[serde(default)]
    pub revisit: Option<Revisit>,
    /// A scoped judgment after a real decision using the adopted character.
    #[serde(default)]
    pub follow_up: Option<FollowUp>,
    /// Your judgment about an inactive candidate and its observed comparison.
    #[serde(default)]
    pub candidate_review: Option<CandidateReview>,
    /// Interpret an ordinary application under the character actually supplied,
    /// including a decision made before any candidate existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_observation: Option<QuestionObservation>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateReview {
    pub candidate: String,
    #[serde(default)]
    pub assessment: Option<String>,
    pub reason: String,
    pub scope: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FollowUp {
    /// Exact character_use revision for a subsequent accepted decision.
    pub character_use: String,
    /// The later observed event, including a peer response or human feedback.
    pub outcome: String,
    pub observed_behavior: String,
    pub scope: String,
    /// What happened to earlier strengths or opportunities to exercise them.
    pub retained_strengths: String,
}

/// A cue with a reference, forecast, or proposed set of reads is not the record.
pub(in crate::neural) fn observed_record<'a>(snapshot: &'a Snapshot, reference: &str) -> Option<&'a Value> {
    if !snapshot.data["context_recovery"].is_null() { return None; }
    let selected = snapshot.data["selected_resources"].as_array().into_iter().flatten();
    let returned = snapshot.data["new_events"].as_array().into_iter().flatten().filter_map(|e| {
        if e["kind"] == "tool_result" && matches!(e["body"]["tool"].as_str(),
            Some("asset.read" | "persona.read" | "development.update" | "development.close")) {
            Some(&e["supplied_result"])
        } else if e["kind"] == "personal_trial_proposed"
            && e["actor"] == snapshot.actor
            && e["target"] == snapshot.actor
            && e["body"]["development"] == reference
            && e["supplied_result"]["development"] == reference
        {
            Some(&e["supplied_result"]["development_record"])
        } else {
            None
        }
    });
    selected.chain(returned).chain(practice::receipt(snapshot, reference))
        .find(|b| b["reference"] == reference && b["record"].is_object())
        .map(|b| &b["record"])
}

pub(super) fn observed(snapshot: &Snapshot, reference: &str) -> bool {
    observed_record(snapshot, reference).is_some()
        || experience_basis(snapshot, reference).is_some()
        || (snapshot.data["context_recovery"].is_null()
            && snapshot.data["new_events"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|e| e["experience"] == reference))
}

/// Verify that an exact immutable development revision reached the owner in this
/// input or in an earlier accepted decision under the same active model and epoch.
pub(super) fn observed_development_input(
    db: &Connection,
    current: &Snapshot,
    reference: &str,
    expected_body: &Value,
) -> Result<bool> {
    if observed_record(current, reference) == Some(expected_body) {
        return Ok(true);
    }
    if !current.data["context_recovery"].is_null() {
        return Ok(false);
    }
    let mut statement = db.prepare(
        "SELECT i.id,i.snapshot,i.receipt FROM invocations i JOIN objects o ON o.digest=i.snapshot
         WHERE i.actor=?1 AND i.state='accepted' AND i.receipt IS NOT NULL
           AND i.rowid < (SELECT rowid FROM invocations WHERE id=?2)
           AND instr(CAST(o.bytes AS TEXT),?3)>0
         ORDER BY i.rowid DESC",
    )?;
    let mut rows = statement.query(params![current.actor, current.invocation, reference])?;
    while let Some(row) = rows.next()? {
        let call: String = row.get(0)?;
        let source: String = row.get(1)?;
        let stored: Snapshot = store::object(db, &source)?;
        if stored.actor == current.actor
            && stored.epoch == current.epoch
            && stored.model == current.model
            && super::character::saw_record(&stored, reference, "development")
            && observed_record(&stored, reference) == Some(expected_body)
        {
            let receipt: String = row.get(2)?;
            let attempt: Value = store::object(db, &receipt)?;
            if attempt["response_completed"] != true || attempt["audit"]["invocation_id"] != call {
                continue;
            }
            let prompt = super::context::prompt(db, &stored)?;
            if attempt["audit"]["prompt_sha256"] != crate::store::sha256_bytes(prompt.as_bytes()) {
                continue;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn retained_evidence(body: &Value, reference: &str) -> bool {
    ["evidence", "contrary_evidence"].iter().any(|field| {
        body["interpretation"][*field]
            .as_array()
            .is_some_and(|refs| refs.iter().any(|r| r == reference))
    }) || body["retained_contrary_evidence"]
        .as_array()
        .is_some_and(|refs| refs.iter().any(|r| r == reference))
        || body["origin_experiences"]
            .as_array()
            .is_some_and(|refs| refs.iter().any(|r| r == reference))
        || body["deferral"]["considered_experience"]
            .as_array()
            .is_some_and(|refs| refs.iter().any(|r| r == reference))
}

fn revisit_condition(db: &Connection, actor: &str, revisit: &Revisit) -> Result<()> {
    if revisit.condition.trim().is_empty()
        || revisit
            .event_kind
            .as_ref()
            .is_some_and(|s| s.trim().is_empty() || s.trim() != s.as_str())
    {
        return Err(failure(
            "Provide a concrete nonblank revisit condition (and an exact nonblank event_kind if set)",
        ));
    }
    if let Some(work) = &revisit.work {
        store::required(db, "participation", &format!("{work}/{actor}")).map_err(|_| {
            failure(format!(
                "revisit.work must be a bare activity ID you participate in (e.g. work-..., without work: prefix or @revision), or null; received {work}"
            ))
        })?;
    }
    Ok(())
}

/// Which observation, if any, accompanied this address in this input? This
/// describes supply, not authority to read the reference or truth of a claim.
/// A previous judgment supplies that choice, not all the sources it cited.
pub(in crate::neural) fn experience_basis(snapshot: &Snapshot, reference: &str) -> Option<&'static str> {
    if !reference.starts_with("experience:") || !snapshot.data["context_recovery"].is_null() { return None; }
    let previous = &snapshot.data["decision_continuity"]["previous_work_decision"];
    if snapshot.development_version >= 6 && snapshot.model.is_some() && previous["experience"] == reference
        && previous["invocation"].as_str().is_some_and(|id| reference == format!("experience:{id}@1")) {
        Some("previous_choice")
    } else if observed_record(snapshot, reference).is_some() { Some("record") }
    else if snapshot.data["new_events"].as_array().into_iter().flatten().any(|e| e["experience"] == reference) { Some("incoming_event") }
    else if super::context::reconsideration::operator_observation(snapshot, reference).is_some() { Some("reconsidered_message") }
    else if experience::recall::supplied(snapshot, reference) { Some("recalled_pair") }
    else if experience::action::observed(snapshot, reference) { Some("action_with_return") }
    else if deliberation::observed(snapshot, reference).is_some() || deliberation::choice_observed(snapshot, reference) { Some("before_action") }
    else if snapshot.development_version >= 6
        && snapshot.model.is_some()
        && !reference.starts_with("experience:event-")
        && (snapshot.data["decision_continuity"]["recent_work_decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|d| d["decision"] == reference && d["status"].is_string() && d["continuation"].is_string())
            || (snapshot.data["latest_user_communication"]["decision"] == reference
                && snapshot.data["latest_user_communication"]["author"] == snapshot.actor
                && snapshot.data["latest_user_communication"]["record"].is_object()))
    {
        Some("previous_choice")
    }
    else { None }
}

pub(super) fn distinguish_prior_citations(snapshot: &mut Snapshot) {
    if snapshot.model.is_none() || !snapshot.data["context_recovery"].is_null() { return; }
    let previous = &snapshot.data["decision_continuity"]["previous_work_decision"];
    let mut seen = std::collections::BTreeSet::new();
    let addresses: Vec<_> = previous["judgment"]["evidence"].as_array().into_iter().flatten()
        .filter_map(Value::as_str)
        .filter(|r| r.starts_with("experience:") && seen.insert(*r) && experience_basis(snapshot, r).is_none())
        .collect();
    if !addresses.is_empty() {
        let addresses = json!(addresses);
        snapshot.data["decision_continuity"]["previous_work_decision"]["addresses_without_observation"] = addresses;
    }
}

pub(super) fn observed_experience(db: &Connection, snapshot: &Snapshot, reference: &str) -> Result<()> {
    if !reference.starts_with("experience:") {
        if reference.starts_with("candidate:") || reference.starts_with("assessment:") {
            return Err(failure(format!(
                "Expected an experience:event-N@1 or experience:call-ID@1 observation, received {reference}. Put candidate and assessment handles in candidate_review, and cite the observed assessment tool_result event (experience:event-N@1) or retained question evidence in evidence."
            )));
        }
        return Err(failure(format!(
            "Expected an experience:event-N@1 or experience:call-ID@1 observation, received {reference}. Cite candidate/assessment handles in candidate_review and character-use receipts in follow_up.character_use."
        )));
    }
    experience::metadata(db, Some(&snapshot.actor), reference)?;
    if experience_basis(snapshot, reference).is_none() {
        return Err(failure(format!(
            "Read the exact experience {reference} before interpreting it. To compare several records, select them together in next_context.references so their bodies reach the same decision."
        )));
    }
    Ok(())
}

/// How the exact question reached this decision. A reminder or cue is not a full read.
pub(in crate::neural) fn examination_source(
    snapshot: &Snapshot,
    question: &store::Record,
) -> Option<&'static str> {
    let handle = question.reference.handle();
    let agenda = &snapshot.data["development"];
    let listed = |field: &str| agenda[field].as_array().into_iter().flatten().any(|r| r["reference"] == handle);
    if observed_record(snapshot, &handle) == Some(&question.body) {
        Some("full_record")
    } else if listed("personal_reminders") || agenda["recent_personal_reminder"]["reference"] == handle {
        Some("personal_reminder")
    } else if listed("revisit_cues") {
        Some("revisit_cue")
    } else if agenda["later_feedback"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|r| r["question"] == handle)
    {
        Some("later_feedback")
    } else {
        None
    }
}

pub(super) fn record_applications(
    db: &Connection,
    snapshot: &Snapshot,
    decision: &DecisionV4,
) -> Result<()> {
    let choices=&decision.examining;
    if choices.is_empty() {
        return Ok(());
    }
    if snapshot.development_version < 5
        || snapshot.model.is_none()
        || !snapshot.data["context_recovery"].is_null()
    {
        return Err(failure(
            "Examining a question requires ordinary work with a supplied character",
        ));
    }
    let usage = store::required(db, "character_use", &snapshot.invocation)?;
    let mut seen = BTreeSet::new();
    for choice in choices {
        let question = owned(db, &snapshot.actor, &choice.question)?;
        if choice.watch_for.trim().is_empty() || !seen.insert(question.reference.id.clone()) {
            return Err(failure(
                "Name each question once and describe what this decision lets you observe",
            ));
        }
        if matches!(question.body["interpretation"]["disposition"].as_str(), Some("closed" | "no_change")) {
            return Err(failure(
                "Reopen this question before applying it to another choice",
            ));
        }
        let source = examination_source(snapshot, &question).ok_or_else(|| failure(
            "Use the exact question from a supplied reminder or cue, or read its full record",
        ))?;
        let endpoint=if let Some(action)=&choice.action {
            if snapshot.development_version<9 {return Err(failure("A named practice requires the behavioral-scope interface"));}
            practice::verify_character(db,snapshot)?;
            Some(action.endpoint(decision)?)
        }else{None};
        let key = format!("{}/{}", question.reference.id, snapshot.invocation);
        store::write(
            db,
            "question_use",
            &key,
            0,
            &json!({"owner":snapshot.actor,"work":snapshot.work,"decision":snapshot.invocation,
            "question":choice.question,"question_id":question.reference.id,"watch_for":choice.watch_for,"question_input":source,"action":endpoint,
            "character_use":usage.reference.handle(),"model":usage.body["package"],"epoch":usage.body["epoch"],
            "input":usage.body["snapshot"],"provider_receipt":usage.body["provider_receipt"]}),
            Some(&snapshot.invocation),
        )?;
    }
    Ok(())
}

pub(super) fn consider(db: &Connection, snapshot: &Snapshot, decision: &DecisionV4) -> Result<()> {
    if snapshot.development_version < 2 || snapshot.model.is_none() {
        return Ok(());
    }
    let evidence=decision.considered_experience.as_ref().ok_or_else(||failure(
        "Supply considered_experience with the exact experiences you considered, or an explicit empty list"))?;
    let base_ref = match &decision.persona_maintenance {
        PersonalMaintenance::Trial(disp) => {
            let trial::Disposition::Trial(t) = disp.as_ref();
            t.base.as_deref()
        }
        PersonalMaintenance::Ordinary(Maintenance::Defer { question, base, .. }) => base
            .as_deref()
            .or_else(|| question.as_deref().filter(|q| q.starts_with("development:"))),
        _ => None,
    };
    let base_record = base_ref
        .and_then(|reference| store::exact(db, reference).ok())
        .filter(|rec| rec.reference.kind == "development" && rec.body["owner"] == snapshot.actor);
    for r in evidence {
        if let Err(err) = observed_experience(db, snapshot, r) {
            if base_record
                .as_ref()
                .is_some_and(|rec| retained_evidence(&rec.body, r))
            {
                continue;
            }
            return Err(err);
        }
    }
    let PersonalMaintenance::Ordinary(Maintenance::Defer {
        reason,
        revisit,
        question,
        base,
    }) = &decision.persona_maintenance
    else {
        return Ok(());
    };
    let legacy_reference = question
        .as_deref()
        .filter(|q| q.starts_with("development:"));
    let base_reference = base.as_deref().or(legacy_reference);
    let (key, revision, mut body) = match base_reference {
        Some(reference) => {
            let current = owned(db, &snapshot.actor, reference)?;
            if !observed_development_input(db, snapshot, reference, &current.body)?
                && examination_source(snapshot, &current).is_none()
            {
                return Err(failure(format!("The question already persists. Choose no_change to leave it pending, or read {reference} with asset.read before revising its deferral.")));
            }
            (
                current.reference.id,
                current.reference.revision,
                current.body,
            )
        }
        None => (
            id("question")?,
            0,
            json!({"owner":snapshot.actor,"origin_work":snapshot.work,
            "origin_decision":snapshot.invocation,"origin_experiences":evidence,"adoptions":[],
            "interpretation":{"question":question.as_deref().filter(|q|!q.trim().is_empty()).unwrap_or(reason),"evidence":evidence}}),
        ),
    };
    let revisit = if let Some(revisit) = revisit {
        revisit_condition(db, &snapshot.actor, revisit)?;
        revisit.clone()
    } else if base_reference.is_some() {
        let existing: Option<Revisit> =
            serde_json::from_value(body["interpretation"]["revisit"].clone()).ok();
        match existing {
            Some(existing) if revisit_condition(db, &snapshot.actor, &existing).is_ok() => existing,
            _ => {
                return Err(failure(
                    "A character deferral needs revisit: {condition: \"...\"} describing when to reconsider (or choose no_change if no open question needs tracking)",
                ));
            }
        }
    } else {
        return Err(failure(
            "A character deferral needs revisit: {condition: \"...\"} describing when to reconsider (or choose no_change if no open question needs tracking)",
        ));
    };
    if let Some(fields) = body.as_object_mut() { fields.remove("closure"); fields.remove("disposition_subject"); }
    if base_reference.is_some() {
        if let Some(text) = question
            .as_deref()
            .filter(|q| !q.trim().is_empty() && !q.starts_with("development:"))
        {
            body["interpretation"]["question"] = json!(text);
        }
    }
    body["interpretation"]["disposition"] = json!("awaiting_evidence");
    body["interpretation"]["revisit"] = serde_json::to_value(&revisit)?;
    let prior_deferred: Vec<Value> = body["deferral"]["considered_experience"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !prior_deferred.is_empty() {
        if !body["origin_experiences"].is_array() {
            body["origin_experiences"] = json!([]);
        }
        if let Some(origins) = body["origin_experiences"].as_array_mut() {
            for exp in prior_deferred {
                if !origins.contains(&exp) {
                    origins.push(exp);
                }
            }
        }
    }
    body["deferral"] =
        json!({"decision":snapshot.invocation,"reason":reason,"considered_experience":evidence});
    body["revisit_after_event"] = json!(snapshot.observation_through.unwrap_or(snapshot.cursor));
    store::write(
        db,
        "development",
        &key,
        revision,
        &body,
        Some(&snapshot.invocation),
    )?;
    Ok(())
}

pub(super) fn close(db: &Connection, snapshot: &Snapshot, choice: Close) -> Result<Value> {
    let current = owned(db, &snapshot.actor, &choice.base)?;
    if choice.reason.trim().is_empty() {
        return Err(failure("Give your reason for closing this development question"));
    }
    if !observed_development_input(db, snapshot, &choice.base, &current.body)? {
        return Err(failure(format!(
            "Read the current question {} with asset.read before closing it",
            choice.base
        )));
    }
    if current.body["interpretation"]["disposition"] == "closed" {
        return Err(failure("This question is already closed"));
    }
    for reference in &choice.evidence {
        if !retained_evidence(&current.body, reference) {
            observed_experience(db, snapshot, reference)?;
        }
    }
    let mut body = current.body;
    body["closure"] = json!({"previous":choice.base,"decision":snapshot.invocation,"work":snapshot.work,
        "reason":choice.reason,"evidence":choice.evidence});
    if let Some(fields) = body.as_object_mut() { fields.remove("disposition_subject"); }
    body["interpretation"]["disposition"] = json!("closed");
    body["revisit_after_event"] = json!(snapshot.observation_through.unwrap_or(snapshot.cursor));
    let saved = store::write(db, "development", &current.reference.id, current.reference.revision, &body, Some(&snapshot.invocation))?;
    Ok(json!({"reference":saved.handle(),"record":body}))
}

pub(super) fn update(db: &Connection, snapshot: &Snapshot, update: Update) -> Result<Value> {
    write_update(db,snapshot,update,None)
}

fn write_update(db:&Connection, snapshot:&Snapshot, update:Update, plan:Option<&Value>) -> Result<Value> {
    let blank: Vec<&str> = [
        ("question", &update.question),
        ("interpretation", &update.interpretation),
        ("prediction", &update.prediction),
        ("alternatives", &update.alternatives),
    ]
    .into_iter()
    .filter(|(_, text)| text.trim().is_empty())
    .map(|(name, _)| name)
    .collect();
    if !blank.is_empty() {
        return Err(failure(format!(
            "A development question requires nonblank {}",
            blank.join(", ")
        )));
    }
    if update.evidence.is_empty() {
        return Err(failure(
            "A development question needs at least one exact experience:event-N@1 or experience:call-ID@1 observation in evidence",
        ));
    }
    if matches!(update.disposition, Disposition::AwaitingEvidence) && update.revisit.is_none() {
        return Err(failure(
            "Retain the condition for revisiting a deferred question in revisit: {condition: \"...\"}",
        ));
    }
    if let Some(revisit) = &update.revisit {
        revisit_condition(db, &snapshot.actor, revisit)?;
    }
    let (key, revision, mut body) = if let Some(base) = &update.base {
        let prior = owned(db, &snapshot.actor, base)?;
        let base_seen = if update.follow_up.is_some() || update.question_observation.is_some() {
            observed_record(snapshot, base) == Some(&prior.body)
        } else {
            observed_development_input(db, snapshot, base, &prior.body)?
                || examination_source(snapshot, &prior).is_some()
        };
        if !base_seen {
            return Err(failure(format!(
                "Read your current development question {base} with asset.read before revising it"
            )));
        }
        (prior.reference.id, prior.reference.revision, prior.body)
    } else {
        (
            id("question")?,
            0,
            json!({"owner":snapshot.actor,"origin_work":snapshot.work,
            "origin_decision":snapshot.invocation,"origin_experiences":update.evidence,"adoptions":[]}),
        )
    };
    for reference in update.evidence.iter().chain(&update.contrary_evidence) {
        if !(update.base.is_some() && retained_evidence(&body, reference)) {
            observed_experience(db, snapshot, reference)?;
        }
    }
    let observed = update.question_observation.as_ref().map(|note| observation::read(db, snapshot, &key, note)).transpose()?;
    let subject = observation::practice_subject(&update, &body, observed.as_ref())?;
    if let Some(observed) = observed { observed.append(&mut body)?; }
    if let Some(review) = &update.candidate_review {
        let candidate = super::revision_uses::issued_candidate(db, &snapshot.actor, &review.candidate)?;
        let origin = candidate.body["development"]
            .as_str()
            .ok_or_else(|| failure("Candidate has no development question"))?;
        let origin_record = store::exact(db, origin)?;
        if candidate.reference.kind != "candidate" || candidate.body["owner"] != snapshot.actor {
            return Err(failure(format!(
                "Candidate {} does not belong to you",
                review.candidate
            )));
        }
        if origin_record.reference.id != key {
            let current_origin = store::required(db, "development", &origin_record.reference.id)
                .map(|r| r.reference.handle())
                .unwrap_or_else(|_| origin.to_owned());
            return Err(failure(format!(
                "Candidate {} belongs to development question {}; pass {} as base when reviewing it",
                review.candidate, origin_record.reference.id, current_origin
            )));
        }
        if review.reason.trim().is_empty() || review.scope.trim().is_empty() {
            return Err(failure(
                "candidate_review requires nonblank reason and scope",
            ));
        }
        // An immutable case already seen under this generation need not be re-read
        // just to write a negative finding. Use the same receipt boundary as adoption.
        let candidate_input = super::character::observed_input(db, snapshot, &review.candidate, "candidate")?
            .ok_or_else(|| failure(format!(
                "Read the exact candidate {} with persona.read before reviewing it; a search or an unseen pointer is not a candidate observation",
                review.candidate
            )))?;
        let mut assessment_input = None;
        if let Some(reference) = &review.assessment {
            let assessment = store::exact(db, reference)?;
            if assessment.reference.kind != "assessment"
                || assessment.body["owner"] != snapshot.actor
                || assessment.body["candidate"] != review.candidate
                || assessment.body["completed"] != true
            {
                return Err(failure(format!(
                    "Assessment {reference} is not a completed comparison for candidate {}",
                    review.candidate
                )));
            }
            assessment_input = super::character::observed_input(db, snapshot, reference, "assessment")?;
            if assessment_input.is_none() {
                return Err(failure(format!(
                    "Read the completed assessment {reference} with persona.read before citing it in candidate_review"
                )));
            }
            super::assessment::verify(db,&assessment)?;
        }
        if !body["candidate_reviews"].is_array() {
            body["candidate_reviews"] = json!([]);
        }
        body["candidate_reviews"].as_array_mut().unwrap().push(json!({"review":review,"decision":snapshot.invocation,"disposition":update.disposition,"scope_of_evidence":"candidate comparison","candidate_input":candidate_input,"assessment_input":assessment_input}));
    } else if matches!(
        update.disposition,
        Disposition::Rejected | Disposition::Assessed
    ) {
        return Err(failure(
            "Disposition assessed or rejected requires candidate_review: {candidate, assessment, reason, scope}",
        ));
    }
    if let Some(follow_up) = &update.follow_up {
        let observation = follow_up_record(db, snapshot, &body, follow_up)?;
        if !body["follow_ups"].is_array() {
            body["follow_ups"] = json!([]);
        }
        body["follow_ups"].as_array_mut().unwrap().push(json!({"observation":observation,
            "interpretation":follow_up,"disposition":update.disposition,"alternative_explanations":update.alternatives,
            "decision":snapshot.invocation,"work":snapshot.work}));
    } else if subject.is_none() && snapshot.development_version >= 2
        && matches!(
            update.disposition,
            Disposition::Supported | Disposition::Regressed | Disposition::NoEffect
        )
        && !(matches!(update.disposition, Disposition::NoEffect)
            && update
                .candidate_review
                .as_ref()
                .is_some_and(|r| r.assessment.is_some()))
    {
        return Err(failure("For an effect of an adopted character, supply follow_up with its later character_use and outcome. For an inactive candidate comparison (before adoption), use disposition assessed, rejected, or no_effect with candidate_review (and assessment for no_effect). For just the result of a named practice, use practice_observed and question_observation."));
    }
    if !matches!(update.disposition, Disposition::Closed) {
        if let Some(fields) = body.as_object_mut() { fields.remove("closure"); }
    }
    // Preserve prior contrary evidence and protected non-goals across revisions
    // so a later update (e.g. filing a follow-up or evolving a plan) never erases them.
    let mut retained_contrary: Vec<String> = Vec::new();
    for source in [
        body["retained_contrary_evidence"].as_array(),
        body["interpretation"]["contrary_evidence"].as_array(),
    ]
    .into_iter()
    .flatten()
    {
        for entry in source {
            if let Some(s) = entry.as_str() {
                if !retained_contrary.iter().any(|existing| existing == s) {
                    retained_contrary.push(s.to_owned());
                }
            }
        }
    }
    for reference in &update.contrary_evidence {
        if !retained_contrary.iter().any(|existing| existing == reference) {
            retained_contrary.push(reference.clone());
        }
    }
    if !retained_contrary.is_empty() {
        body["retained_contrary_evidence"] = json!(retained_contrary);
    }
    let mut retained_non_goals: Vec<String> = Vec::new();
    if let Some(existing) = body["retained_non_goals"].as_array() {
        for entry in existing {
            if let Some(s) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !retained_non_goals.iter().any(|item| item == s) {
                    retained_non_goals.push(s.to_owned());
                }
            }
        }
    }
    for preserve in [
        body["behavioral_plan"]["preserve"].as_str(),
        plan.and_then(|p| p["preserve"].as_str()),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = preserve.trim();
        if !trimmed.is_empty() && !retained_non_goals.iter().any(|item| item == trimmed) {
            retained_non_goals.push(trimmed.to_owned());
        }
    }
    if !retained_non_goals.is_empty() {
        body["retained_non_goals"] = json!(retained_non_goals);
    }
    if let Some(intention)=plan {body["behavioral_plan"]=intention.clone();}
    else if let Some(prior)=body.get("behavioral_plan") {
        // Recording an observation need not discard an unchanged plan. Conversely
        // do not suggest old instructions after the owner revised their question.
        if prior["approach"]!=update.question || prior["watch_for"]!=update.prediction || prior["alternative"]!=update.alternatives
            || prior["when"].as_str()!=update.revisit.as_ref().map(|r|r.condition.as_str()) {
            body.as_object_mut().expect("development record").remove("behavioral_plan");
        }
    }
    // Keep the authored update verbatim in meaning. The separate subject limits
    // the verdict on this edition, not the owner's next update or the weights.
    if let Some(subject) = subject { body["disposition_subject"] = subject; }
    else if let Some(fields) = body.as_object_mut() { fields.remove("disposition_subject"); }
    body["interpretation"] = serde_json::to_value(&update)?;
    body["revisit_after_event"] = json!(snapshot.observation_through.unwrap_or(snapshot.cursor));
    body["model_at_interpretation"] = json!(snapshot.model);
    let r = store::write(
        db,
        "development",
        &key,
        revision,
        &body,
        Some(&snapshot.invocation),
    )?;
    Ok(json!({"reference":r.handle(),"record":body}))
}

pub(super) fn follow_up_record(
    db: &Connection,
    snapshot: &Snapshot,
    item: &Value,
    follow_up: &FollowUp,
) -> Result<Value> {
    if [
        &follow_up.observed_behavior,
        &follow_up.scope,
        &follow_up.retained_strengths,
    ]
    .iter()
    .any(|v| v.trim().is_empty())
    {
        return Err(failure(
            "Describe the observed behavior, its scope and what happened to earlier strengths",
        ));
    }
    if !follow_up.character_use.starts_with("character_use:") {
        return Err(failure(format!(
            "follow_up.character_use expects an exact character_use:call-ID@1 record (received {}); find it via persona.revision_uses or by reading the later decision with asset.read",
            follow_up.character_use
        )));
    }
    let usage = store::exact(db, &follow_up.character_use)?;
    if usage.reference.kind != "character_use"
        || usage.body["owner"] != snapshot.actor
        || !observed(snapshot, &follow_up.character_use)
    {
        return Err(failure(format!(
            "Read the exact character-use record {} (together with base and outcome — see follow_up_ready.read_together in revisit_cues) with next_context.references or asset.read before filing a follow_up",
            follow_up.character_use
        )));
    }
    let adoption = item["adoptions"]
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|row| {
                row["model"] == usage.body["package"]
                    && row["epoch"].is_u64()
                    && row["epoch"] == usage.body["epoch"]
            })
        })
        .ok_or_else(|| {
            failure(
                "The later decision must use the model and generation adopted for this question",
            )
        })?;
    let call = &usage.reference.id;
    let (event,boundary)=subsequent_event(db,snapshot,call,&follow_up.outcome)?;
    let transition=adoption["decision"].as_str().ok_or_else(||failure("Adoption has no decision"))?;
    let exposure=super::revision_uses::follow_up(db,&snapshot.actor,transition,call,&event)?;
    Ok(
        json!({"adoption":adoption["decision"],"character_use":usage.reference.handle(),
        "decision":call,"decision_work":usage.body["work"],"decision_effects":boundary,
        "outcome":follow_up.outcome,"outcome_work":event["work"],"outcome_author":event["actor"],
        "judgment_author":snapshot.actor,"numerical_comparison":exposure}),
    )
}

/// Validate the temporal direction independently of how the earlier decision was found.
fn consequence(db:&Connection,s:&Snapshot,decision:&str,outcome:&str)->Result<(String,String)> {
    consequence_for_trial(db, s, decision, outcome, false)
}

pub(super) fn consequence_for_trial(
    db: &Connection,
    s: &Snapshot,
    decision: &str,
    outcome: &str,
    allow_retained_outcome: bool,
) -> Result<(String, String)> {
    let source=experience::metadata(db,Some(&s.actor),decision)?;
    let call=source["invocation"].as_str().filter(|_|source["kind"]=="accepted_decision" && source["actor"]==s.actor)
        .ok_or_else(||failure("Choose your own earlier acting decision"))?;
    let work=source["work"].as_str().ok_or_else(||failure("Missing source activity"))?;
    let (event,boundary)=subsequent_event_checked(db,s,call,outcome,allow_retained_outcome)?;
    let link=experience::responses_to_call(db,&s.actor,work,call)?.into_iter().find(|r|r["experience"]==outcome);
    let own_result=event["work"]==work && event["actor"]==s.actor && event["target"]==s.actor && event["kind"]=="tool_result";
    let relation=if own_result && event["invocation"]==call {"operation_result"}
        else if let Some(relation)=link.as_ref().and_then(|r|r["relation"].as_str()){relation}
        else if own_result {"later_tool_observation"}
        else if event["work"]==work && (event["actor"]!=s.actor || event["invocation"].is_null()) && (event["target"]==s.actor || event["target"]=="*") {"later_received_in_activity"}
        else{return Err(failure("Read the earlier decision's outcome_sources_now and linked_responses_now. Choose its actual tool result, a linked response, or a later tool or incoming observation from its activity—not what you sent or the receipt for looking it up here"))};
    Ok((relation.to_owned(),boundary))
}

fn subsequent_event(
    db: &Connection,
    snapshot: &Snapshot,
    call: &str,
    outcome: &str,
) -> Result<(Value, String)> {
    subsequent_event_checked(db, snapshot, call, outcome, false)
}

fn subsequent_event_checked(
    db: &Connection,
    snapshot: &Snapshot,
    call: &str,
    outcome: &str,
    allow_retained_outcome: bool,
) -> Result<(Value, String)> {
    let boundary = store::required(db, "decision_effects", call)?;
    let after = boundary.body["last_event"]
        .as_i64()
        .ok_or_else(|| failure("Missing accepted event boundary"))?;
    if !allow_retained_outcome {
        observed_experience(db, snapshot, outcome)?;
    }
    let event = experience::metadata(db, Some(&snapshot.actor), outcome)?;
    let sequence = outcome
        .strip_prefix("experience:event-")
        .and_then(|v| v.strip_suffix("@1"))
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| {
            failure(format!(
                "Expected an observed outcome event handle (experience:event-N@1), received {outcome}"
            ))
        })?;
    if sequence <= after && !(event["invocation"] == call && event["kind"] == "tool_result") {
        return Err(failure(
            "The cited outcome must be a result of the decision or arrive after that decision. Read the earlier choice and inspect its outcome_sources_now and linked_responses_now, not just the evidence it used before acting.",
        ));
    }
    Ok((event, boundary.reference.handle()))
}

pub(super) fn owned(db: &Connection, actor: &str, reference: &str) -> Result<store::Record> {
    let item = store::exact(db, reference)?;
    if item.reference.kind != "development" || item.reference.handle() != reference || item.body["owner"] != actor {
        return Err(failure("Choose an exact revision of one of your own development questions"));
    }
    let current = store::required(db, "development", &item.reference.id)?;
    if current.reference != item.reference {
        return Err(failure(format!("You selected {reference}. The current question is {}. Read its body before revising it, or choose no_change to leave it pending.", current.reference.handle())));
    }
    Ok(item)
}

/// Exact versions written by an accepted deferral and their heads in this
/// read snapshot. The implicit maintenance decision has no tool result.
pub fn deferred_revisions(db: &Connection, call: &str) -> Result<Vec<Value>> {
    let mut query = db.prepare("SELECT v.id,v.revision,h.revision FROM versions v
        JOIN heads h USING(kind,id) JOIN objects b ON b.digest=v.digest WHERE v.kind='development' AND v.invocation=?1 AND json_extract(CAST(b.bytes AS TEXT),'$.deferral.decision')=v.invocation ORDER BY v.id,v.revision")?;
    let rows = query.query_map([call], |row| {
        let id: String = row.get(0)?;
        let written: i64 = row.get(1)?;
        let current: i64 = row.get(2)?;
        Ok(json!({"written":format!("development:{id}@{written}"),"current":format!("development:{id}@{current}")}))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub(super) fn applications(
    db: &Connection,
    actor: Option<&str>,
    question: Option<&str>,
) -> Result<Vec<Value>> {
    let mut statement=db.prepare("SELECT v.id,v.revision,v.digest FROM versions v JOIN objects b ON b.digest=v.digest
        WHERE v.kind='question_use' AND (?1 IS NULL OR json_extract(CAST(b.bytes AS TEXT),'$.owner')=?1)
        AND (?2 IS NULL OR json_extract(CAST(b.bytes AS TEXT),'$.question_id')=?2) ORDER BY v.rowid DESC")?;
    let mut items = Vec::new();
    for r in statement.query_map(params![actor, question], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })? {
        let (id, revision, digest) = r?;
        let mut body: Value = store::object(db, &digest)?;
        let reference = format!("question_use:{id}@{revision}");
        body["linked_responses_now"] = json!(application_responses(db, &reference, &body)?);
        body["reference"] = json!(reference);
        items.push(body);
    }
    Ok(items)
}

pub(super) fn application_responses(db: &Connection, application: &str, body: &Value) -> Result<Vec<Value>> {
    let (Some(owner), Some(work), Some(call), Some(question_id)) = (
        body["owner"].as_str(), body["work"].as_str(), body["decision"].as_str(), body["question_id"].as_str(),
    ) else {
        return Err(failure("Incomplete question application"));
    };
    let question = store::required(db, "development", question_id)?;
    let observations = question.body["question_observations"].as_array().into_iter().flatten()
        .filter(|item| item["observation"]["application"] == application);
    let mut responses = experience::responses_to_call(db, owner, work, call)?;
    if body["action"].is_object() {
        responses=practice::responses(db,body,responses)?;
    }
    for response in &mut responses {
        let interpretations: Vec<_> = observations.clone()
            .filter(|item| item["observation"]["outcome"] == response["experience"])
            .filter_map(|item| item["interpretation_decision"].as_str())
            .map(|decision| format!("experience:{decision}@1"))
            .collect();
        response["interpretations"] = json!(interpretations);
    }
    Ok(responses)
}

/// Compact cues only. Real arrivals use the actual event sequence. Listing a
/// due question never changes work eligibility or another persona's judgment.
pub(super) fn index(db: &Connection, actor: &str) -> Result<Vec<Value>> {
    let mut entries = Vec::new();
    let persona=store::required(db,"persona",actor)?;
    let applications=applications(db,Some(actor),None)?;
    let mut assessments_by_candidate: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT h.id,h.revision,h.digest FROM heads h JOIN objects o ON h.digest=o.digest
             JOIN versions v ON v.kind=h.kind AND v.id=h.id AND v.revision=h.revision
             WHERE h.kind='assessment' AND json_extract(CAST(o.bytes AS TEXT),'$.owner')=?1
             ORDER BY v.rowid DESC",
        )?;
        for row in stmt.query_map([actor], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, rev, digest) = row?;
            let body: Value = store::object(db, &digest)?;
            if body["owner"] != actor || body["completed"] != true {
                continue;
            }
            if let Some(candidate) = body["candidate"].as_str() {
                assessments_by_candidate
                    .entry(candidate.to_owned())
                    .or_default()
                    .push(json!({
                        "assessment": format!("assessment:{id}@{rev}"),
                        "completed": true,
                    }));
            }
        }
    }
    let mut candidates_by_question: BTreeMap<String, Vec<(Value, String)>> = BTreeMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT h.id,h.revision,h.digest FROM heads h JOIN objects o ON h.digest=o.digest
             JOIN versions v ON v.kind=h.kind AND v.id=h.id AND v.revision=h.revision
             WHERE h.kind='candidate' AND json_extract(CAST(o.bytes AS TEXT),'$.owner')=?1
             ORDER BY v.rowid DESC",
        )?;
        for row in stmt.query_map([actor], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (id, rev, digest) = row?;
            let body: Value = store::object(db, &digest)?;
            if body["owner"] != actor || body["model"] == persona.body["model"] {
                continue;
            }
            let Some(origin_dev) = body["development"].as_str() else {
                continue;
            };
            let Some(question_id) = origin_dev
                .strip_prefix("development:")
                .and_then(|rest| rest.split('@').next())
            else {
                continue;
            };
            let handle = format!("candidate:{id}@{rev}");
            let assessments = assessments_by_candidate
                .get(&handle)
                .cloned()
                .unwrap_or_default();
            candidates_by_question
                .entry(question_id.to_owned())
                .or_default()
                .push((
                    json!({
                        "candidate": handle,
                        "model": body["model"],
                        "predecessor_matches_active": body["predecessor"] == persona.body["model"],
                        "assessments": assessments,
                    }),
                    origin_dev.to_owned(),
                ));
        }
    }
    let mut statement = db.prepare("SELECT h.id FROM heads h JOIN objects o ON h.digest=o.digest
        JOIN versions v ON v.kind=h.kind AND v.id=h.id AND v.revision=h.revision
        WHERE h.kind='development' AND json_extract(CAST(o.bytes AS TEXT),'$.owner')=?1 ORDER BY v.rowid DESC")?;
    let ids = statement.query_map([actor], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for key in ids {
        let record = store::required(db, "development", &key)?;
        let detail = &record.body["interpretation"];
        let revisit = &detail["revisit"];
        let matching: Option<i64> = if let Some(kind) = revisit["event_kind"].as_str() {
            db.query_row("SELECT MIN(e.seq) FROM events e WHERE e.seq>?1 AND e.kind=?2
                AND (?3 IS NULL OR e.work=?3) AND (e.actor=?4 OR e.target=?4 OR (e.target='*' AND EXISTS
                (SELECT 1 FROM events j WHERE j.work=e.work AND j.target=?4 AND j.kind='invitation' AND j.seq<=e.seq)))",
                params![record.body["revisit_after_event"].as_i64().unwrap_or(0),kind,revisit["work"].as_str(),actor],
                |r|r.get(0))?
        } else {
            None
        };
        let feedback: Option<i64> = db.query_row(
            "SELECT MAX(e.seq) FROM events e JOIN objects o ON o.digest=e.digest
             WHERE e.work=?1 AND e.seq>?2
               AND (
                 (e.kind IN ('user_message','user_acceptance','requirements_amended','asset_feedback')
                   AND (e.target=?3 OR (e.target='*' AND EXISTS(
                     SELECT 1 FROM events j WHERE j.work=e.work AND j.target=?3 AND j.kind='invitation' AND j.seq<=e.seq))))
                 OR (e.kind='package_review' AND e.actor<>?3
                   AND (e.target=?3 OR (e.target='*' AND EXISTS(
                     SELECT 1 FROM events j WHERE j.work=e.work AND j.target=?3 AND j.kind='invitation' AND j.seq<=e.seq))))
                 OR (e.kind='delivery_check' AND e.target=?3
                   AND COALESCE(json_extract(CAST(o.bytes AS TEXT),'$.success'),0)!=1)
               )",
            params![
                record.body["origin_work"].as_str(),
                record.body["revisit_after_event"].as_i64().unwrap_or(0),
                actor
            ],
            |r| r.get(0),
        )?;
        let last=record.body["adoptions"].as_array().and_then(|a|a.last());
        let active=last.is_some_and(|a|a["model"]==persona.body["model"] && a["epoch"]==persona.body["epoch"]);
        let uses=applications.iter().filter(|r|r["question_id"]==key);
        let latest=uses.clone().next();
        let mut pending = Vec::new();
        for application in uses.clone() {
            for response in application["linked_responses_now"].as_array().into_iter().flatten() {
                if response["interpretations"].as_array().is_some_and(Vec::is_empty) {
                    pending.push(json!({"application":application["reference"],"work":application["work"],
                        "experience":response["experience"],"sequence":response["sequence"],"author":response["author"],
                        "relation":response["relation"],"target":response["target"],"read_together":[record.reference.handle(),application["reference"],response["experience"]]}));
                }
            }
        }
        pending.sort_by_key(|response| response["sequence"].as_i64());
        let current_handle = record.reference.handle();
        let mut follow_up_ready = Vec::new();
        if active {
            if let (Some(adoption_decision), Some(model), Some(epoch)) = (
                last.and_then(|a| a["decision"].as_str()),
                persona.body["model"].as_str(),
                persona.body["epoch"].as_u64(),
            ) {
                let recorded_uses: BTreeSet<String> = record.body["follow_ups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|f| f["observation"]["character_use"].as_str().map(str::to_owned))
                    .collect();
                let mut stmt = db.prepare(
                    "SELECT i.id, i.work, v.digest FROM invocations i
                     JOIN versions v ON v.kind='character_use' AND v.id=i.id AND v.revision=1
                     WHERE i.actor=?1 AND i.state='accepted' AND i.response IS NOT NULL
                     ORDER BY i.rowid DESC LIMIT 12",
                )?;
                let recent_calls: Vec<(String, String, String)> = stmt
                    .query_map([actor], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                for (call, work_id, usage_digest) in recent_calls {
                    if call == adoption_decision {
                        continue;
                    }
                    let usage_handle = format!("character_use:{call}@1");
                    if recorded_uses.contains(&usage_handle) {
                        continue;
                    }
                    let Ok(usage_body) = store::object::<Value>(db, &usage_digest) else {
                        continue;
                    };
                    if usage_body["owner"] != actor
                        || usage_body["package"] != model
                        || usage_body["epoch"] != json!(epoch)
                    {
                        continue;
                    }
                    let Some(boundary) = store::head(db, "decision_effects", &call)? else {
                        continue;
                    };
                    let Some(last_event) = boundary.body["last_event"].as_i64() else {
                        continue;
                    };
                    let mut chosen: Option<(String, String)> = None;
                    if let Ok(responses) = experience::responses_to_call(db, actor, &work_id, &call) {
                        if let Some(resp) = responses.last() {
                            if let Some(exp) = resp["experience"].as_str() {
                                let rel = resp["relation"].as_str().unwrap_or("linked_response");
                                chosen = Some((exp.to_owned(), rel.to_owned()));
                            }
                        }
                    }
                    if chosen.is_none() {
                        let later: Option<(i64, String)> = db
                            .query_row(
                                "SELECT e.seq, e.kind FROM events e
                                 WHERE e.work=?1 AND e.seq>?2
                                   AND ((e.actor<>?3 AND e.actor<>'runtime' AND (e.target=?3 OR (e.target='*' AND EXISTS(
                                        SELECT 1 FROM events j WHERE j.work=e.work AND j.target=?3 AND j.kind='invitation' AND j.seq<=e.seq))))
                                     OR (e.actor=?3 AND e.target=?3 AND e.kind='tool_result' AND e.invocation=?4))
                                 ORDER BY e.seq DESC LIMIT 1",
                                params![work_id, last_event, actor, call],
                                |r| Ok((r.get(0)?, r.get(1)?)),
                            )
                            .optional()?;
                        if let Some((seq, kind)) = later {
                            chosen = Some((format!("experience:event-{seq}@1"), kind));
                        }
                    }
                    if let Some((outcome_handle, relation)) = chosen {
                        follow_up_ready.push(json!({
                            "character_use": &usage_handle,
                            "decision": format!("experience:{call}@1"),
                            "work": work_id,
                            "outcome": &outcome_handle,
                            "relation": relation,
                            "read_together": [&current_handle, &usage_handle, &outcome_handle],
                        }));
                        if follow_up_ready.len() >= 2 {
                            break;
                        }
                    }
                }
            }
        }
        let mut entry = json!({"reference":&current_handle,"origin_work":record.body["origin_work"],
            "question":detail["question"],"disposition":detail["disposition"],"revisit":revisit,
            "last_adoption":last.map(|a|json!({"candidate":a["candidate"],"model":a["model"],"epoch":a["epoch"],"decision":a["decision"],
                "revision_uses":a["decision"].as_str().map(|id|format!("experience:{id}@1"))})),
            "observing_active_model":active,"outcome_observations":record.body["follow_ups"].as_array().map_or(0,Vec::len),
            "application_count":uses.count(),"latest_application":latest.map(|r|json!({"application":r["reference"],"work":r["work"]})),
            "pending_responses":pending,"behavioral_plan":record.body["behavioral_plan"],
            "due_by_time":revisit["at_unix"].as_i64().is_some_and(|t|t<=super::now()),
            "matching_experience":matching.map(|n|format!("experience:event-{n}@1")),
            "later_feedback":feedback.map(|n|format!("experience:event-{n}@1"))});
        if !follow_up_ready.is_empty() {
            entry["follow_up_ready"] = json!(follow_up_ready);
        }
        if !matches!(detail["disposition"].as_str(), Some("closed" | "no_change")) {
            let reviews = record.body["candidate_reviews"].as_array();
            let candidates: Vec<Value> = candidates_by_question
                .get(&key)
                .into_iter()
                .flatten()
                .map(|(cand, origin_dev)| {
                    let mut cand = cand.clone();
                    if let Some(disp) = reviews.and_then(|rows| {
                        rows.iter()
                            .rev()
                            .find(|r| r["review"]["candidate"] == cand["candidate"])
                            .map(|r| &r["disposition"])
                    }) {
                        cand["reviewed_disposition"] = disp.clone();
                    }
                    if origin_dev != &current_handle {
                        cand["question_changed_since_proposal"] = json!(true);
                    }
                    cand
                })
                .collect();
            entry["candidates"] = json!(candidates);
        }
        if let Some(subject) = record.body.get("disposition_subject") { entry["disposition_subject"] = subject.clone(); }
        entries.push(entry);
    }
    Ok(entries)
}

pub(super) fn related_to_use(db:&Connection,usage:&Value)->Result<Vec<Value>> {
    let mut related=Vec::new();
    for record in store::list(db,"development")? {
        if record.body["owner"]!=usage["owner"] {continue;}
        for adoption in record.body["adoptions"].as_array().into_iter().flatten() {
            if adoption["model"]==usage["package"] && adoption["epoch"]==usage["epoch"] {
                related.push(json!({"current_question":record.reference.handle(),"adopted_from":adoption["origin"],
                    "candidate":adoption["candidate"],"adoption_decision":adoption["decision"]}));
            }
        }
    }
    Ok(related)
}
