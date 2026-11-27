//! A wait on unfinished work is a choice about the goal, not just its latest
//! tactic. Record that choice on the original response, before any effects.
use super::{
    context::{self, Snapshot},
    development, failure, human_requests,
    protocol::{Continuation, DecisionV4, IndependentWork, Judgment},
    Result,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Rule {
    Required,
    IfJudgingWorkUnfinished,
}

impl Rule {
    pub(super) fn for_input(data: &Value) -> Option<Self> {
        let part = &data["participation"];
        if !data["identity"]["active_model"].is_string()
            || !data["context_recovery"].is_null()
            || data["work"]["record"]["kind"] != "task"
            || data["work"]["record"]["phase"] != "open"
            || part["accepted"] != true
            || part["declined"] != false
            || !part["departure"].is_null()
            || !part["closed_by_activity"].is_null()
            || !matches!(
                part["continuation"]["kind"].as_str(),
                Some("ready" | "wait")
            )
        {
            return None;
        }
        Some(
            if data["decision_continuity"]["unfinished_choice"].is_object() {
                Self::Required
            } else {
                // A persona can discover a blocker on its *first* ordinary turn.
                Self::IfJudgingWorkUnfinished
            },
        )
    }

    pub(super) fn schema(self) -> Value {
        let mut when = json!({"continuation":{"properties":{"kind":{"const":"wait"}}}});
        if let Self::IfJudgingWorkUnfinished = self {
            when["work"] = json!({"anyOf":[
                {"properties":{"status":{"enum":["ongoing","partial","blocked"]}}},
                {"properties":{"remaining":{"minItems":1}}}
            ]});
        }
        json!({"if":{"properties":when},"then":{"required":["work_choice"],"properties":{"work_choice":{"type":"object"}}}})
    }

    fn needs_choice(self, decision: &DecisionV4) -> bool {
        matches!(decision.continuation, Continuation::Wait { .. })
            && (matches!(self, Self::Required)
                || !decision.work.remaining.is_empty()
                || matches!(
                    decision.work.status,
                    Judgment::Ongoing | Judgment::Partial | Judgment::Blocked
                ))
    }
}

/// Bind the scope of a judgment, not the truth of its interpretation. Only an
/// actual top-level observation qualifies, not every nested supplied_reference.
fn basis(db: &Connection, s: &Snapshot, r: &str) -> bool {
    if !s.supplied_references.iter().any(|x| x == r) {
        return false;
    }
    let d = &s.data;
    if d["work"]["reference"] == r
        || ["outcomes", "deliveries", "open_human_requests"]
            .iter()
            .any(|k| {
                d[*k]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|v| v["reference"] == r)
            })
        || d["outside_steps"]["followed_editions"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| v["current"]["reference"] == r)
        || d["outside_steps"]["unchanged_followed"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| v["reference"] == r)
    {
        return true;
    }
    if r.starts_with("human_request:")
        && d["new_events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e["kind"] == "tool_result" && e["body"]["tool"] == "human.requests")
            .filter_map(|e| human_requests::entries_at_lookup(&s.work, &e["supplied_result"]))
            .flatten()
            .any(|v| v["reference"] == r)
    {
        return true;
    }
    if r.starts_with("experience:") {
        return development::experience_basis(s, r).is_some();
    }
    let own = &d["latest_user_communication"];
    if (own["author"] == s.actor && own["reference"] == r && own["record"]["text"].is_string())
        || context::roster::shown(db, s, r).is_some()
    {
        return true;
    }
    context::supplied_resources(d).iter().any(|item| {
        let v = item.value;
        v["reference"] == r
            && (v["text"].is_string()
                || v["record"].is_object()
                || v["image_blob"]
                    .as_str()
                    .is_some_and(|b| s.image_blobs.iter().any(|(shown, _)| shown == b)))
    })
}

pub(super) fn validate(db: &Connection, s: &Snapshot, decision: &DecisionV4) -> Result<()> {
    // Enforce the contract actually supplied. Never impose today's rule on a
    // retained response to the old schema, or reopen an accepted wait.
    let Some(offered) = s.data["decision_continuity"].get("work_choice_on_wait") else {
        return if decision.work_choice.is_none() {
            Ok(())
        } else {
            Err(failure(
                "work_choice is for ordinary accepted task decisions with work_choice_on_wait",
            ))
        };
    };
    let rule: Rule = serde_json::from_value(offered.clone())?;
    let Some(choice) = &decision.work_choice else {
        return if rule.needs_choice(decision) {
            Err(failure("For this unfinished wait, give work_choice {open_result, basis, independent}. Separate the pending result from any avenue you could investigate without it. Defer a named route with a reason, or give none_identified and why; waiting is valid."))
        } else {
            Ok(())
        };
    };
    if choice.open_result.trim().is_empty() || !basis(db, s, &choice.basis) {
        return Err(failure("Identify the open part of the requested result and give work_choice.basis as an exact observation from THIS input (e.g. work.reference for the mandate, a supplied outcome view, or new_events[].experience for an actual return). A citation inside a note is not a read."));
    }
    let valid = match &choice.independent {
        IndependentWork::Pursue { action } => {
            if !matches!(decision.continuation, Continuation::Ready { .. }) {
                return Err(failure("If you choose independent work to pursue next, stay ready. To wait instead, record why you defer that avenue or see no useful independent step."));
            }
            !action.trim().is_empty()
        }
        IndependentWork::Defer { action, reason } => {
            !action.trim().is_empty() && !reason.trim().is_empty()
        }
        IndependentWork::NoneIdentified { reason } => !reason.trim().is_empty(),
    };
    if !valid {
        return Err(failure(
            "Use your own nonblank action and/or reason for this independent-work choice",
        ));
    }
    Ok(())
}
