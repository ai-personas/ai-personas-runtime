//! Evidence for reconsidering a voluntary wait. This is request context, not
//! a scheduler signal, inferred emotion, or host decision about feasibility.
use super::Snapshot;
use crate::neural::{
    experience,
    protocol::{Continuation, Judgment, Participation},
    Result,
};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

pub(super) fn frame(db: &Connection, part: &Participation, data: &Value) -> Result<Option<Value>> {
    let unfinished = part.last_judgment.as_ref().is_some_and(|j| {
        !j.remaining.is_empty()
            || matches!(
                j.status,
                Judgment::Ongoing | Judgment::Partial | Judgment::Blocked
            )
    });
    if !matches!(part.continuation, Continuation::Wait { .. })
        || !part.accepted
        || !unfinished
        || data["work"]["record"]["kind"] != "task"
        || !data["context_recovery"].is_null()
        || !data["identity"]["active_model"].is_string()
    {
        return Ok(None);
    }

    // The roster already supplies outgoing desk reports. The reply index, in
    // contrast, supplies addresses only. Restore the latest *incoming words*
    // from those human correspondents, only to their intended recipient. No
    // linked files, peer inboxes, superseded thread or old activity are read.
    let mut messages = Vec::new();
    for target in data["reply_targets"].as_array().into_iter().flatten() {
        let Some(r) = target["experience"]
            .as_str()
            .filter(|_| target["kind"] == "user_message")
        else {
            continue;
        };
        if data["new_events"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["experience"] == r)
        {
            continue;
        }
        let event = experience::read(db, Some(&part.persona), r)?;
        let record = &event["record"];
        if addressed(record, &part.persona, &part.work, r) {
            messages.push(record.clone());
        }
    }

    let contextual = &data["last_contextual_evaluation"];
    let (basis, evaluation) = if contextual["outputs"].is_object() {
        ("contextual", contextual)
    } else {
        ("baseline", &data["baseline_character"])
    };
    // Show paths of *this* active package, not an OCEAN lookup table or a
    // threshold that makes every persona persistent. Unknown is not low.
    let mut inputs = Map::new();
    for (axis, paths) in data["identity"]["appraisal_structure"]["input_to_outputs"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if paths
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p == "persistence" || p == "initiative")
        {
            inputs.insert(
                axis.clone(),
                evaluation["appraisal"]["features"][axis]["value"].clone(),
            );
        }
    }
    Ok(Some(json!({
        "basis":basis, "evaluation":evaluation["reference"],
        "persistence":evaluation["outputs"]["persistence"], "initiative":evaluation["outputs"]["initiative"],
        "connected_inputs_null_if_unknown":inputs, "earlier_operator_messages":messages,
        "scope":"Reconsider the unfinished task, not just the last impediment. Compare a specific independent avenue you could pursue now with the dependency you previously waited for. Would it advance the original need or only repeat work? A missing final proof does not prevent all research or reversible work. A peer's wait, your previous desk report and an outside request are not promises that someone else will do it. Earlier operator messages are history, not new arrivals or amendments."
    })))
}

fn addressed(record: &Value, actor: &str, work: &str, reference: &str) -> bool {
    record["reference"] == reference
        && record["kind"] == "user_message"
        && record["work"] == work
        && (record["target"] == actor || record["target"] == "*")
        && record["invocation"].is_null()
        && record["source"].is_string()
        && record["body"].is_object()
}

/// A resupplied envelope, not a fresh inbox event or a read of any attached
/// document. A mere reply address is deliberately insufficient here.
pub(in crate::neural) fn operator_observation<'a>(s: &'a Snapshot, r: &str) -> Option<&'a Value> {
    if !s.data["context_recovery"].is_null() {
        return None;
    }
    s.data["decision_continuity"]["reconsider_wait"]["earlier_operator_messages"]
        .as_array()?
        .iter()
        .find(|record| addressed(record, &s.actor, &s.work, r))
}
