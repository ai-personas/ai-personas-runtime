//! Addressed work history for the owner's unfinished choice, whether ready
//! or reconsidering a wait. Never a trait filter or a scheduler signal.
use super::Snapshot;
use crate::neural::{
    experience,
    protocol::{Continuation, Judgment, Participation},
    Result,
};
use rusqlite::Connection;
use serde_json::{json, Value};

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
    // contrast, supplies addresses only. Restore the incoming operator turn,
    // not just its last sentence, and only to its intended recipient.
    let mut messages = Vec::new();
    for target in data["reply_targets"].as_array().into_iter().flatten() {
        let Some(r) = target["experience"]
            .as_str()
            .filter(|_| target["kind"] == "user_message")
        else {
            continue;
        };
        for record in experience::operator_turn(db, &part.persona, &part.work, r)? {
            if !data["new_events"].as_array().into_iter().flatten().any(|e| e["experience"] == record["reference"]) {
                messages.push(record);
            }
        }
    }

    // This is work history. The owner’s complete numerical evaluation has its
    // own place in the input; don't select traits or prescribe a method here.
    Ok(Some(json!({"from_continuation":from, "earlier_operator_messages":messages})))
}

fn addressed(record: &Value, actor: &str, work: &str) -> bool {
    record["kind"] == "user_message"
        && record["work"] == work
        && (record["target"] == actor || record["target"] == "*")
        && record["invocation"].is_null()
        && record["source"].is_string()
        && record["body"].is_object()
}

/// A resupplied envelope, not a fresh inbox event or a read of any attached
/// document. A mere reply address is deliberately insufficient here.
pub(in crate::neural) fn operator_messages(s: &Snapshot) -> impl Iterator<Item = (&str, &Value)> {
    let continuity = &s.data["decision_continuity"];
    // Historical receipts bind the old wait-only frame under its original name.
    continuity.get("unfinished_choice").or_else(|| continuity.get("reconsider_wait"))
        .and_then(|frame| frame["earlier_operator_messages"].as_array()).into_iter().flatten()
        .filter(move |record| s.data["context_recovery"].is_null() && addressed(record, &s.actor, &s.work))
        .filter_map(|record| Some((record["reference"].as_str()?, record)))
}

pub(in crate::neural) fn operator_observation<'a>(s: &'a Snapshot, r: &str) -> Option<&'a Value> {
    operator_messages(s).find_map(|(address, record)| (address == r).then_some(record))
}
