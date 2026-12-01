//! Deterministic, non-prescriptive projections of a persona's evaluated numerical
//! character state and readable named-axis parameters. Derived strictly from the
//! active feature contract, owned weights, and forward arithmetic—never from seed
//! prose, hardcoded actions, or host-selected decisions.
use super::{Appraisal, Evaluation, FeatureContract, ModelPackage, Parameter, Result, Tensor};
use serde_json::{json, Value};
use std::collections::BTreeMap;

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
/// Groups exact evaluated outputs by strength, highlights contextual shifts
/// relative to the persona's own baseline along with their active forward terms,
/// and surfaces modeled VAD affect distinctly from stable baseline tendencies.
pub fn character_state(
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

    let summary = build_summary(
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
    let Some(row) = contract.outputs.iter().position(|a| a.id == axis) else {
        return Ok(Vec::new());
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
                        format!("{input_id}{ch} ({:+.2}) × w({:+.2}) = {:+.2}", x, p.value, prod),
                    ));
                }
            }
            Tensor::Output => {
                let act = pass.hidden_sums[p.column].max(0.0);
                let prod = p.value * act;
                if prod.abs() >= 0.005 {
                    terms.push((
                        prod.abs(),
                        format!("hidden[{}] (act {:.2}) × w({:+.2}) = {:+.2}", p.column, act, p.value, prod),
                    ));
                }
            }
            _ => {}
        }
    }
    terms.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(terms.into_iter().take(4).map(|(_, s)| s).collect())
}

fn build_summary(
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
            parts.push(format!("Active situational shifts from baseline: {}.", top.join("; ")));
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
