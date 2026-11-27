//! A character-grounded choice of approach on unfinished work, before entering
//! a wait as well as when reconsidering one. Never a scheduler signal.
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
    // An individual judgment of sufficiency can coexist with unfinished shared
    // outcomes. Use their visible, authored states; don't infer feasibility.
    let outstanding = data["outcomes"].as_array().into_iter().flatten().any(|v| {
        v["state"].as_str().or(v["record"]["state"].as_str()).is_some_and(|s| s != "claimed_complete")
    });
    let from = match part.continuation {
        Continuation::Ready { .. } => "ready", Continuation::Wait { .. } => "wait", Continuation::Stop { .. } => return Ok(None),
    };
    if !part.accepted || part.declined || part.departure.is_some() || part.closed_by_activity.is_some()
        || !(unfinished || outstanding)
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
        (if contextual["shared_input"] == "all_unknown" { "baseline" } else { "contextual" }, contextual)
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
            .any(|p| p == "exploration" || p == "persistence" || p == "initiative")
        {
            inputs.insert(
                axis.clone(),
                evaluation["appraisal"]["features"][axis]["value"].clone(),
            );
        }
    }
    Ok(Some(json!({
        "from_continuation":from, "basis":basis, "evaluation":evaluation["reference"],
        "exploration":evaluation["outputs"]["exploration"], "persistence":evaluation["outputs"]["persistence"], "initiative":evaluation["outputs"]["initiative"],
        "connected_inputs_null_if_unknown":inputs, "earlier_operator_messages":messages,
        "scope":"Use your own inclinations when GENERATING options, not only after deciding what is feasible. What did the last result rule out, specifically? Distinguish repeating that tactic, trying a materially different approach with a checkable result, and waiting for an actual dependency. Look back at the original need and addressed directions for a lead your last attempt did not test. If one is worth pursuing, take a concrete step yourself. If the comparison turns on the route, before_action can calculate your model on each option separately. You can decline a route or wait; don't invent busywork, evidence, authority or a promise from a peer. Earlier messages are history, not fresh arrivals."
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
    let continuity = &s.data["decision_continuity"];
    // Historical receipts bind the old wait-only frame under its original name.
    let frame = continuity.get("unfinished_choice").or_else(|| continuity.get("reconsider_wait"))?;
    frame["earlier_operator_messages"].as_array()?
        .iter()
        .find(|record| addressed(record, &s.actor, &s.work, r))
}
