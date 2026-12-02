//! Deterministic, non-prescriptive projections of a persona's evaluated numerical
//! character state and readable named-axis parameters. Derived strictly from the
//! active feature contract, owned weights, and forward arithmetic—never from seed
//! prose, hardcoded actions, or host-selected decisions.
use super::{
    Appraisal, Evaluation, FeatureContract, ForwardPass, ModelPackage, Parameter, Result, Tensor,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Human-readable representation of a persona's own sparse parameters so the
/// persona can inspect and author named-axis revisions without computing raw
/// matrix indices.
pub fn readable_weights(package: &ModelPackage, contract: &FeatureContract) -> Result<Value> {
    package.validate(contract)?;
    let mut biases = BTreeMap::new();
    let mut direct = Vec::new();
    let mut hidden_biases = BTreeMap::new();
    let mut hidden_inputs = Vec::new();
    let mut hidden_outputs = Vec::new();

    let mut params: Vec<&Parameter> = package.parameters.iter().filter(|p| p.value != 0.0).collect();
    params.sort_by_key(|p| (p.tensor, p.row, p.column));

    for p in params {
        match p.tensor {
            Tensor::Bias => {
                biases.insert(contract.outputs[p.row].id.clone(), round4(p.value));
            }
            Tensor::Direct => {
                let input_idx = p.column / 2;
                let channel = if p.column % 2 == 0 { "value" } else { "known" };
                direct.push(json!({
                    "output": contract.outputs[p.row].id,
                    "input": contract.inputs[input_idx].id,
                    "channel": channel,
                    "weight": round4(p.value),
                }));
            }
            Tensor::HiddenBias => {
                hidden_biases.insert(p.row.to_string(), round4(p.value));
            }
            Tensor::Hidden => {
                let input_idx = p.column / 2;
                let channel = if p.column % 2 == 0 { "value" } else { "known" };
                hidden_inputs.push(json!({
                    "hidden_unit": p.row,
                    "input": contract.inputs[input_idx].id,
                    "channel": channel,
                    "weight": round4(p.value),
                }));
            }
            Tensor::Output => {
                hidden_outputs.push(json!({
                    "output": contract.outputs[p.row].id,
                    "hidden_unit": p.column,
                    "weight": round4(p.value),
                }));
            }
        }
    }

    let mut view = json!({
        "hidden_units": package.hidden_units,
        "parameter_count": package.parameters.iter().filter(|p| p.value != 0.0).count(),
        "biases": biases,
        "direct": direct,
    });
    if package.hidden_units > 0 || !hidden_inputs.is_empty() || !hidden_outputs.is_empty() {
        view["hidden_biases"] = json!(hidden_biases);
        view["hidden_inputs"] = json!(hidden_inputs);
        view["hidden_outputs"] = json!(hidden_outputs);
    }
    Ok(view)
}

/// First-class, deterministic numerical character projection for reasoning.
/// Groups exact evaluated outputs by strength, surfaces within-persona relative
/// contrast poles and profile tensions, highlights contextual and recent shifts
/// along with their active forward terms, and surfaces modeled VAD affect with
/// explicit network coupling metadata.
pub fn character_state(
    package: &ModelPackage,
    contract: &FeatureContract,
    current: &Evaluation,
    baseline: &Evaluation,
    contextual: bool,
) -> Result<Value> {
    character_state_with_history(package, contract, current, baseline, contextual, None, None)
}

/// Numerical character projection incorporating optional prior evaluation history
/// (for fresh `recent_shifts`) and `appraisal_age_decisions` (decisions elapsed
/// since the current contextual appraisal was recorded).
pub fn character_state_with_history(
    package: &ModelPackage,
    contract: &FeatureContract,
    current: &Evaluation,
    baseline: &Evaluation,
    contextual: bool,
    previous: Option<&Evaluation>,
    appraisal_age_decisions: Option<u64>,
) -> Result<Value> {
    let connections = package.appraisal_connections(contract)?;

    let mut strong_positive: Vec<(f64, &str)> = Vec::new();
    let mut moderate_positive: Vec<(f64, &str)> = Vec::new();
    let mut balanced: Vec<(f64, &str)> = Vec::new();
    let mut restrained_or_low: Vec<(f64, &str)> = Vec::new();
    let mut all_axes: Vec<(f64, &str)> = Vec::with_capacity(current.outputs.len());

    for (axis, output) in &current.outputs {
        let v = output.value;
        all_axes.push((v, axis.as_str()));
        if v >= 0.70 {
            strong_positive.push((v, axis.as_str()));
        } else if v >= 0.20 {
            moderate_positive.push((v, axis.as_str()));
        } else if v <= -0.20 {
            restrained_or_low.push((v, axis.as_str()));
        } else {
            balanced.push((v, axis.as_str()));
        }
    }
    strong_positive.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    moderate_positive.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    balanced.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    restrained_or_low.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));

    let mut all_desc = all_axes.clone();
    all_desc.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    let mut all_asc = all_axes;
    all_asc.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));

    let mean = if all_desc.is_empty() {
        0.0
    } else {
        all_desc.iter().map(|(v, _)| *v).sum::<f64>() / (all_desc.len() as f64)
    };

    let dominant_poles: Vec<(f64, &str)> = all_desc
        .iter()
        .copied()
        .filter(|(v, _)| *v >= 0.45)
        .take(3)
        .collect();

    let bottom_relative: BTreeSet<&str> = all_asc
        .iter()
        .filter(|(v, _)| mean - *v >= 0.35)
        .take(3)
        .map(|(_, axis)| *axis)
        .collect();
    let restrained_poles: Vec<(f64, &str)> = all_asc
        .iter()
        .copied()
        .filter(|(v, axis)| *v <= -0.20 || bottom_relative.contains(*axis))
        .collect();

    let mut tensions: Vec<Value> = Vec::new();
    let max_pairs = 3.min(all_desc.len() / 2);
    for i in 0..max_pairs {
        let (top_val, top_axis) = all_desc[i];
        let (bottom_val, bottom_axis) = all_asc[i];
        let spread = top_val - bottom_val;
        if top_axis != bottom_axis && spread >= 0.60 {
            tensions.push(json!({
                "top_axis": top_axis,
                "top_value": round3(top_val),
                "bottom_axis": bottom_axis,
                "bottom_value": round3(bottom_val),
                "spread": round3(spread),
            }));
        }
    }

    let format_band = |items: &[(f64, &str)]| -> Vec<Value> {
        items
            .iter()
            .map(|(v, axis)| json!({"axis": axis, "value": round3(*v)}))
            .collect()
    };

    let cur_pass = if contextual || previous.is_some() {
        Some(package.forward(contract, &current.appraisal)?)
    } else {
        None
    };

    let mut shifts: Vec<(f64, &str, Value)> = Vec::new();
    if contextual {
        let pass = cur_pass.as_ref().expect("forward pass computed when contextual");
        for (axis, output) in &current.outputs {
            let base = baseline.outputs.get(axis).map(|o| o.value).unwrap_or(0.0);
            let delta = output.value - base;
            if delta.abs() >= 0.01 {
                let drivers = active_drivers_from_pass(package, contract, pass, axis);
                shifts.push((
                    delta.abs(),
                    axis.as_str(),
                    json!({
                        "axis": axis,
                        "baseline": round3(base),
                        "current": round3(output.value),
                        "delta": round3(delta),
                        "reversed_from_baseline": (base * output.value) < 0.0,
                        "driven_by": drivers,
                    }),
                ));
            }
        }
        shifts.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    }

    let mut recent_shifts: Vec<(f64, &str, Value)> = Vec::new();
    if let Some(prev) = previous {
        let pass = cur_pass
            .as_ref()
            .expect("forward pass computed when previous is present");
        let prev_pass = if current.model == prev.model && current.contract == prev.contract {
            package.forward(contract, &prev.appraisal).ok()
        } else {
            None
        };
        for (axis, output) in &current.outputs {
            let prev_out = prev.outputs.get(axis);
            let prev_val = prev_out.map(|o| o.value).unwrap_or(0.0);
            let delta = output.value - prev_val;
            if delta.abs() >= 0.03 {
                let drivers = match &prev_pass {
                    Some(pp) => delta_drivers_from_passes(package, contract, pass, pp, axis),
                    None => model_change_drivers(
                        package,
                        contract,
                        pass,
                        axis,
                        output.bias,
                        prev_out.map(|o| o.bias).unwrap_or(0.0),
                    ),
                };
                recent_shifts.push((
                    delta.abs(),
                    axis.as_str(),
                    json!({
                        "axis": axis,
                        "previous": round3(prev_val),
                        "current": round3(output.value),
                        "delta": round3(delta),
                        "reversed_from_previous": (prev_val * output.value) < 0.0,
                        "driven_by": drivers,
                    }),
                ));
            }
        }
        recent_shifts.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        recent_shifts.truncate(5);
    }

    let mut affect = serde_json::Map::new();
    if contextual {
        for key in ["valence", "arousal", "dominance"] {
            if let Some(feat) = current.appraisal.features.get(key) {
                if let Some(val) = feat.value {
                    let outputs: Vec<&str> = connections
                        .get(key)
                        .map(|set| set.iter().map(String::as_str).collect())
                        .unwrap_or_default();
                    affect.insert(
                        key.into(),
                        json!({
                            "value": round3(val),
                            "interpretation": feat.interpretation,
                            "coupled_outputs": outputs,
                            "network_coupled": !outputs.is_empty(),
                        }),
                    );
                }
            }
        }
    }

    let summary = build_summary(
        contextual,
        &dominant_poles,
        &restrained_poles,
        &moderate_positive,
        &tensions,
        &shifts,
        &recent_shifts,
        appraisal_age_decisions,
    );

    let mut state = json!({
        "basis": if contextual { "contextual" } else { "baseline" },
        "summary": summary,
        "inclinations": current.inclinations().into_iter().map(|(k, v)| (k, round3(v))).collect::<BTreeMap<_, _>>(),
        "dominant_poles": format_band(&dominant_poles),
        "restrained_poles": format_band(&restrained_poles),
        "profile_tensions": tensions,
        "bands": {
            "strong_drives": format_band(&strong_positive),
            "moderate_leanings": format_band(&moderate_positive),
            "balanced": format_band(&balanced),
            "restrained_or_low": format_band(&restrained_or_low),
        },
    });
    if !shifts.is_empty() {
        state["situational_shifts"] = Value::Array(shifts.into_iter().map(|(_, _, v)| v).collect());
    }
    if !recent_shifts.is_empty() {
        state["recent_shifts"] =
            Value::Array(recent_shifts.into_iter().map(|(_, _, v)| v).collect());
    }
    if !affect.is_empty() {
        state["modeled_affect"] = Value::Object(affect);
    }
    if let Some(age) = appraisal_age_decisions {
        state["appraisal_age_decisions"] = json!(age);
    }
    Ok(state)
}

/// Compact (~350-byte) character recency cue derived from a projected
/// `character_state` object, intended for placement at the tail of `snapshot.data`.
pub fn recency_cue(state: &Value) -> Value {
    let format_poles = |key: &str, limit: usize| -> Vec<String> {
        state[key]
            .as_array()
            .into_iter()
            .flatten()
            .take(limit)
            .filter_map(|item| {
                let axis = item["axis"].as_str()?;
                let val = item["value"].as_f64()?;
                Some(format!("{axis} {val:+.2}"))
            })
            .collect()
    };

    let dominant_poles = format_poles("dominant_poles", 3);
    let restrained_poles = format_poles("restrained_poles", 3);

    let top_tension = state["profile_tensions"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|t| {
            let top = t["top_axis"].as_str()?;
            let bottom = t["bottom_axis"].as_str()?;
            let spread = t["spread"].as_f64()?;
            Some(json!(format!("{top} vs {bottom} (spread {spread:.2})")))
        })
        .unwrap_or(Value::Null);

    let shifts_source = state["recent_shifts"]
        .as_array()
        .filter(|arr| !arr.is_empty())
        .map(|arr| (arr, "reversed_from_previous"))
        .or_else(|| {
            state["situational_shifts"]
                .as_array()
                .filter(|arr| !arr.is_empty())
                .map(|arr| (arr, "reversed_from_baseline"))
        });

    let recent_or_situational_shifts: Vec<String> = match shifts_source {
        Some((arr, rev_key)) => arr
            .iter()
            .take(3)
            .filter_map(|s| {
                let axis = s["axis"].as_str()?;
                let cur = s["current"].as_f64()?;
                let delta = s["delta"].as_f64()?;
                let rev = if s[rev_key] == true { ", reversed" } else { "" };
                Some(format!("{axis} {cur:+.2} ({delta:+.2}{rev})"))
            })
            .collect(),
        None => Vec::new(),
    };

    let modeled_affect_summary = state["modeled_affect"]
        .as_object()
        .filter(|m| !m.is_empty())
        .map(|m| {
            let mut compact = serde_json::Map::new();
            for key in ["valence", "arousal", "dominance"] {
                if let Some(val) = m.get(key).and_then(|entry| entry["value"].as_f64()) {
                    compact.insert(key.into(), json!(round3(val)));
                }
            }
            if compact.is_empty() {
                Value::Null
            } else {
                Value::Object(compact)
            }
        })
        .unwrap_or(Value::Null);

    json!({
        "basis": state.get("basis").cloned().unwrap_or(Value::Null),
        "dominant_poles": dominant_poles,
        "restrained_poles": restrained_poles,
        "top_tension": top_tension,
        "recent_or_situational_shifts": recent_or_situational_shifts,
        "modeled_affect_summary": modeled_affect_summary,
        "appraisal_age_decisions": state
            .get("appraisal_age_decisions")
            .cloned()
            .unwrap_or(Value::Null),
    })
}

/// Legacy v10 character state projection retained solely for exact byte-level
/// verification of historical `REPLAY_PROJECTION == 10` behavioral assessments.
pub fn character_state_v10(
    package: &ModelPackage,
    contract: &FeatureContract,
    current: &Evaluation,
    baseline: &Evaluation,
    contextual: bool,
) -> Result<Value> {
    let meanings: BTreeMap<&str, &str> = contract
        .outputs
        .iter()
        .map(|a| (a.id.as_str(), a.meaning.as_str()))
        .collect();

    let mut strong_positive = Vec::new();
    let mut moderate_positive = Vec::new();
    let mut balanced = Vec::new();
    let mut restrained_or_low = Vec::new();

    for (axis, output) in &current.outputs {
        let v = output.value;
        let meaning = meanings.get(axis.as_str()).copied().unwrap_or("");
        if v >= 0.55 {
            strong_positive.push((v, axis.as_str(), meaning));
        } else if v >= 0.20 {
            moderate_positive.push((v, axis.as_str(), meaning));
        } else if v <= -0.20 {
            restrained_or_low.push((v, axis.as_str(), meaning));
        } else {
            balanced.push((v, axis.as_str(), meaning));
        }
    }
    strong_positive.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    moderate_positive.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    balanced.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    restrained_or_low.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));

    let format_band = |items: &[(f64, &str, &str)]| -> Vec<Value> {
        items
            .iter()
            .map(|(v, axis, meaning)| json!({"axis": axis, "value": round3(*v), "meaning": meaning}))
            .collect()
    };

    let mut shifts = Vec::new();
    if contextual {
        for (axis, output) in &current.outputs {
            let base = baseline.outputs.get(axis).map(|o| o.value).unwrap_or(0.0);
            let delta = output.value - base;
            if delta.abs() >= 0.01 {
                let drivers = active_drivers(package, contract, &current.appraisal, axis)?;
                shifts.push((
                    delta.abs(),
                    json!({
                        "axis": axis,
                        "baseline": round3(base),
                        "current": round3(output.value),
                        "delta": round3(delta),
                        "driven_by": drivers,
                    }),
                ));
            }
        }
        shifts.sort_by(|a, b| b.0.total_cmp(&a.0));
    }

    let mut affect = serde_json::Map::new();
    if contextual {
        for key in ["valence", "arousal", "dominance"] {
            if let Some(feat) = current.appraisal.features.get(key) {
                if let Some(val) = feat.value {
                    affect.insert(
                        key.into(),
                        json!({"value": round3(val), "interpretation": feat.interpretation}),
                    );
                }
            }
        }
    }

    let summary = build_summary_v10(
        contextual,
        &strong_positive,
        &moderate_positive,
        &restrained_or_low,
        &shifts,
    );

    let mut state = json!({
        "basis": if contextual { "contextual" } else { "baseline" },
        "summary": summary,
        "inclinations": current.inclinations().into_iter().map(|(k, v)| (k, round3(v))).collect::<BTreeMap<_, _>>(),
        "bands": {
            "strong_drives": format_band(&strong_positive),
            "moderate_leanings": format_band(&moderate_positive),
            "balanced": balanced.iter().map(|(v, axis, _)| json!({"axis": axis, "value": round3(*v)})).collect::<Vec<_>>(),
            "restrained_or_low": format_band(&restrained_or_low),
        },
    });
    if !shifts.is_empty() {
        state["situational_shifts"] = Value::Array(shifts.into_iter().map(|(_, v)| v).collect());
    }
    if !affect.is_empty() {
        state["modeled_affect"] = Value::Object(affect);
    }
    Ok(state)
}

fn active_drivers(
    package: &ModelPackage,
    contract: &FeatureContract,
    appraisal: &Appraisal,
    axis: &str,
) -> Result<Vec<String>> {
    let pass = package.forward(contract, appraisal)?;
    Ok(active_drivers_from_pass(package, contract, &pass, axis))
}

fn active_drivers_from_pass(
    package: &ModelPackage,
    contract: &FeatureContract,
    pass: &ForwardPass,
    axis: &str,
) -> Vec<String> {
    let Some(row) = contract.outputs.iter().position(|a| a.id == axis) else {
        return Vec::new();
    };
    let mut terms: Vec<(f64, String)> = Vec::new();
    for p in package
        .parameters
        .iter()
        .filter(|p| p.value != 0.0 && p.row == row)
    {
        match p.tensor {
            Tensor::Direct => {
                let x = pass.input[p.column];
                let prod = p.value * x;
                if prod.abs() >= 0.005 {
                    let input_id = &contract.inputs[p.column / 2].id;
                    let ch = if p.column % 2 == 0 { "" } else { ".known" };
                    terms.push((
                        prod.abs(),
                        format!(
                            "{input_id}{ch} ({:+.2}) × w({:+.2}) = {:+.2}",
                            x, p.value, prod
                        ),
                    ));
                }
            }
            Tensor::Output => {
                let act = pass.hidden_sums[p.column].max(0.0);
                let prod = p.value * act;
                if prod.abs() >= 0.005 {
                    terms.push((
                        prod.abs(),
                        format!(
                            "hidden[{}] (act {:.2}) × w({:+.2}) = {:+.2}",
                            p.column, act, p.value, prod
                        ),
                    ));
                }
            }
            _ => {}
        }
    }
    terms.sort_by(|a, b| b.0.total_cmp(&a.0));
    terms.into_iter().take(4).map(|(_, s)| s).collect()
}

fn delta_drivers_from_passes(
    package: &ModelPackage,
    contract: &FeatureContract,
    cur_pass: &ForwardPass,
    prev_pass: &ForwardPass,
    axis: &str,
) -> Vec<String> {
    let Some(row) = contract.outputs.iter().position(|a| a.id == axis) else {
        return Vec::new();
    };
    let mut terms: Vec<(f64, String)> = Vec::new();
    for p in package
        .parameters
        .iter()
        .filter(|p| p.value != 0.0 && p.row == row)
    {
        match p.tensor {
            Tensor::Direct => {
                let cur_x = cur_pass.input[p.column];
                let prev_x = prev_pass.input[p.column];
                let dprod = p.value * (cur_x - prev_x);
                if dprod.abs() >= 0.005 {
                    let input_id = &contract.inputs[p.column / 2].id;
                    let ch = if p.column % 2 == 0 { "" } else { ".known" };
                    terms.push((
                        dprod.abs(),
                        format!(
                            "{input_id}{ch} ({:+.2} -> {:+.2}) × w({:+.2}) = {:+.2}",
                            prev_x, cur_x, p.value, dprod
                        ),
                    ));
                }
            }
            Tensor::Output => {
                let cur_act = cur_pass.hidden_sums[p.column].max(0.0);
                let prev_act = prev_pass.hidden_sums[p.column].max(0.0);
                let dprod = p.value * (cur_act - prev_act);
                if dprod.abs() >= 0.005 {
                    terms.push((
                        dprod.abs(),
                        format!(
                            "hidden[{}] (act {:.2} -> {:.2}) × w({:+.2}) = {:+.2}",
                            p.column, prev_act, cur_act, p.value, dprod
                        ),
                    ));
                }
            }
            _ => {}
        }
    }
    terms.sort_by(|a, b| b.0.total_cmp(&a.0));
    terms.into_iter().take(4).map(|(_, s)| s).collect()
}

fn model_change_drivers(
    package: &ModelPackage,
    contract: &FeatureContract,
    cur_pass: &ForwardPass,
    axis: &str,
    cur_bias: f64,
    prev_bias: f64,
) -> Vec<String> {
    let mut terms: Vec<(f64, String)> = Vec::new();
    let dbias = cur_bias - prev_bias;
    if dbias.abs() >= 0.005 {
        terms.push((
            dbias.abs(),
            format!("bias ({:+.2} -> {:+.2}) = {:+.2}", prev_bias, cur_bias, dbias),
        ));
    }
    if let Some(row) = contract.outputs.iter().position(|a| a.id == axis) {
        for p in package
            .parameters
            .iter()
            .filter(|p| p.value != 0.0 && p.row == row)
        {
            match p.tensor {
                Tensor::Direct => {
                    let x = cur_pass.input[p.column];
                    let prod = p.value * x;
                    if prod.abs() >= 0.005 {
                        let input_id = &contract.inputs[p.column / 2].id;
                        let ch = if p.column % 2 == 0 { "" } else { ".known" };
                        terms.push((
                            prod.abs(),
                            format!(
                                "{input_id}{ch} ({:+.2}) × w({:+.2}) = {:+.2}",
                                x, p.value, prod
                            ),
                        ));
                    }
                }
                Tensor::Output => {
                    let act = cur_pass.hidden_sums[p.column].max(0.0);
                    let prod = p.value * act;
                    if prod.abs() >= 0.005 {
                        terms.push((
                            prod.abs(),
                            format!(
                                "hidden[{}] (act {:.2}) × w({:+.2}) = {:+.2}",
                                p.column, act, p.value, prod
                            ),
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    terms.sort_by(|a, b| b.0.total_cmp(&a.0));
    terms.into_iter().take(4).map(|(_, s)| s).collect()
}

#[allow(clippy::too_many_arguments)]
fn build_summary(
    contextual: bool,
    dominant: &[(f64, &str)],
    restrained: &[(f64, &str)],
    moderate: &[(f64, &str)],
    tensions: &[Value],
    shifts: &[(f64, &str, Value)],
    recent_shifts: &[(f64, &str, Value)],
    appraisal_age_decisions: Option<u64>,
) -> String {
    let fmt_list = |items: &[(f64, &str)]| -> String {
        items
            .iter()
            .map(|(v, axis)| format!("{axis} ({v:+.2})"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    parts.push(if contextual {
        "Active contextual character state:".to_owned()
    } else {
        "Active baseline character state (all situational inputs currently unknown):".to_owned()
    });
    if !dominant.is_empty() {
        parts.push(format!("Dominant poles: {}.", fmt_list(dominant)));
    } else if !moderate.is_empty() {
        parts.push(format!("Moderate leanings: {}.", fmt_list(moderate)));
    }
    if !restrained.is_empty() {
        parts.push(format!("Restrained poles: {}.", fmt_list(restrained)));
    }
    if let Some(top) = tensions.first() {
        if let (Some(top_axis), Some(top_val), Some(bottom_axis), Some(bottom_val), Some(spread)) = (
            top["top_axis"].as_str(),
            top["top_value"].as_f64(),
            top["bottom_axis"].as_str(),
            top["bottom_value"].as_f64(),
            top["spread"].as_f64(),
        ) {
            parts.push(format!(
                "Top tension: {top_axis} ({top_val:+.2}) vs {bottom_axis} ({bottom_val:+.2}) (spread {spread:.2})."
            ));
        }
    }
    if !recent_shifts.is_empty() {
        let top: Vec<String> = recent_shifts
            .iter()
            .take(3)
            .filter_map(|(_, _, v)| {
                let axis = v["axis"].as_str()?;
                let prev = v["previous"].as_f64()?;
                let cur = v["current"].as_f64()?;
                let delta = v["delta"].as_f64()?;
                let rev = if v["reversed_from_previous"] == true {
                    ", reversed"
                } else {
                    ""
                };
                Some(format!("{axis} {prev:+.2} -> {cur:+.2} ({delta:+.2}{rev})"))
            })
            .collect();
        if !top.is_empty() {
            parts.push(format!(
                "Fresh shifts since prior evaluation: {}.",
                top.join("; ")
            ));
        }
    }
    if !shifts.is_empty() {
        let top: Vec<String> = shifts
            .iter()
            .take(4)
            .filter_map(|(_, _, v)| {
                let axis = v["axis"].as_str()?;
                let base = v["baseline"].as_f64()?;
                let cur = v["current"].as_f64()?;
                let delta = v["delta"].as_f64()?;
                let rev = if v["reversed_from_baseline"] == true {
                    ", reversed"
                } else {
                    ""
                };
                Some(format!("{axis} {base:+.2} -> {cur:+.2} ({delta:+.2}{rev})"))
            })
            .collect();
        if !top.is_empty() {
            parts.push(format!(
                "Situational shifts from baseline: {}.",
                top.join("; ")
            ));
        }
    }
    if let Some(age) = appraisal_age_decisions.filter(|&a| a > 0) {
        parts.push(format!(
            "Appraisal age: {age} accepted decision{} since last appraisal.",
            if age == 1 { "" } else { "s" }
        ));
    }
    parts.join(" ")
}

fn build_summary_v10(
    contextual: bool,
    strong: &[(f64, &str, &str)],
    moderate: &[(f64, &str, &str)],
    low: &[(f64, &str, &str)],
    shifts: &[(f64, Value)],
) -> String {
    let fmt_list = |items: &[(f64, &str, &str)]| -> String {
        items
            .iter()
            .map(|(v, axis, _)| format!("{axis} ({v:+.2})"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    parts.push(if contextual {
        "Active contextual character state:".to_owned()
    } else {
        "Active baseline character state (all situational inputs currently unknown):".to_owned()
    });
    if !strong.is_empty() {
        parts.push(format!("Strongest drives: {}.", fmt_list(strong)));
    }
    if !moderate.is_empty() {
        parts.push(format!("Moderate leanings: {}.", fmt_list(moderate)));
    }
    if !low.is_empty() {
        parts.push(format!("Restrained/low tendencies: {}.", fmt_list(low)));
    }
    if !shifts.is_empty() {
        let top: Vec<String> = shifts
            .iter()
            .take(4)
            .filter_map(|(_, v)| {
                let axis = v["axis"].as_str()?;
                let base = v["baseline"].as_f64()?;
                let cur = v["current"].as_f64()?;
                let delta = v["delta"].as_f64()?;
                Some(format!("{axis} {base:+.2} -> {cur:+.2} ({delta:+.2})"))
            })
            .collect();
        if !top.is_empty() {
            parts.push(format!(
                "Active situational shifts from baseline: {}.",
                top.join("; ")
            ));
        }
    }
    parts.join(" ")
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn round4(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}
