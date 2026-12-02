//! Lightweight persona-authored situational appraisal preceding consequential
//! decisions. The persona itself interprets the incoming observations; the host
//! evaluates the persona's own numerical weights before the substantive decision
//! is prepared. No host-inferred semantics, no forced action, and no extra call
//! when an existing contextual appraisal remains applicable.
use super::{
    character, context, failure, id, now,
    protocol::{AppraisalUse, Participation, Persona},
    runner,
    store::{self, Store},
    Result,
};
use crate::{
    persona_model::{Appraisal, AppraisalReconsideration, FeatureContract, FeatureValue},
    provider,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const APPRAISAL_INSTRUCTIONS: &str = r#"You are appraising the current situation right BEFORE your decision so your own numerical character network can evaluate how you naturally respond to this moment.
Return one JSON object conforming strictly to the output schema:
- Set kind="appraise" to evaluate your contextual weights and modeled affect (valence/arousal/dominance) on the actual situation below.
- Set kind="baseline" (with features=[]) ONLY if you genuinely want all situational inputs unknown.
Rules:
1. Only include axes in features that you can ground in the supplied observations below; omit unknown axes.
2. Focus especially on the axes listed in your_model_sensitivities (the inputs your own network weights connect to your inclinations), plus valence/arousal/dominance when relevant.
3. Each item in features needs: axis (exact input axis ID), value (finite number in [-1.0, 1.0]), evidence (nonempty list of exact supplied references such as work.reference, recent_observations[].experience, earlier_operator_messages[].reference, or open_outcomes[].reference), and interpretation (concise reason).
4. Optional reconsideration can specify a condition (plus optional at_unix or event_kind) for when to reconsider this appraisal, or null.
5. Do not choose actions, run tools, or draft replies here—only appraise what is happening right now."#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppraisedAxis {
    axis: String,
    value: f64,
    evidence: Vec<String>,
    interpretation: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconsiderationInput {
    condition: String,
    at_unix: Option<i64>,
    event_kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreDecisionPayload {
    kind: String,
    reason: String,
    features: Vec<AppraisedAxis>,
    reconsideration: Option<ReconsiderationInput>,
}

/// Parse a pre-decision appraisal response into its canonical Appraisal (or None for baseline).
pub(super) fn parse_response(bytes: &[u8]) -> Result<(Option<Appraisal>, String)> {
    let raw = crate::files::parse_json_unique(bytes)
        .map_err(|e| failure(format!("invalid pre-decision appraisal JSON: {e:?}")))?;
    let payload: PreDecisionPayload = serde_json::from_value(raw)?;
    if payload.reason.trim().is_empty() {
        return Err(failure("pre-decision appraisal needs a nonblank reason"));
    }
    match payload.kind.as_str() {
        "baseline" => Ok((None, payload.reason)),
        "appraise" => {
            let mut features = BTreeMap::new();
            for item in payload.features {
                if features.contains_key(&item.axis) {
                    return Err(failure(format!(
                        "duplicate appraisal axis '{}'",
                        item.axis
                    )));
                }
                features.insert(
                    item.axis,
                    FeatureValue {
                        value: Some(item.value),
                        evidence: item.evidence,
                        interpretation: item.interpretation,
                    },
                );
            }
            let reconsideration = payload.reconsideration.map(|r| AppraisalReconsideration {
                condition: r.condition,
                at_unix: r.at_unix,
                event_kind: r.event_kind,
            });
            Ok((
                Some(Appraisal {
                    features,
                    reconsideration,
                }),
                payload.reason,
            ))
        }
        other => Err(failure(format!("unknown pre-decision appraisal kind '{other}'"))),
    }
}

fn appraisal_schema(contract: &FeatureContract) -> Value {
    let axis_ids: Vec<&str> = contract.inputs.iter().map(|a| a.id.as_str()).collect();
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "kind": {"type": "string", "enum": ["appraise", "baseline"]},
            "reason": {"type": "string"},
            "features": {
                "type": "array",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "axis": {"type": "string", "enum": axis_ids},
                        "value": {"type": "number"},
                        "evidence": {"type": "array", "items": {"type": "string"}},
                        "interpretation": {"type": "string"}
                    },
                    "required": ["axis", "value", "evidence", "interpretation"]
                }
            },
            "reconsideration": {
                "anyOf": [
                    {"type": "null"},
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "condition": {"type": "string"},
                            "at_unix": {"type": ["integer", "null"]},
                            "event_kind": {"type": ["string", "null"]}
                        },
                        "required": ["condition", "at_unix", "event_kind"]
                    }
                ]
            }
        },
        "required": ["kind", "reason", "features", "reconsideration"]
    })
}

fn is_consequential_event(event: &Value, actor: &str) -> bool {
    let kind = event["kind"].as_str().unwrap_or("");
    let from = event["actor"].as_str().unwrap_or("");
    if from != actor
        && matches!(
            kind,
            "invitation"
                | "user_message"
                | "requirements_amended"
                | "message"
                | "reply"
                | "delivery"
                | "package_review"
                | "asset_feedback"
                | "human_request_progress"
                | "user_acceptance"
                | "contribution_proposal"
                | "handoff_offered"
                | "agreement_proposed"
                | "agreement_response"
                | "request_reply"
                | "request_delivery"
                | "request_declined"
                | "request_left"
        )
    {
        return true;
    }
    if kind == "model_changed" && from == actor {
        return true;
    }
    if kind == "tool_result" && from == actor {
        if let Some(body) = event.get("body") {
            let tool = body["tool"].as_str().unwrap_or("");
            if matches!(tool, "persona.assess" | "command.local" | "command.run" | "web.fetch") {
                return true;
            }
        }
    }
    false
}

fn is_major_external_shift(event: &Value, actor: &str) -> bool {
    let kind = event["kind"].as_str().unwrap_or("");
    let from = event["actor"].as_str().unwrap_or("");
    from != actor
        && matches!(
            kind,
            "user_message"
                | "requirements_amended"
                | "message"
                | "package_review"
                | "asset_feedback"
                | "human_request_progress"
                | "user_acceptance"
                | "handoff_offered"
                | "delivery"
        )
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated {} bytes]", &text[..end], text.len() - end)
}

fn compact_event(db: &Connection, event: &Value) -> Value {
    let mut body = event["body"].clone();
    if let Some(digest) = body["result"].as_str().and_then(|r| r.strip_prefix("object:")) {
        if let Ok(result) = store::object::<Value>(db, digest) {
            let serialized = serde_json::to_string(&result).unwrap_or_default();
            if serialized.len() > 1000 {
                body["result_preview"] = json!(truncate_utf8(&serialized, 1000));
            } else {
                body["result_summary"] = result;
            }
        }
    }
    let body_str = serde_json::to_string(&body).unwrap_or_default();
    let compact_body = if body_str.len() > 1600 {
        json!({"preview": truncate_utf8(&body_str, 1600)})
    } else {
        body
    };
    json!({
        "event": event["event"],
        "experience": event["experience"],
        "actor": event["actor"],
        "target": event["target"],
        "kind": event["kind"],
        "created": event["created"],
        "body": compact_body,
    })
}

fn collect_refs(value: &Value, refs: &mut BTreeSet<String>) {
    match value {
        Value::String(s)
            if s.starts_with("object:")
                || (s.contains(':')
                    && s.rsplit_once('@')
                        .is_some_and(|(_, r)| r.parse::<i64>().is_ok())) =>
        {
            refs.insert(s.clone());
        }
        Value::Array(items) => {
            for item in items {
                collect_refs(item, refs);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_refs(v, refs);
            }
        }
        _ => {}
    }
}

fn already_attempted(db: &Connection, work: &str, actor: &str, state_key: &str) -> Result<bool> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM invocations i JOIN objects o ON o.digest = i.snapshot
            WHERE i.work = ?1 AND i.actor = ?2
              AND json_extract(CAST(o.bytes AS TEXT), '$.purpose') = 'pre_decision_appraisal'
              AND json_extract(CAST(o.bytes AS TEXT), '$.state_key') = ?3
        )",
        params![work, actor, state_key],
        |r| r.get(0),
    )?;
    Ok(exists)
}

fn appraisal_provider_settings(base: &provider::DirectSettings) -> provider::DirectSettings {
    let use_low = matches!(
        base.mode,
        provider::AccessMode::ChatgptOAuth
            | provider::AccessMode::SiwcOAuth
            | provider::AccessMode::PlatformApiKey
    ) && matches!(base.effort.as_str(), "medium" | "high" | "xhigh")
        && (base.evidence.efforts.is_empty() || base.evidence.efforts.contains("low"));
    if use_low {
        base.selection(&base.model, "low")
            .unwrap_or_else(|_| base.clone())
    } else {
        base.clone()
    }
}

struct PreparedAppraisal {
    call_id: String,
    settings: provider::DirectSettings,
    request: provider::ProviderRequest,
    persona_rev: i64,
    part_rev: i64,
    work_handle: String,
    model_digest: String,
    supplied_refs: BTreeSet<String>,
}

fn prepare(
    store: &mut Store,
    work_id: &str,
    actor: &str,
    session: Option<&str>,
) -> Result<Option<PreparedAppraisal>> {
    store.transaction(|db| {
        if crate::process_control::signal().is_some()
            || super::live::finish_requested(db, session)?
            || store::stopped(db, work_id, actor)?.is_some()
        {
            return Ok(None);
        }
        let admission_paused: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM controls WHERE scope='admission' AND state!='running')",
            [],
            |r| r.get(0),
        )?;
        if admission_paused {
            return Ok(None);
        }
        if context::pending_context_recovery(db, work_id, actor)?.is_some() {
            return Ok(None);
        }
        let p_rec = store::required(db, "persona", actor)?;
        let persona: Persona = serde_json::from_value(p_rec.body.clone())?;
        let Some(model_digest) = persona.model.clone() else {
            return Ok(None);
        };
        let part_rec = store::required(db, "participation", &format!("{work_id}/{actor}"))?;
        let part: Participation = serde_json::from_value(part_rec.body.clone())?;
        if part.departure.is_some() || part.closed_by_activity.is_some() || part.declined {
            return Ok(None);
        }
        let work_rec = store::required(db, "work", work_id)?;
        let contract = FeatureContract::standard();
        let package = context::model(db, &persona)?;
        let sensitivities = package.appraisal_connections(&contract).map_err(failure)?;
        if sensitivities.is_empty() {
            return Ok(None);
        }

        let observed_at = now();
        let current_eval = character::contextual(
            db,
            &part,
            &work_rec.reference,
            Some(&model_digest),
            observed_at,
        )?;
        let has_valid_contextual = current_eval["outputs"].is_object();

        // Preserve a freshly chosen before_action pause so the persona receives its exact comparison.
        if has_valid_contextual && current_eval["provenance"]["method"] == "before_action" {
            let last_call: Option<String> = db
                .query_row(
                    "SELECT id FROM invocations WHERE work=?1 AND actor=?2 AND state='accepted' ORDER BY rowid DESC LIMIT 1",
                    params![work_id, actor],
                    |r| r.get(0),
                )
                .optional()?;
            if last_call.as_deref() == current_eval["selection"]["decision"].as_str() {
                return Ok(None);
            }
        }

        let events = store::events(db, work_id, actor, part.cursor)?;
        let latest_seq: i64 =
            db.query_row("SELECT COALESCE(MAX(seq),0) FROM events", [], |r| r.get(0))?;
        let origin_through = current_eval["provenance"]["input_through_event"]
            .as_i64()
            .unwrap_or(0);

        let needs_appraisal = if !has_valid_contextual {
            !part.accepted
                || part.pending_resume.is_some()
                || current_eval["status"] == "refresh_appraisal"
                || events.iter().any(|e| is_consequential_event(e, actor))
        } else {
            part.pending_resume.is_some()
                || events.iter().any(|e| {
                    e["event"].as_i64().unwrap_or(0) > origin_through
                        && is_major_external_shift(e, actor)
                })
        };

        if !needs_appraisal {
            return Ok(None);
        }

        let max_inbox_seq = events
            .iter()
            .filter_map(|e| e["event"].as_i64())
            .max()
            .unwrap_or(part.cursor);
        let state_key = format!(
            "{}:{}:{}:{}",
            work_rec.reference.handle(),
            part_rec.reference.revision,
            model_digest,
            max_inbox_seq
        );
        if already_attempted(db, work_id, actor, &state_key)? {
            return Ok(None);
        }

        let recent_observations: Vec<Value> = events
            .iter()
            .filter(|e| e["kind"] != "appraisal_selected" && e["body"]["bootstrap"] != true)
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|e| compact_event(db, e))
            .collect();

        let open_outcomes: Vec<Value> = store::in_work(db, "outcome", work_id)?
            .into_iter()
            .filter(|r| r.body["state"] != "claimed_complete")
            .take(8)
            .map(|r| {
                json!({
                    "reference": r.reference.handle(),
                    "owner": r.body["owner"],
                    "state": r.body["state"],
                    "description": truncate_utf8(r.body["description"].as_str().unwrap_or(""), 240),
                    "remaining": r.body["remaining"],
                })
            })
            .collect();

        let mut earlier_operator = Vec::new();
        for target in super::experience::reply_targets(db, actor, work_id)? {
            if target["kind"] == "user_message" {
                if let Some(r) = target["experience"].as_str() {
                    for rec in super::experience::operator_turn(db, actor, work_id, r)? {
                        earlier_operator.push(json!({
                            "reference": rec["reference"],
                            "actor": rec["actor"],
                            "text": truncate_utf8(rec["body"]["text"].as_str().unwrap_or(""), 1200),
                        }));
                    }
                }
            }
        }

        let previous_appraisal = if current_eval["appraisal"]["features"].is_object() {
            current_eval["appraisal"].clone()
        } else {
            Value::Null
        };

        let mut payload = json!({
            "identity": {
                "id": actor,
                "label": persona.label,
                "epoch": persona.epoch,
                "active_model": model_digest,
            },
            "your_model_sensitivities": sensitivities,
            "input_axes": contract.inputs,
            "work": {
                "reference": work_rec.reference.handle(),
                "kind": work_rec.body["kind"],
                "original_need": truncate_utf8(work_rec.body["original_need"].as_str().unwrap_or(""), 2000),
                "amendments": work_rec.body["amendments"],
            },
            "participation": {
                "accepted": part.accepted,
                "commitment": context::commitment(db, work_id, actor)?,
                "continuation": part.continuation,
                "pending_resume": part.pending_resume,
                "last_judgment": part.last_judgment,
            },
            "recent_observations": recent_observations,
            "open_outcomes": open_outcomes,
        });
        if !earlier_operator.is_empty() {
            payload["earlier_operator_messages"] = json!(earlier_operator);
        }
        if !previous_appraisal.is_null() {
            payload["previous_appraisal"] = previous_appraisal;
        }

        let mut supplied_refs = BTreeSet::new();
        collect_refs(&payload, &mut supplied_refs);

        let call_id = id("appr")?;
        let prefix = format!("{APPRAISAL_INSTRUCTIONS}\n");
        let prompt = format!("{prefix}{}", serde_json::to_string(&payload)?);
        let schema = appraisal_schema(&contract);
        let settings = appraisal_provider_settings(&persona.provider);

        let snapshot_obj = json!({
            "purpose": "pre_decision_appraisal",
            "state_key": state_key,
            "work": work_id,
            "work_reference": work_rec.reference.handle(),
            "actor": actor,
            "persona_revision": p_rec.reference.revision,
            "participation_revision": part_rec.reference.revision,
            "model": model_digest,
            "epoch": persona.epoch,
            "cursor": part.cursor,
            "observation_through": latest_seq,
            "data": payload,
            "prompt": prompt,
        });
        let snap_digest = store::put(db, &snapshot_obj)?;
        db.execute(
            "INSERT INTO invocations VALUES(?1,?2,?3,'probe_prepared',?4,NULL,NULL,?5,?5)",
            params![call_id, work_id, actor, snap_digest, observed_at],
        )?;

        Ok(Some(PreparedAppraisal {
            call_id: call_id.clone(),
            settings,
            request: provider::ProviderRequest {
                prompt,
                reusable_prefix_bytes: Some(prefix.len()),
                input_history: None,
                images: vec![],
                output_schema: schema,
                invocation_id: call_id,
            },
            persona_rev: p_rec.reference.revision,
            part_rev: part_rec.reference.revision,
            work_handle: work_rec.reference.handle(),
            model_digest,
            supplied_refs,
        }))
    })
}

/// Verify authority for an in-flight pre-decision appraisal before provider dispatch.
pub(super) fn check_authority(db: &Connection, prepared: &Value) -> Result<()> {
    let work = prepared["work"]
        .as_str()
        .ok_or_else(|| failure("Pre-decision appraisal lacks work"))?;
    let actor = prepared["actor"]
        .as_str()
        .ok_or_else(|| failure("Pre-decision appraisal lacks actor"))?;
    let p_rev = prepared["persona_revision"]
        .as_i64()
        .ok_or_else(|| failure("Pre-decision appraisal lacks persona revision"))?;
    let part_rev = prepared["participation_revision"]
        .as_i64()
        .ok_or_else(|| failure("Pre-decision appraisal lacks participation revision"))?;
    let work_ref = prepared["work_reference"]
        .as_str()
        .ok_or_else(|| failure("Pre-decision appraisal lacks work reference"))?;
    if store::required(db, "persona", actor)?.reference.revision != p_rev
        || store::required(db, "participation", &format!("{work}/{actor}"))?
            .reference
            .revision
            != part_rev
        || store::required(db, "work", work)?.reference.handle() != work_ref
    {
        return Err(failure("Authority changed before pre-decision appraisal dispatch"));
    }
    Ok(())
}

/// Run a lightweight persona-authored pre-decision appraisal when a consequential
/// situational change arrived and the persona's own model has contextual weights.
pub(super) async fn maybe_appraise(
    root: &Path,
    work_id: &str,
    actor: &str,
    session: Option<&str>,
) -> Result<()> {
    let mut store = Store::open(root)?;
    let Some(prepared) = prepare(&mut store, work_id, actor, session)? else {
        return Ok(());
    };
    let output = match runner::invoke(
        root,
        work_id,
        actor,
        prepared.settings,
        prepared.request,
        true,
    )
    .await
    {
        Ok(out) => out,
        Err(err) => {
            let _ = store.transaction(|db| {
                db.execute(
                    "UPDATE invocations SET state=CASE state WHEN 'probe_prepared' THEN 'abandoned_preparation' ELSE state END, updated=?2 WHERE id=?1",
                    params![prepared.call_id, now()],
                )?;
                Ok(())
            });
            return Err(err);
        }
    };

    let (maybe_appraisal, reason) = match parse_response(output.response.as_bytes()) {
        Ok(parsed) => parsed,
        Err(err) => {
            let _ = store.transaction(|db| {
                db.execute(
                    "UPDATE invocations SET state='probe_invalid', updated=?2 WHERE id=?1 AND state='probe_complete'",
                    params![prepared.call_id, now()],
                )?;
                Ok(())
            });
            return Err(err);
        }
    };

    let contract = FeatureContract::standard();
    let commit = store.transaction(|db| {
        if store::stopped(db, work_id, actor)?.is_some() {
            return Ok(());
        }
        let p_rec = store::required(db, "persona", actor)?;
        let persona: Persona = serde_json::from_value(p_rec.body.clone())?;
        let part_rec = store::required(db, "participation", &format!("{work_id}/{actor}"))?;
        let mut part: Participation = serde_json::from_value(part_rec.body.clone())?;
        let work_rec = store::required(db, "work", work_id)?;
        if p_rec.reference.revision != prepared.persona_rev
            || part_rec.reference.revision != prepared.part_rev
            || work_rec.reference.handle() != prepared.work_handle
            || persona.model.as_deref() != Some(prepared.model_digest.as_str())
        {
            return Ok(());
        }
        match maybe_appraisal {
            None => {
                part.appraisal_use = None;
                store::write(
                    db,
                    "participation",
                    &part_rec.reference.id,
                    part_rec.reference.revision,
                    &part,
                    Some(&prepared.call_id),
                )?;
                Ok(())
            }
            Some(appraisal) => {
                if appraisal.features.is_empty() {
                    return Err(failure("pre-decision appraisal had no known features"));
                }
                appraisal.validate(&contract).map_err(failure)?;
                for (axis, feature) in &appraisal.features {
                    if feature.evidence.is_empty()
                        || feature
                            .evidence
                            .iter()
                            .any(|r| !prepared.supplied_refs.contains(r))
                    {
                        return Err(failure(format!(
                            "pre-decision appraisal axis '{axis}' cited an unsupplied reference"
                        )));
                    }
                    super::operations::check_references(db, &feature.evidence)?;
                }
                let result = super::operations::record_appraisal(db, &persona, &mut part, &appraisal)?;
                let eval_ref = part
                    .last_evaluation
                    .clone()
                    .ok_or_else(|| failure("Missing evaluation after pre-decision appraisal"))?;
                part.appraisal_use = Some(AppraisalUse {
                    evaluation: eval_ref.clone(),
                    work_version: work_rec.reference.handle(),
                    model: prepared.model_digest.clone(),
                    decision: prepared.call_id.clone(),
                    reason: reason.clone(),
                    route_dependencies: vec![],
                });
                let result_digest = store::put(db, &result)?;
                store::write(
                    db,
                    "participation",
                    &part_rec.reference.id,
                    part_rec.reference.revision,
                    &part,
                    Some(&prepared.call_id),
                )?;
                store::event(
                    db,
                    work_id,
                    actor,
                    actor,
                    "appraisal_selected",
                    &json!({
                        "method": "pre_decision_appraisal",
                        "result": format!("object:{result_digest}"),
                        "reason": reason,
                    }),
                    Some(&prepared.call_id),
                )?;
                eprintln!(
                    "{}",
                    json!({
                        "event": "pre_decision_appraisal_applied",
                        "actor": actor,
                        "work": work_id,
                        "invocation": prepared.call_id,
                        "features": appraisal.features.keys().collect::<Vec<_>>(),
                        "evaluation": eval_ref,
                    })
                );
                Ok(())
            }
        }
    });
    if let Err(err) = commit {
        let _ = store.transaction(|db| {
            db.execute(
                "UPDATE invocations SET state='probe_invalid', updated=?2 WHERE id=?1 AND state='probe_complete'",
                params![prepared.call_id, now()],
            )?;
            Ok(())
        });
        return Err(err);
    }
    Ok(())
}
