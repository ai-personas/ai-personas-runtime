//! Frozen legacy v10/v11 character state and recency cue projections, retained
//! solely for exact byte-level verification of historical `REPLAY_PROJECTION`
//! 10..=11 behavioral assessments and v11 decision snapshots.
use super::round3;
use super::super::{
    Appraisal, Evaluation, FeatureContract, ForwardPass, ModelPackage, Result, Tensor,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Legacy v11 character state projection retained for exact byte-level
/// verification of historical `REPLAY_PROJECTION == 11` behavioral assessments.
pub fn character_state_v11(
    package: &ModelPackage,
    contract: &FeatureContract,
    current: &Evaluation,
    baseline: &Evaluation,
    contextual: bool,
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
                "top_value": round3_v11(top_val),
                "bottom_axis": bottom_axis,
                "bottom_value": round3_v11(bottom_val),
                "spread": round3_v11(spread),
            }));
        }
    }

    let format_band = |items: &[(f64, &str)]| -> Vec<Value> {
        items
            .iter()
            .map(|(v, axis)| json!({"axis": axis, "value": round3_v11(*v)}))
            .collect()
    };

    let cur_pass = if contextual {
        Some(package.forward(contract, &current.appraisal)?)
    } else {
        None
    };

    let mut shifts: Vec<(f64, &str, Value)> = Vec::new();
    if contextual {
        let pass = cur_pass
            .as_ref()
            .expect("forward pass computed when contextual");
        for (axis, output) in &current.outputs {
            let base = baseline.outputs.get(axis).map(|o| o.value).unwrap_or(0.0);
            let delta = output.value - base;
            if delta.abs() >= 0.01 {
                let drivers = active_drivers_from_pass_v10(package, contract, pass, axis);
                shifts.push((
                    delta.abs(),
                    axis.as_str(),
                    json!({
                        "axis": axis,
                        "baseline": round3_v11(base),
                        "current": round3_v11(output.value),
                        "delta": round3_v11(delta),
                        "reversed_from_baseline": (base * output.value) < 0.0,
                        "driven_by": drivers,
                    }),
                ));
            }
        }
        shifts.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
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
                            "value": round3_v11(val),
                            "interpretation": feat.interpretation,
                            "coupled_outputs": outputs,
                            "network_coupled": !outputs.is_empty(),
                        }),
                    );
                }
            }
        }
    }

    let summary = build_summary_v11(
        contextual,
        &dominant_poles,
        &restrained_poles,
        &moderate_positive,
        &tensions,
        &shifts,
    );

    let mut state = json!({
        "basis": if contextual { "contextual" } else { "baseline" },
        "summary": summary,
        "inclinations": current.inclinations().into_iter().map(|(k, v)| (k, round3_v11(v))).collect::<BTreeMap<_, _>>(),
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
    if !affect.is_empty() {
        state["modeled_affect"] = Value::Object(affect);
    }
    Ok(state)
}

/// Legacy v11 compact character recency cue retained for exact verification of
/// historical `REPLAY_PROJECTION == 11` assessments and v11 decision snapshots.
pub fn recency_cue_v11(state: &Value) -> Value {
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
                    compact.insert(key.into(), json!(round3_v11(val)));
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
    Ok(active_drivers_from_pass_v10(package, contract, &pass, axis))
}

fn active_drivers_from_pass_v10(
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

fn build_summary_v11(
    contextual: bool,
    dominant: &[(f64, &str)],
    restrained: &[(f64, &str)],
    moderate: &[(f64, &str)],
    tensions: &[Value],
    shifts: &[(f64, &str, Value)],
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

fn round3_v11(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}
