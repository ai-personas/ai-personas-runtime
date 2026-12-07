//! The owner's earlier choices and addressed work history. Not current
//! appraisal, a trait filter or a scheduler signal.
use super::Snapshot;
use crate::neural::{
    experience,
    protocol::{Continuation, Judgment, Participation},
    Result,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

/// Only the owner's known input values, not the evidence bodies, interpretations
/// or numerical outputs from the old request. An explicit zero is still known.
fn known_values(appraisal: &Value) -> Value {
    let known = appraisal["features"].as_object().into_iter().flatten().filter_map(|(id, f)| {
        let value = f.get("value").filter(|v| v.is_number())?;
        Some((id.clone(), value.clone()))
    });
    Value::Object(known.collect())
}

/// Summarize just the immediately preceding comparison, irrespective of how
/// the owner continued. An unverifiable optional memory must neither invent a
/// forecast nor prevent the current participant from deciding.
pub(super) fn comparison_then(db: &Connection, owner: &str, work: &str, call: &str) -> Value {
    let Ok(Some((source, accepted))) = crate::neural::character_paths::received_pause(db, owner, work, call)
    else {
        return json!({"available":false,"reason":"The earlier comparison could not be verified."});
    };
    let data = &accepted.snapshot.data;
    let frame = &data["decision_continuity"]["before_action"];
    let mut history = json!({
        "pause": source, "alternatives": frame["alternatives"],
        "shared_values": known_values(&data["last_contextual_evaluation"]["appraisal"]),
        "continuation": accepted.response["continuation"]["kind"],
        "scope": "Options you considered then, not a limit on your choices now. Values are your earlier appraisals, not current facts, inclinations or a ranking. Omitted inputs were unknown. Each route refers to its numbered alternative (starting at 1)."
    });
    if frame["alternatives"].as_array().is_some_and(Vec::is_empty) {
        history["scope"] = json!("You named no options at that pause. Values are your earlier appraisal, not current facts or inclinations. Omitted inputs were unknown.");
    }
    if let Some(routes) = frame["route_responses"].as_array() {
        let values: Vec<_> = routes.iter().map(|r| {
            json!({"option": r["option"], "values": known_values(&r["appraisal"])})
        }).collect();
        history["route_values"] = Value::Array(values);
    }
    history
}

pub(super) fn frame(db: &Connection, part: &Participation, data: &Value) -> Result<Option<Value>> {
    let from = match part.continuation {
        Continuation::Ready { .. } => "ready",
        Continuation::Wait { .. } => "wait",
        Continuation::Stop { .. } if part.pending_resume.is_some() => "stop_resumed",
        Continuation::Stop { .. } => return Ok(None),
    };
    let deliveries = data["deliveries"].as_array();
    let has_current_claimed_complete_delivery = deliveries
        .into_iter()
        .flatten()
        .any(|d| {
            d["scope"] == "claimed_complete"
                && d["review"]["accepted"].as_bool() != Some(false)
                && d["mandate"]["same_revision"].as_bool() != Some(false)
        });
    let has_accepted_complete_delivery = deliveries
        .into_iter()
        .flatten()
        .any(|d| {
            d["scope"] == "claimed_complete"
                && d["review"]["accepted"] == true
                && d["mandate"]["same_revision"].as_bool() != Some(false)
        });
    // Keep unfinished-need framing active across narrow subtask checkpoints
    // until a current, unrejected claimed_complete delivery exists for the work.
    let unfinished = !has_current_claimed_complete_delivery
        || part.last_judgment.as_ref().is_some_and(|j| {
            !j.remaining.is_empty()
                || matches!(
                    j.status,
                    Judgment::Ongoing | Judgment::Partial | Judgment::Blocked
                )
        })
        || (part.pending_resume.is_some() && !has_accepted_complete_delivery);
    // An individual judgment of sufficiency can coexist with unfinished shared
    // outcomes. Use their visible, authored states; don't infer feasibility.
    let outstanding = data["outcomes"].as_array().into_iter().flatten().any(|v| {
        let state = v["state"].as_str().or(v["record"]["state"].as_str());
        let has_remaining = v["remaining"]
            .as_array()
            .or_else(|| v["record"]["remaining"].as_array())
            .is_some_and(|items| !items.is_empty());
        state.is_some_and(|s| s != "withdrawn" && (s != "claimed_complete" || has_remaining))
    });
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
    let latest_own_user_reply_seq: i64 = db.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM events
         WHERE work=?1 AND actor=?2 AND target='user' AND kind IN ('reply','message')",
        params![part.work, part.persona],
        |r| r.get(0),
    )?;
    let mut messages = Vec::new();
    for target in data["reply_targets"].as_array().into_iter().flatten() {
        let Some(r) = target["experience"]
            .as_str()
            .filter(|_| matches!(target["kind"].as_str(), Some("user_message" | "explicit_resume")))
        else {
            continue;
        };
        for mut record in experience::operator_turn(db, &part.persona, &part.work, r)? {
            if !data["new_events"].as_array().into_iter().flatten().any(|e| e["experience"] == record["reference"]) {
                let op_seq = record["reference"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("experience:event-"))
                    .and_then(|s| s.strip_suffix("@1"))
                    .and_then(|s| s.parse::<i64>().ok());
                record["already_replied_by_you"] =
                    json!(op_seq.is_some_and(|seq| latest_own_user_reply_seq > seq));
                messages.push(record);
            }
        }
    }

    // This is work history. The owner’s complete numerical evaluation has its
    // own place in the input; don't select traits or prescribe a method here.
    Ok(Some(json!({"from_continuation":from, "earlier_operator_messages":messages})))
}

fn addressed(record: &Value, actor: &str, work: &str) -> bool {
    matches!(record["kind"].as_str(), Some("user_message" | "explicit_resume"))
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
