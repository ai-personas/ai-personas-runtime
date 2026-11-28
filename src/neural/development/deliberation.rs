//! A new appraisal can precede the act it is meant to inform. Only carry
//! evidence the owner actually used on the first call, for one fresh choice.
use crate::{
    neural::{
        context::Snapshot,
        failure,
        protocol::{Alternative, AppraisalChoice, ContextResource, Persona},
        provider_evidence, Result,
    },
    persona_model::{Appraisal, FeatureContract},
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::BTreeSet;
mod actions;
mod images;
mod text;

pub(in crate::neural) struct Grounds {
    pub(in crate::neural) events: Vec<Value>,
    work_views: Vec<Value>,
    pub(in crate::neural) peer_reports: Vec<Value>,
    pub(in crate::neural) text: Vec<text::TextRange>,
    pub(in crate::neural) images: Vec<images::Selection>,
}

pub(in crate::neural) struct Comparison {
    pub grounds: Grounds,
    pub routes: Vec<Value>,
    pub dependencies: Vec<String>,
}

/// One common situation and, optionally, the owner's independently grounded
/// interpretation of pursuing individual routes. Never install a conditional
/// forecast as the participation's current evaluation or choose the largest output.
/// Used both at adoption and to reconstruct exactly what reached the fresh call.
pub(in crate::neural) fn comparison(
    db: &Connection, s: &Snapshot, common: &Appraisal, alternatives: &[Alternative], next: &[ContextResource],
) -> Result<Comparison> {
    // Reconstruct retained comparisons against the contract the owner saw.
    if s.development_version < 11 && alternatives.len() != 2 {
        return Err(failure("This input required exactly two alternatives before acting"));
    }
    if s.development_version < 17 && alternatives.len() < 2 {
        return Err(failure("This input required at least two alternatives before acting"));
    }
    let mut names = BTreeSet::new();
    if alternatives.iter().any(|a| {
        let name = a.action().trim(); name.is_empty() || !names.insert(name)
    }) {
        return Err(failure("Each option you name must be distinct and nonblank"));
    }
    let mut appraisals = vec![common];
    let mut routes = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut package = None;
    let contract = FeatureContract::standard();
    for (index, option) in alternatives.iter().enumerate() {
        let Alternative::Scoped { appraisal, .. } = option else { continue };
        if s.development_version < 11 || appraisal.reconsideration.is_some() {
            return Err(failure("A route appraisal is conditional for a single fresh choice; put expiry on the shared appraisal instead"));
        }
        if appraisal.features.values().any(|f| f.value.is_none() && !f.evidence.is_empty()) {
            return Err(failure("For an unknown route feature omit its evidence or omit the feature"));
        }
        crate::neural::operations::check_appraisal_input(db, s, appraisal)?;
        for r in appraisal.features.values().flat_map(|f| &f.evidence) {
            if !r.starts_with("object:") && !r.starts_with("experience:") { dependencies.insert(r.clone()); }
        }
        let model = match &package {
            Some(model) => model,
            None => package.insert(crate::neural::character_paths::package(db,
                s.model.as_deref().ok_or_else(|| failure("Missing route appraisal owner model"))?, &s.actor)?),
        };
        let result = model.evaluate(&contract, appraisal).map_err(failure)?;
        routes.push(json!({"option":index+1,"action":option.action(),"appraisal":appraisal,"inclinations":result.inclinations()}));
        appraisals.push(appraisal);
    }
    // The routes may have known features even when no feature is common to
    // all of them. Do not require an invented global value to get their outputs.
    if !routes.is_empty() && common.features.is_empty() {
        crate::neural::operations::check_appraisal(db, common)?;
    } else {
        crate::neural::operations::check_appraisal_input(db, s, common)?;
    }
    let grounds = evidence(db, s, &appraisals, next)?;
    Ok(Comparison { grounds, routes, dependencies: dependencies.into_iter().collect() })
}

fn evidence(db: &Connection, s: &Snapshot, appraisals: &[&Appraisal], next: &[ContextResource]) -> Result<Grounds> {
    let mut out = Grounds {
        events: Vec::new(),
        work_views: Vec::new(),
        peer_reports: Vec::new(),
        text: Vec::new(),
        images: Vec::new(),
    };
    for r in appraisals.iter().flat_map(|a| a.features.values())
        .filter(|f| f.value.is_some())
        .flat_map(|f| &f.evidence)
        .collect::<BTreeSet<_>>()
    {
        if s.data["work"]["reference"] == *r {
            continue;
        } // The full brief is mandatory.
        if let Some(field) = r.strip_prefix("outcome:").map(|_| "outcomes")
            .or_else(|| r.strip_prefix("delivery:").map(|_| "deliveries"))
        {
            // Bind only the exact top-level projection in the *original input*.
            // A nested citation isn't a read. Never expand a peer's summary to
            // the full retained record, or fetch today's head in its place.
            let view = s.data[field].as_array().into_iter().flatten().find(|v| v["reference"] == *r)
                .ok_or_else(|| failure("For before_action cite the exact reference of an outcome or delivery view supplied in this input"))?;
            out.work_views.push(view.clone());
            continue;
        }
        if r.starts_with("object:") || r.starts_with("asset:") {
            if let Some(image) = images::reselected(db, s, next, r)? {
                out.images.push(image);
            } else {
                match text::reselected(&s.data, next, r) {
                    Ok(ranges) => out.text.extend(ranges),
                    Err(err) => {
                        // A report printed in full in the frozen roster is
                        // not a referenced file. Preserve its actual author,
                        // edition and bytes, not its links or a peer's inbox.
                        let report = crate::neural::context::roster::shown(db, s, r)
                            .filter(|_| s.development_version >= 11 && s.data["context_recovery"].is_null());
                        let Some((publication, record)) = report else { return Err(err) };
                        out.peer_reports.push(json!({"reference":r,"publication":publication,"record":record}));
                    }
                }
            }
            continue;
        }
        if !r.starts_with("experience:call-") {
            out.events.push(actions::observation(db, s, r)?);
        }
    }
    for appraisal in appraisals { actions::check_citations(appraisal, &out.events)?; }
    Ok(out)
}

/// Read the actual authored form in both the fresh input and its later inspection.
/// An omitted option list is empty; null or a malformed list is not a choice.
pub(in crate::neural) fn requested(choice: &Value) -> Result<(Appraisal, Vec<Alternative>, String)> {
    match serde_json::from_value(choice.clone())? {
        AppraisalChoice::BeforeAction { appraisal, alternatives, reason } => Ok((appraisal, alternatives, reason)),
        _ => Err(failure("The earlier decision did not choose a pre-action appraisal")),
    }
}

pub(in crate::neural) fn carry(
    db: &Connection,
    data: &Value,
    image_inputs: &[(String, String)],
    owner: &str,
    work: &str,
    p: &Persona,
) -> Result<Option<Value>> {
    let e = &data["last_contextual_evaluation"];
    let last = &data["decision_continuity"]["previous_work_decision"];
    let Some(id) = last["invocation"].as_str().filter(|_| {
        last["character_at_choice"]["next_appraisal"] == "before_action"
            && e["outputs"].is_object()
            && e["selection"]["decision"] == last["invocation"]
    }) else {
        return Ok(None);
    };
    let source = provider_evidence::accepted(db, owner, id, true)?;
    let s = source.snapshot;
    let r = source.response;
    let (a, alternatives, reason) = requested(&r["next_context"]["appraisal"])?;
    if s.development_version < 8
        || s.work != work
        || s.model != p.model
        || s.epoch != p.epoch
        || !s.data["context_recovery"].is_null()
        || s.data["work"]["reference"] != data["work"]["reference"]
        || serde_json::to_value(&a)? != e["appraisal"]
    {
        return Err(failure(
            "Pre-action appraisal does not match the fresh decision basis",
        ));
    }
    let next: Vec<ContextResource> =
        serde_json::from_value(r["next_context"]["references"].clone())?;
    let Comparison { grounds, routes, .. } = comparison(db, &s, &a, &alternatives, &next)?;
    let labels: Vec<_> = alternatives.iter().map(Alternative::action).collect();
    let mut frame = json!({"owner":owner,"work":work,"source":format!("experience:{id}@1"),"model":p.model,"epoch":p.epoch,"evaluation":e["reference"],"reason":reason,"alternatives":labels,"evidence_then":grounds.events,"scope":"The decision is still yours. These JSON observations informed your appraisal before action, not new events or fresh files. Image bytes require explicit selection. Check any new arrivals before proceeding."});
    if !routes.is_empty() {
        frame["route_responses"] = json!(routes);
        if a.features.is_empty() { frame["shared_input"] = json!("all_unknown"); }
        frame["route_scope"] = json!("Conditional inclinations of your same active model on your appraisal of each named option. They are not success probabilities, chosen actions or a reason to transfer one option's feasibility to the whole task. Unscoped options have no separate calculation.");
    }
    if !grounds.work_views.is_empty() {
        frame["work_views_then"] = json!(grounds.work_views);
    }
    if !grounds.peer_reports.is_empty() {
        frame["peer_reports_then"] = json!(grounds.peer_reports);
    }
    if !grounds.text.is_empty() {
        text::verify_next(data, &grounds.text)?;
        frame["selected_text_for_next_choice"] = serde_json::to_value(grounds.text)?;
    }
    if !grounds.images.is_empty() {
        images::verify_next(db, data, image_inputs, &grounds.images)?;
        frame["reselected_images"] = serde_json::to_value(grounds.images)?;
    }
    Ok(Some(frame))
}

/// Recover exactly the frozen reader envelopes named by a verified frame, in
/// selection order. The same text-range and whole-image identities as `carry`
/// apply. Do not expand an excerpt, substitute an asset or reopen a path.
pub(in crate::neural) fn carried_reads(db: &Connection, data: &Value, frame: &Value) -> Result<Vec<Value>> {
    let mut found = std::collections::BTreeMap::new();
    let mut retain = |proof: &Value, matches: &dyn Fn(&Value) -> Result<bool>| -> Result<()> {
        for (index, read) in data["selected_resources"].as_array().into_iter().flatten().enumerate() {
            if read.get("opened_from").is_none() && read["reference"] == proof["reference"] && matches(read)? {
                found.insert(index, read.clone());
                return Ok(());
            }
        }
        Err(failure("Cannot match the exact resource reselected for this comparison"))
    };
    for proof in frame["selected_text_for_next_choice"].as_array().into_iter().flatten() {
        let expected: text::TextRange = serde_json::from_value(proof.clone())?;
        retain(proof, &|read| Ok(text::TextRange::observed(read).as_ref() == Some(&expected)))?;
    }
    for proof in frame["reselected_images"].as_array().into_iter().flatten() {
        let image: crate::neural::image_inputs::Input = serde_json::from_value(proof.clone())?;
        retain(proof, &|read| image.matches_read(db, read, true))?;
    }
    Ok(found.into_values().collect())
}

pub(super) fn choice_observed(s: &Snapshot, decision: &str) -> bool {
    s.data["decision_continuity"]["before_action"]["evidence_then"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|v| {
            let action = &v["action_before_observation"];
            v["experience"]
                .as_str()
                .is_some_and(|e| observed(s, e).is_some() && action["outcome"] == e)
                && action["decision"] == decision
                && action["owner"] == s.actor
                && action["performed"].is_object()
        })
}

pub(in crate::neural) fn observed<'a>(s: &'a Snapshot, r: &str) -> Option<&'a Value> {
    let frame = &s.data["decision_continuity"]["before_action"];
    let e = &s.data["last_contextual_evaluation"];
    if s.development_version < 8
        || !s.data["context_recovery"].is_null()
        || frame["owner"] != s.actor
        || frame["work"] != s.work
        || frame["model"] != serde_json::json!(s.model)
        || frame["epoch"] != s.epoch
        || !e["outputs"].is_object()
        || frame["evaluation"] != e["reference"]
        || frame["source"] != s.data["decision_continuity"]["previous_work_decision"]["experience"]
    {
        return None;
    }
    frame["evidence_then"]
        .as_array()?
        .iter()
        .find(|v| {
            v["experience"] == r
                && (v["observation"]["event"]["experience"] == r
                    || v["observation"]["record"]["reference"] == r)
        })
        .and_then(|v| v.get("observation"))
}
