//! Replay the owner's options and their grounds, not the original package's
//! forecasts or the answer. A citation is not an instruction to read the file.
use crate::neural::{
    character_paths, development::deliberation, provider_evidence::Accepted, Result,
};
use crate::persona_model::Appraisal;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Serialize)]
pub(super) struct Route {
    pub option: usize,
    pub appraisal: Appraisal,
}

#[derive(Default)]
pub(super) struct Pause {
    pub routes: Vec<Route>,
    pub resources: Vec<Value>,
}

pub(super) fn project(
    db: &Connection,
    accepted: &Accepted,
    situation: &mut Value,
) -> Result<Pause> {
    let s = &accepted.snapshot;
    let continuity = &s.data["decision_continuity"];
    let previous = &continuity["previous_work_decision"];
    // A reminder about a prior choice isn't a live set of conditional inputs.
    // Do not fill in values the historical participant was not shown.
    for key in ["comparison_then", "options_before_wait"] {
        if let Some(view) = previous.get(key) {
            situation["previous_comparison"] =
                json!({"decision":previous["experience"],"as_shown":view});
            break;
        }
    }
    let Some(source) = character_paths::verified_pause_source(db, accepted)? else {
        return Ok(Pause::default());
    };
    let frame = &continuity["before_action"];
    let mut view = json!({"pause":source,"owner":s.actor,"reason":frame["reason"],"alternatives":frame["alternatives"],
        "scope":"Options you considered, not a prescribed shortlist. Option numbers start at 1. Any option_inclinations are tendencies on your appraisal of that option, not a ranking or a choice."});
    if frame["alternatives"].as_array().is_some_and(Vec::is_empty) {
        view["scope"] = json!("You paused on the observation without naming any options. What to do is still your choice.");
    }
    let mut routes = Vec::new();
    for row in frame["route_responses"].as_array().into_iter().flatten() {
        routes.push(Route {
            option: serde_json::from_value(row["option"].clone())?,
            appraisal: serde_json::from_value(row["appraisal"].clone())?,
        });
    }
    if !routes.is_empty() {
        view["route_appraisals"] = json!(routes);
    }
    let observations: Vec<_> = frame["evidence_then"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let mut item = json!({"experience":e["experience"],"observation":e["observation"]});
            if let Some(action) = e.get("action_before_observation") {
                // What the owner had judged and done *before* this return, not
                // the character it used then or the later decision considering it.
                let mut earlier = json!({});
                for key in [
                    "decision",
                    "owner",
                    "work",
                    "relation",
                    "performed",
                    "judgment_before",
                    "outcome",
                    "return_kind",
                ] {
                    if let Some(v) = action.get(key) {
                        earlier[key] = v.clone();
                    }
                }
                item["earlier_action"] = earlier;
            }
            item
        })
        .collect();
    if !observations.is_empty() {
        view["observations_at_pause"] = json!(observations);
    }
    for key in [
        "work_views_then",
        "peer_reports_then",
        "selected_text_for_next_choice",
        "reselected_images",
    ] {
        if let Some(shown) = frame.get(key) {
            view[key] = shown.clone();
        }
    }
    let resources = deliberation::carried_reads(db, &s.data, frame)?;
    situation["before_action"] = view;
    Ok(Pause { routes, resources })
}

/// References to actual envelopes, not everything mentioned within a report,
/// a previous comparison or an interpretation. A performed action on a return
/// can be cited together with that return, not as a read of the decision.
pub(super) fn grounded(view: &Value, reference: &str, cited: &[String]) -> bool {
    if [
        ("work_views_then", "reference"),
        ("peer_reports_then", "reference"),
    ]
    .iter()
    .any(|(field, id)| {
        view[*field]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| v[*id] == reference)
    }) {
        return true;
    }
    view["observations_at_pause"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|v| {
            v["experience"] == reference
                || (v["earlier_action"]["decision"] == reference
                    && v["experience"]
                        .as_str()
                        .is_some_and(|e| cited.iter().any(|r| r == e)))
        })
}
