//! A caller cannot turn a file or an owner label into an adoptable candidate.
//! Bind the exact candidate edition to the private receipt of the issuing choice.
use crate::neural::{
    development::{self, trial},
    failure,
    provider_evidence::Accepted,
    store, Result,
};
use crate::persona_model::ModelPackage;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub(super) fn receipt(
    db: &Connection,
    source: &Accepted,
    record: &store::Record,
    op: Option<(&str, &str)>,
) -> Result<bool> {
    let s = &source.snapshot;
    let kind = if op.is_some() {
        "tool_result"
    } else {
        "personal_trial_proposed"
    };
    let mut first = s.observation_through.unwrap_or(s.cursor);
    let mut last = None;
    if s.model.is_some()
        && (s.development_version >= 2
            || store::head(db, "decision_effects", &s.invocation)?.is_some())
    {
        let effects = store::exact(db, &format!("decision_effects:{}@1", s.invocation))?;
        let resp: String = db.query_row(
            "SELECT response FROM invocations WHERE id=?1",
            [&s.invocation],
            |r| r.get(0),
        )?;
        if !store::written_by(db, &effects, &s.invocation)?
            || effects.body["owner"] != s.actor
            || effects.body["work"] != s.work
            || effects
                .body
                .get("model")
                .is_none_or(|v| *v != json!(s.model))
            || effects.body["response"] != format!("object:{resp}")
        {
            return Err(failure(
                "The original decision’s effects have different attribution",
            ));
        }
        first = effects.body["first_event_exclusive"]
            .as_i64()
            .ok_or_else(|| failure("Missing decision event boundary"))?;
        last = Some(
            effects.body["last_event"]
                .as_i64()
                .ok_or_else(|| failure("Missing decision event boundary"))?,
        );
    }
    let mut q = db.prepare_cached("SELECT seq, digest FROM events WHERE work=?1 AND actor=?2 AND target=?2 AND invocation=?3 AND kind=?4")?;
    let mut rows = q.query(params![s.work, s.actor, s.invocation, kind])?;
    let handle = record.reference.handle();
    let body = &record.body;
    let mut found = false;
    while let Some(row) = rows.next()? {
        let seq: i64 = row.get(0)?;
        if seq <= first || last.is_some_and(|bound| seq > bound) {
            continue;
        }
        let event: Value = store::object(db, &row.get::<_, String>(1)?)?;
        if let Some((tool, id)) = op {
            if event["tool"] != tool || event["operation"] != id {
                continue;
            }
        } else if event["candidate"] != handle || event["development"] != body["development"] {
            continue;
        }
        let reference = event["result"]
            .as_str()
            .and_then(|s| s.strip_prefix("object:"))
            .ok_or_else(|| failure("Missing original candidate receipt"))?;
        let result: Value = store::object(db, reference)?;
        if result["candidate"] != handle {
            continue;
        }
        if found
            || result["active"] != false
            || result["model"] != body["model"]
            || result["model_object"]
                != format!("object:{}", body["model"].as_str().unwrap_or_default())
            || result["probes"] != body["probes"]
            || result["numerical"] != body["numerical"]
            || result["numerical_change"] != body["numerical_change"]
            || (op.is_none() && result["development"] != body["development"])
            || (op.is_none()
                && result
                    .get("development_record")
                    .is_some_and(|rec| rec["reference"] != body["development"]))
        {
            return Err(failure(
                "The candidate differs from its unique issuing receipt",
            ));
        }
        found = true;
    }
    Ok(found)
}

fn valid_revisit(db: &Connection, actor: &str, revisit: &development::Revisit) -> bool {
    !revisit.condition.trim().is_empty()
        && revisit
            .event_kind
            .as_ref()
            .is_none_or(|s| !s.trim().is_empty() && s.trim() == s.as_str())
        && revisit.work.as_ref().is_none_or(|work| {
            store::required(db, "participation", &format!("{work}/{actor}")).is_ok()
        })
}

pub(super) fn personal_trial(
    db: &Connection,
    source: &Accepted,
    parent: &ModelPackage,
    candidate: &store::Record,
) -> Result<bool> {
    let choice: trial::Disposition =
        serde_json::from_value(source.response["persona_maintenance"].clone())?;
    let trial::Disposition::Trial(trial) = choice;
    let considered =
        serde_json::from_value::<Vec<String>>(source.response["considered_experience"].clone())?;
    let (proposed, probes) = trial::material(db, &source.snapshot, parent, &trial, &considered)?;
    let body = &candidate.body;
    let dev_ref = body["development"]
        .as_str()
        .ok_or_else(|| failure("Missing originating personal question"))?;
    let question = store::exact(db, dev_ref)?;
    let q = &question.body;
    let base_ok = if let Some(base) = &trial.base {
        let base_rec = store::exact(db, base)?;
        let preserved_revisit = serde_json::from_value::<development::Revisit>(
            base_rec.body["interpretation"]["revisit"].clone(),
        )
        .ok()
        .filter(|r| valid_revisit(db, &source.snapshot.actor, r));
        let revisit_ok = q["interpretation"]["revisit"].is_null()
            || preserved_revisit
                .as_ref()
                .is_some_and(|r| q["interpretation"]["revisit"] == json!(r));
        base_rec.reference.kind == "development"
            && base_rec.reference.handle() == *base
            && base_rec.body["owner"] == source.snapshot.actor
            && (development::observed_record(&source.snapshot, base) == Some(&base_rec.body)
                || development::observed_development_input(
                    db,
                    &source.snapshot,
                    base,
                    &base_rec.body,
                )?
                || development::examination_source(&source.snapshot, &base_rec).is_some())
            && question.reference.id == base_rec.reference.id
            && base_rec.reference.revision.checked_add(1) == Some(question.reference.revision)
            && q["interpretation"]["base"] == json!(base)
            && revisit_ok
            && q["origin_work"] == base_rec.body["origin_work"]
            && q["origin_decision"] == base_rec.body["origin_decision"]
            && q["origin_experiences"] == base_rec.body["origin_experiences"]
            && q["adoptions"] == base_rec.body["adoptions"]
    } else {
        question.reference.revision == 1
            && q["interpretation"]["base"].is_null()
            && q["interpretation"]["revisit"].is_null()
            && q["origin_work"] == source.snapshot.work
            && q["origin_decision"] == source.snapshot.invocation
            && q["origin_experiences"] == json!(proposed.evidence)
            && q["adoptions"] == json!([])
    };
    Ok(question.reference.kind == "development"
        && question.reference.handle() == dev_ref
        && base_ok
        && store::written_by(db, &question, &source.snapshot.invocation)?
        && q["owner"] == source.snapshot.actor
        && q["interpretation"]["question"] == trial.question
        && q["interpretation"]["interpretation"] == trial.reason
        && q["interpretation"]["evidence"] == json!(proposed.evidence)
        && q["interpretation"]
            .get("contrary_evidence")
            .is_none_or(|v| *v == json!([]))
        && q["interpretation"]["prediction"] == trial.prediction
        && q["interpretation"]["alternatives"] == trial.alternative_explanation
        && q["interpretation"]["disposition"] == "investigating"
        && q["interpretation"]["follow_up"].is_null()
        && q["interpretation"]["candidate_review"].is_null()
        && q["interpretation"]["question_observation"].is_null()
        && q.get("model_at_interpretation")
            .is_none_or(|v| *v == json!(source.snapshot.model))
        && body["model"] == proposed.digest().map_err(failure)?
        && body["probes"] == probes
        && receipt(db, source, candidate, None)?)
}
