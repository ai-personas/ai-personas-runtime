use super::*;
use ai_personas::{
    neural::store,
    persona_model::{projection, Appraisal, Evaluation},
};
use std::sync::OnceLock;
mod appraisal;
mod follow_ups;
use appraisal::Basis;

const AMBER: Color32 = Color32::from_rgb(226, 174, 88);
const GHOST_BRONZE: Color32 = Color32::from_rgb(196, 152, 108);
const VAD_VALENCE_NEG: Color32 = Color32::from_rgb(122, 134, 214);
const VAD_VALENCE_POS: Color32 = Color32::from_rgb(232, 178, 86);
const VAD_AROUSAL_NEG: Color32 = Color32::from_rgb(92, 192, 186);
const VAD_AROUSAL_POS: Color32 = Color32::from_rgb(236, 124, 114);
const VAD_DOMINANCE_NEG: Color32 = Color32::from_rgb(168, 136, 224);
const VAD_DOMINANCE_POS: Color32 = Color32::from_rgb(102, 168, 236);
const VAD_WARM_ROSE: Color32 = Color32::from_rgb(226, 122, 134);

fn palette_is_dark(p: theme::Palette) -> bool {
    p.panel.r() < 128
}

fn compass_axis_label(id: &str) -> &str {
    match id {
        "exploration" => "Expl",
        "initiative" => "Init",
        "persistence" => "Pers",
        "verification" => "Verif",
        "clarification" => "Clar",
        "challenge" => "Chal",
        "collaboration" => "Coll",
        "warmth" => "Warm",
        "assertiveness" => "Asst",
        "detail" => "Det",
        "revision" => "Rev",
        "integration" => "Intg",
        other => other,
    }
}

fn compass_label_align(cos_a: f32, sin_a: f32) -> egui::Align2 {
    if cos_a.abs() < 0.20_f32 {
        if sin_a < 0.0_f32 {
            egui::Align2::CENTER_BOTTOM
        } else {
            egui::Align2::CENTER_TOP
        }
    } else if cos_a > 0.0_f32 {
        if sin_a < -0.75_f32 {
            egui::Align2::LEFT_BOTTOM
        } else if sin_a > 0.75_f32 {
            egui::Align2::LEFT_TOP
        } else {
            egui::Align2::LEFT_CENTER
        }
    } else if sin_a < -0.75_f32 {
        egui::Align2::RIGHT_BOTTOM
    } else if sin_a > 0.75_f32 {
        egui::Align2::RIGHT_TOP
    } else {
        egui::Align2::RIGHT_CENTER
    }
}

fn paint_dashed_ring(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    stroke: Stroke,
    dashes: usize,
) {
    let dashes = dashes.max(8);
    let step = std::f32::consts::TAU / dashes as f32;
    let dash_span = step * 0.54_f32;
    for i in 0..dashes {
        let mid = std::f32::consts::TAU * i as f32 / dashes as f32 - std::f32::consts::FRAC_PI_2;
        let a0 = mid - dash_span * 0.5_f32;
        let a1 = mid + dash_span * 0.5_f32;
        let p0 = center + egui::vec2(a0.cos() * radius, a0.sin() * radius);
        let pm = center + egui::vec2(mid.cos() * radius, mid.sin() * radius);
        let p1 = center + egui::vec2(a1.cos() * radius, a1.sin() * radius);
        painter.add(egui::Shape::line(vec![p0, pm, p1], stroke));
    }
}

fn paint_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    start_rad: f32,
    end_rad: f32,
    stroke: Stroke,
    segments: usize,
) {
    let span = end_rad - start_rad;
    if span.abs() < 1e-4_f32 || radius <= 0.5_f32 {
        return;
    }
    let steps = segments.max(2);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_rad + span * t;
        pts.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

fn cubic_bezier_point(ctrl: [egui::Pos2; 4], t: f32) -> egui::Pos2 {
    let u = 1.0_f32 - t;
    let tt = t * t;
    let uu = u * u;
    let uuu = uu * u;
    let ttt = tt * t;
    egui::pos2(
        uuu * ctrl[0].x
            + 3.0_f32 * uu * t * ctrl[1].x
            + 3.0_f32 * u * tt * ctrl[2].x
            + ttt * ctrl[3].x,
        uuu * ctrl[0].y
            + 3.0_f32 * uu * t * ctrl[1].y
            + 3.0_f32 * u * tt * ctrl[2].y
            + ttt * ctrl[3].y,
    )
}

fn paint_bezier_curve(
    painter: &egui::Painter,
    ctrl: [egui::Pos2; 4],
    stroke: Stroke,
    segments: usize,
) {
    let steps = segments.max(6);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        pts.push(cubic_bezier_point(ctrl, i as f32 / steps as f32));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

const COMPASS_MIN_RATIO: f32 = 0.14_f32;
const COMPASS_SPAN_RATIO: f32 = 0.86_f32;
const COMPASS_ZERO_RATIO: f32 = 0.57_f32;

fn compass_val_radius(radius: f32, value: f64) -> f32 {
    let norm = ((value.clamp(-1.0_f64, 1.0_f64) + 1.0_f64) * 0.5_f64) as f32;
    radius * (COMPASS_MIN_RATIO + norm * COMPASS_SPAN_RATIO)
}

#[derive(Clone)]
struct CachedHeroE1Eval {
    model_key: String,
    appraisal: Appraisal,
    eval: Option<Evaluation>,
    same_appraisal: bool,
}

fn resolve_hero_e1_eval(
    ui: &Ui,
    cache_id: egui::Id,
    character: &data::Character,
    contract: &FeatureContract,
    evaluation: &Evaluation,
    contextual: bool,
) -> Option<(Evaluation, bool)> {
    let e1_model = character.epoch1.as_ref()?;
    if !contextual {
        if let Some(base) = &character.epoch1_baseline {
            return Some((base.clone(), false));
        }
        let eval = e1_model.evaluate(contract, &Appraisal::default()).ok()?;
        return Some((eval, false));
    }
    if let Some(cached) = ui.data(|d| d.get_temp::<CachedHeroE1Eval>(cache_id)) {
        if cached.model_key == character.numerical && cached.appraisal == evaluation.appraisal {
            return cached.eval.map(|ev| (ev, cached.same_appraisal));
        }
    }
    let (eval, same_appraisal) = match e1_model.evaluate(contract, &evaluation.appraisal) {
        Ok(ev) => (Some(ev), true),
        Err(_) => (character.epoch1_baseline.clone(), false),
    };
    ui.data_mut(|d| {
        d.insert_temp(
            cache_id,
            CachedHeroE1Eval {
                model_key: character.numerical.clone(),
                appraisal: evaluation.appraisal.clone(),
                eval: eval.clone(),
                same_appraisal,
            },
        );
    });
    eval.map(|ev| (ev, same_appraisal))
}

#[allow(clippy::too_many_arguments)]
fn paint_hero_compass(
    ui: &mut Ui,
    contract: &FeatureContract,
    evaluation: &Evaluation,
    baseline: &Evaluation,
    contextual: bool,
    e1_overlay: Option<(&Evaluation, bool)>,
    summary: Option<&str>,
    hue: Color32,
    p: theme::Palette,
) {
    let n = contract.outputs.len();
    if n < 3 {
        return;
    }
    let dark = palette_is_dark(p);
    let active_ink = p.ink(hue);
    let ghost_ink = p.ink(GHOST_BRONZE);
    let amber_ink = p.ink(AMBER);

    let well_w = ui.available_width().max(220.0_f32);
    let radius = ((well_w * 0.5_f32) - 48.0_f32).clamp(56.0_f32, 86.0_f32);
    let well_h = (radius * 2.0_f32 + 64.0_f32).max(204.0_f32);
    let (well_rect, well_resp) =
        ui.allocate_exact_size(egui::vec2(well_w, well_h), egui::Sense::hover());
    let painter = ui.painter_at(well_rect);
    let center = well_rect.center();

    struct HeroSpoke<'a> {
        id: &'a str,
        meaning: &'a str,
        cos_a: f32,
        sin_a: f32,
        active_val: f64,
        base_val: f64,
        e1_val: Option<f64>,
        pt_active: egui::Pos2,
        pt_base: egui::Pos2,
        pt_e1: Option<egui::Pos2>,
    }

    let mut spokes = Vec::with_capacity(n);
    for (i, axis) in contract.outputs.iter().enumerate() {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let (cos_a, sin_a) = (angle.cos(), angle.sin());
        let dir = egui::vec2(cos_a, sin_a);
        let active_val = evaluation
            .outputs
            .get(&axis.id)
            .map(|o| o.value)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0_f64);
        let base_val = baseline
            .outputs
            .get(&axis.id)
            .map(|o| o.value)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0_f64);
        let e1_val = e1_overlay
            .and_then(|(ev, _)| ev.outputs.get(&axis.id))
            .map(|o| o.value)
            .filter(|v| v.is_finite());
        spokes.push(HeroSpoke {
            id: axis.id.as_str(),
            meaning: axis.meaning.as_str(),
            cos_a,
            sin_a,
            active_val,
            base_val,
            e1_val,
            pt_active: center + dir * compass_val_radius(radius, active_val),
            pt_base: center + dir * compass_val_radius(radius, base_val),
            pt_e1: e1_val.map(|v| center + dir * compass_val_radius(radius, v)),
        });
    }

    let hovered_spoke = well_resp.hover_pos().and_then(|ptr| {
        let delta = ptr - center;
        let dist = delta.length();
        if dist > radius + 36.0_f32 {
            return None;
        }
        if dist < 6.0_f32 {
            return spokes
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    a.pt_active
                        .distance_sq(ptr)
                        .total_cmp(&b.pt_active.distance_sq(ptr))
                })
                .map(|(idx, _)| idx);
        }
        let mut a = delta.y.atan2(delta.x) + std::f32::consts::FRAC_PI_2;
        if a < 0.0_f32 {
            a += std::f32::consts::TAU;
        }
        let sector = std::f32::consts::TAU / n as f32;
        Some(((a / sector).round() as usize) % n)
    });

    // 1. Recessed optical instrument well & calibrated dial plate
    let well_fill = if dark { p.plinth } else { p.field };
    painter.rect(
        well_rect,
        9,
        well_fill,
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            egui::pos2(well_rect.left() + 8.0_f32, well_rect.top() + 1.0_f32),
            egui::pos2(well_rect.right() - 8.0_f32, well_rect.top() + 1.0_f32),
        ],
        Stroke::new(1.0_f32, p.specular),
    );
    let dial_bg = p
        .field
        .lerp_to_gamma(p.canvas, if dark { 0.52_f32 } else { 0.36_f32 });
    painter.circle_filled(center, radius, dial_bg);
    painter.circle_filled(
        center,
        radius * COMPASS_ZERO_RATIO,
        p.muted.gamma_multiply(if dark { 0.04_f32 } else { 0.045_f32 }),
    );

    // 2. Five calibrated concentric rings (-1.0, -0.5, dashed 0.0 meridian, +0.5, +1.0 rim)
    let floor_ring = Stroke::new(
        0.70_f32,
        p.border.gamma_multiply(if dark { 0.65_f32 } else { 0.75_f32 }),
    );
    let mid_ring = Stroke::new(
        0.55_f32,
        p.hairline.gamma_multiply(if dark { 0.85_f32 } else { 0.90_f32 }),
    );
    painter.circle_stroke(center, radius * COMPASS_MIN_RATIO, floor_ring);
    painter.circle_stroke(center, radius * 0.355_f32, mid_ring);
    paint_dashed_ring(
        &painter,
        center,
        radius * COMPASS_ZERO_RATIO,
        Stroke::new(
            1.05_f32,
            p.muted.gamma_multiply(if dark { 0.58_f32 } else { 0.70_f32 }),
        ),
        28,
    );
    painter.circle_stroke(center, radius * 0.785_f32, mid_ring);
    let rim_color = p
        .border
        .lerp_to_gamma(p.muted, if dark { 0.24_f32 } else { 0.42_f32 });
    painter.circle_stroke(center, radius, Stroke::new(1.05_f32, rim_color));

    // 3. Thirty-six vernier graduation ticks around the +1.0 rim (12 major + 24 minor)
    let major_tick = Stroke::new(
        0.95_f32,
        p.muted.gamma_multiply(if dark { 0.64_f32 } else { 0.70_f32 }),
    );
    let minor_tick = Stroke::new(
        0.65_f32,
        p.border
            .lerp_to_gamma(p.muted, 0.28_f32)
            .gamma_multiply(if dark { 0.80_f32 } else { 0.85_f32 }),
    );
    for tick in 0..36usize {
        let angle = std::f32::consts::TAU * tick as f32 / 36.0_f32 - std::f32::consts::FRAC_PI_2;
        let dir = egui::vec2(angle.cos(), angle.sin());
        if tick % 3 == 0 {
            painter.line_segment(
                [
                    center + dir * (radius - 3.0_f32),
                    center + dir * (radius + 2.0_f32),
                ],
                major_tick,
            );
        } else {
            painter.line_segment(
                [center + dir * (radius - 2.1_f32), center + dir * radius],
                minor_tick,
            );
        }
    }

    // 4. Twelve radial spokes + quiet scale markings + hovered-spoke highlight ray
    let spoke_stroke = Stroke::new(
        0.65_f32,
        p.hairline.gamma_multiply(if dark { 0.80_f32 } else { 0.85_f32 }),
    );
    for sp in &spokes {
        let dir = egui::vec2(sp.cos_a, sp.sin_a);
        painter.line_segment(
            [center + dir * (radius * COMPASS_MIN_RATIO), center + dir * radius],
            spoke_stroke,
        );
    }
    let scale_angle = (-75.0_f32).to_radians();
    let scale_dir = egui::vec2(scale_angle.cos(), scale_angle.sin());
    painter.text(
        center + scale_dir * (radius * COMPASS_ZERO_RATIO + 6.0_f32),
        egui::Align2::CENTER_CENTER,
        "0",
        FontId::monospace(8.5_f32),
        p.muted.gamma_multiply(0.80_f32),
    );
    painter.text(
        center + scale_dir * (radius - 8.0_f32),
        egui::Align2::CENTER_CENTER,
        "+1",
        FontId::monospace(8.0_f32),
        p.muted.gamma_multiply(0.76_f32),
    );
    if let Some(hi) = hovered_spoke {
        if let Some(sp) = spokes.get(hi) {
            let dir = egui::vec2(sp.cos_a, sp.sin_a);
            painter.line_segment(
                [center + dir * (radius * COMPASS_MIN_RATIO), center + dir * radius],
                Stroke::new(
                    2.2_f32,
                    active_ink.gamma_multiply(if dark { 0.42_f32 } else { 0.30_f32 }),
                ),
            );
        }
    }
    painter.circle_filled(
        center,
        1.4_f32,
        p.muted.gamma_multiply(if dark { 0.52_f32 } else { 0.58_f32 }),
    );

    // 5. Unknown-input baseline reference outline when viewing contextual state
    if contextual {
        let mut base_mesh = egui::Mesh::default();
        let base_fill = p.muted.gamma_multiply(if dark { 0.04_f32 } else { 0.05_f32 });
        base_mesh.colored_vertex(center, base_fill);
        let mut base_pts = Vec::with_capacity(n);
        for sp in &spokes {
            base_mesh.colored_vertex(sp.pt_base, base_fill);
            base_pts.push(sp.pt_base);
        }
        for i in 0..n {
            base_mesh.add_triangle(0, (i + 1) as u32, ((i + 1) % n + 1) as u32);
        }
        painter.add(base_mesh);
        painter.add(egui::Shape::closed_line(
            base_pts,
            Stroke::new(
                1.15_f32,
                p.muted.gamma_multiply(if dark { 0.56_f32 } else { 0.64_f32 }),
            ),
        ));
    }

    // 6. Optional Ghost Epoch 1 dashed bronze overlay + radial drift stems
    if e1_overlay.is_some() && spokes.iter().all(|sp| sp.pt_e1.is_some()) {
        let mut e1_mesh = egui::Mesh::default();
        e1_mesh.colored_vertex(center, ghost_ink.gamma_multiply(0.02_f32));
        let e1_rim = ghost_ink.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 });
        let mut closed_e1 = Vec::with_capacity(n + 1);
        for sp in &spokes {
            if let Some(pt) = sp.pt_e1 {
                e1_mesh.colored_vertex(pt, e1_rim);
                closed_e1.push(pt);
            }
        }
        for i in 0..n {
            e1_mesh.add_triangle(0, (i + 1) as u32, ((i + 1) % n + 1) as u32);
        }
        painter.add(e1_mesh);
        if let Some(&first) = closed_e1.first() {
            closed_e1.push(first);
            painter.extend(egui::Shape::dashed_line(
                &closed_e1,
                Stroke::new(1.5_f32, ghost_ink),
                5.0_f32,
                3.0_f32,
            ));
        }

        // Radial drift stems from E1 -> active along each spoke
        for sp in &spokes {
            let (Some(e1_val), Some(pt_e1)) = (sp.e1_val, sp.pt_e1) else {
                continue;
            };
            let drift = sp.active_val - e1_val;
            if drift.abs() >= 0.03_f64 {
                let reversed = (e1_val * sp.active_val) < 0.0_f64;
                if reversed {
                    painter.line_segment(
                        [pt_e1, sp.pt_active],
                        Stroke::new(
                            4.2_f32,
                            amber_ink.gamma_multiply(if dark { 0.22_f32 } else { 0.14_f32 }),
                        ),
                    );
                    painter.line_segment([pt_e1, sp.pt_active], Stroke::new(1.85_f32, amber_ink));
                    let zero_pt =
                        center + egui::vec2(sp.cos_a, sp.sin_a) * (radius * COMPASS_ZERO_RATIO);
                    painter.circle_filled(zero_pt, 3.1_f32, dial_bg);
                    painter.circle_stroke(zero_pt, 3.1_f32, Stroke::new(1.3_f32, amber_ink));
                } else {
                    let stem_col = ghost_ink
                        .lerp_to_gamma(active_ink, 0.45_f32)
                        .gamma_multiply(if dark { 0.85_f32 } else { 0.80_f32 });
                    painter.line_segment([pt_e1, sp.pt_active], Stroke::new(1.35_f32, stem_col));
                }
            }
            painter.circle_filled(pt_e1, 2.5_f32, dial_bg);
            painter.circle_stroke(pt_e1, 2.5_f32, Stroke::new(1.35_f32, ghost_ink));
        }
    }

    // 7. 13-vertex GPU egui::Mesh radial-gradient active polygon + outer aura + crisp rim
    let mut active_mesh = egui::Mesh::default();
    active_mesh.colored_vertex(
        center,
        active_ink.gamma_multiply(if dark { 0.05_f32 } else { 0.04_f32 }),
    );
    let mut active_pts = Vec::with_capacity(n);
    for sp in &spokes {
        let mag = sp.active_val.abs().clamp(0.0_f64, 1.0_f64) as f32;
        let rim_alpha = (if dark { 0.20_f32 } else { 0.14_f32 }) + 0.14_f32 * mag;
        active_mesh.colored_vertex(sp.pt_active, active_ink.gamma_multiply(rim_alpha));
        active_pts.push(sp.pt_active);
    }
    for i in 0..n {
        active_mesh.add_triangle(0, (i + 1) as u32, ((i + 1) % n + 1) as u32);
    }
    painter.add(active_mesh);
    painter.add(egui::Shape::closed_line(
        active_pts.clone(),
        Stroke::new(
            3.8_f32,
            active_ink.gamma_multiply(if dark { 0.16_f32 } else { 0.09_f32 }),
        ),
    ));
    painter.add(egui::Shape::closed_line(
        active_pts,
        Stroke::new(2.0_f32, active_ink),
    ));

    // 8. Glowing magnitude-scaled vertices
    let pinpoint_col = if dark {
        Color32::from_rgb(252, 249, 242)
    } else {
        p.panel
    };
    for (i, sp) in spokes.iter().enumerate() {
        let mag = sp.active_val.abs().clamp(0.0_f64, 1.0_f64) as f32;
        let is_hi = hovered_spoke == Some(i);
        let core_r = 2.3_f32 + 1.8_f32 * mag + if is_hi { 0.9_f32 } else { 0.0_f32 };
        let halo_r = core_r * if is_hi { 2.25_f32 } else { 1.85_f32 };
        painter.circle_filled(
            sp.pt_active,
            halo_r,
            active_ink.gamma_multiply(if is_hi {
                0.34_f32
            } else if dark {
                0.22_f32
            } else {
                0.14_f32
            }),
        );
        painter.circle_filled(sp.pt_active, core_r, active_ink);
        painter.circle_filled(sp.pt_active, (core_r * 0.36_f32).max(0.9_f32), pinpoint_col);
        if is_hi {
            painter.circle_stroke(
                sp.pt_active,
                core_r + 2.4_f32,
                Stroke::new(1.15_f32, active_ink),
            );
        }
    }

    // 9. Calibrated perimeter axis labels
    let label_r = radius + 11.0_f32;
    let safe_bounds = well_rect.shrink(6.0_f32);
    for (i, sp) in spokes.iter().enumerate() {
        let is_hi = hovered_spoke == Some(i);
        let raw_pos = center + egui::vec2(sp.cos_a * label_r, sp.sin_a * label_r);
        let pos = egui::pos2(
            raw_pos.x.clamp(safe_bounds.left(), safe_bounds.right()),
            raw_pos.y.clamp(safe_bounds.top(), safe_bounds.bottom()),
        );
        let label_col = if is_hi {
            active_ink
        } else if sp.active_val >= 0.40_f64 {
            p.text
        } else {
            p.muted
        };
        painter.text(
            pos,
            compass_label_align(sp.cos_a, sp.sin_a),
            compass_axis_label(sp.id),
            FontId::monospace(if is_hi { 10.5_f32 } else { 9.8_f32 }),
            label_col,
        );
    }

    // 10. Interactive spoke hover tooltip
    if let Some(hi) = hovered_spoke {
        if let Some(sp) = spokes.get(hi) {
            let mut lines = vec![format!("{}   {:+.3}", title(sp.id), sp.active_val)];
            lines.push(sp.meaning.to_owned());
            if let Some(out) = evaluation.outputs.get(sp.id) {
                lines.push(format!(
                    "Bias {:+.3} · direct {:+.3} · interaction {:+.3}",
                    out.bias, out.direct, out.interaction
                ));
            }
            if contextual {
                let d_base = sp.active_val - sp.base_val;
                let rev = if (sp.base_val * sp.active_val) < 0.0_f64 {
                    " · ↔ sign reversed"
                } else {
                    ""
                };
                lines.push(format!(
                    "Baseline: {:+.3}  (Δ {:+.3}{rev})",
                    sp.base_val, d_base
                ));
            }
            if let (Some(e1_val), Some((_, same_app))) = (sp.e1_val, e1_overlay) {
                let drift = sp.active_val - e1_val;
                let rev = if (e1_val * sp.active_val) < 0.0_f64 {
                    " · ↔ sign reversed from E1"
                } else {
                    ""
                };
                let mode = if same_app {
                    "same appraisal"
                } else {
                    "baseline"
                };
                lines.push(format!(
                    "Epoch 1 ({mode}): {:+.3}  (drift {:+.3}{rev})",
                    e1_val, drift
                ));
            }
            well_resp.on_hover_text(lines.join("\n"));
        }
    } else if let Some(sum) = summary {
        well_resp.on_hover_text(sum);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum InputView {
    #[default]
    Next,
    Recorded,
    Baseline,
}

#[derive(Default)]
struct CharacterHistory {
    latest_state: Option<Value>,
    latest_eval: Option<Evaluation>,
    prior_eval: Option<Evaluation>,
}

#[derive(Clone)]
struct CharacterHistorySlot {
    keys: Vec<String>,
    pending: Arc<OnceLock<Option<Arc<CharacterHistory>>>>,
    last: Option<Arc<CharacterHistory>>,
    retry_after: Option<Instant>,
}

struct ShiftEntry {
    axis: String,
    from: f64,
    current: f64,
    delta: f64,
    reversed: bool,
    driven_by: Vec<String>,
}

fn load_decision_eval_and_state(
    db: &rusqlite::Connection,
    character_use: Option<&str>,
    request: &str,
) -> (Option<Evaluation>, Option<Value>) {
    let mut eval = None;
    let mut state = None;
    if let Some(handle) = character_use {
        if let Ok(record) = store::exact(db, handle) {
            state = record
                .body
                .get("character_state")
                .filter(|v| v.is_object())
                .cloned();
            let eval_ref = if record.body["contextual"]["outputs"].is_object() {
                record.body["contextual"]["reference"].as_str()
            } else {
                record.body["baseline"]["reference"].as_str()
            };
            if let Some(digest) = eval_ref.and_then(|r| r.strip_prefix("object:")) {
                eval = store::object::<Evaluation>(db, digest).ok();
            }
        }
    }
    if (eval.is_none() || state.is_none()) && !request.is_empty() {
        if let Some(digest) = request.strip_prefix("object:") {
            if let Ok(snap) = store::object::<Value>(db, digest) {
                if !snap["model"].is_null() {
                    if state.is_none() {
                        state = snap["data"]
                            .get("character_state")
                            .filter(|v| v.is_object())
                            .cloned();
                    }
                    if eval.is_none() {
                        let eval_ref = if snap["data"]["last_contextual_evaluation"]["outputs"]
                            .is_object()
                        {
                            snap["data"]["last_contextual_evaluation"]["reference"].as_str()
                        } else {
                            snap["data"]["baseline_character"]["reference"].as_str()
                        };
                        if let Some(eval_digest) = eval_ref.and_then(|r| r.strip_prefix("object:"))
                        {
                            eval = store::object::<Evaluation>(db, eval_digest).ok();
                        }
                    }
                }
            }
        }
    }
    (eval, state)
}

fn spawn_character_history_load(
    root: PathBuf,
    recent_refs: Vec<(Option<String>, String)>,
    ctx: egui::Context,
) -> Arc<OnceLock<Option<Arc<CharacterHistory>>>> {
    let pending = Arc::new(OnceLock::new());
    let out = Arc::clone(&pending);
    std::thread::spawn(move || {
        let loaded = data::open(&root).ok().map(|db| {
            let mut history = CharacterHistory::default();
            let mut found_latest = false;
            for (char_use, req) in &recent_refs {
                let (eval, state) = load_decision_eval_and_state(&db, char_use.as_deref(), req);
                if eval.is_none() && state.is_none() {
                    continue;
                }
                if !found_latest {
                    history.latest_state = state;
                    history.latest_eval = eval;
                    found_latest = true;
                } else {
                    history.prior_eval = eval;
                    break;
                }
            }
            Arc::new(history)
        });
        let _ = out.set(loaded);
        ctx.request_repaint();
    });
    pending
}

fn tip_badge(ui: &mut Ui, text: &str, color: Color32, tip: Option<&str>) {
    let ink = theme::palette(ui).ink(color);
    let rich = RichText::new(text).size(theme::SMALL_TEXT).color(ink);
    let frame = egui::Frame::new()
        .fill(ink.gamma_multiply(0.10_f32))
        .stroke(Stroke::new(0.75_f32, ink.gamma_multiply(0.28_f32)))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(6);
    let text_size = egui::WidgetText::from(rich.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size();
    let natural = text_size + frame.total_margin().sum();
    let max_width = ui.available_width().max(40.0_f32);
    let capped = natural.x > max_width;
    let desired = egui::vec2(natural.x.min(max_width), natural.y);
    let inner = ui
        .allocate_ui_with_layout(
            desired,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                frame.show(ui, |ui| {
                    ui.add(
                        egui::Label::new(rich)
                            .wrap_mode(if capped {
                                egui::TextWrapMode::Truncate
                            } else {
                                egui::TextWrapMode::Extend
                            })
                            .selectable(false),
                    )
                })
            },
        )
        .inner;
    if let Some(tip) = tip {
        inner.response.union(inner.inner).on_hover_text(tip);
    } else if capped {
        inner.response.union(inner.inner).on_hover_text(text);
    }
}

fn freshness_pill(ui: &mut Ui, age: u64) {
    if age == 0 {
        tip_badge(
            ui,
            "Fresh appraisal",
            TEAL,
            Some("Recorded with 0 subsequent accepted decisions"),
        );
    } else {
        let turns = if age == 1 {
            "1 turn ago".to_owned()
        } else {
            format!("{age} turns ago")
        };
        let tip = format!(
            "{} accepted since this situational appraisal was recorded",
            counted(age, "decision", "decisions")
        );
        tip_badge(ui, &format!("Reused · {turns}"), AMBER, Some(&tip));
    }
}

fn output_meaning<'a>(contract: &'a FeatureContract, axis: &str) -> Option<&'a str> {
    contract
        .outputs
        .iter()
        .find(|a| a.id == axis)
        .map(|a| a.meaning.as_str())
}

fn parse_poles<'a>(state: &'a Value, key: &str) -> Vec<(&'a str, f64)> {
    state
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| Some((item.get("axis")?.as_str()?, item.get("value")?.as_f64()?)))
        .collect()
}

fn parse_shifts(state: &Value, key: &str, from_key: &str, reversed_key: &str) -> Vec<ShiftEntry> {
    state
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let axis = item.get("axis")?.as_str()?.to_owned();
            let from = item.get(from_key)?.as_f64()?;
            let current = item.get("current")?.as_f64()?;
            let delta = item.get("delta")?.as_f64()?;
            let reversed = item
                .get(reversed_key)
                .and_then(Value::as_bool)
                .unwrap_or_else(|| (from * current) < 0.0);
            let driven_by = item
                .get("driven_by")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            Some(ShiftEntry {
                axis,
                from,
                current,
                delta,
                reversed,
                driven_by,
            })
        })
        .collect()
}

fn show_poles_strip(
    ui: &mut Ui,
    state: &Value,
    contract: &FeatureContract,
    hue: Color32,
    p: theme::Palette,
) {
    let dominant = parse_poles(state, "dominant_poles");
    let restrained = parse_poles(state, "restrained_poles");
    if dominant.is_empty() && restrained.is_empty() {
        return;
    }
    ui.add_space(6.0_f32);
    ui.separator();
    ui.add_space(6.0_f32);
    if !dominant.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Dominant")
                    .small()
                    .strong()
                    .color(p.ink(hue)),
            );
            for (axis, val) in &dominant {
                let tip = match output_meaning(contract, axis) {
                    Some(meaning) => format!("{meaning}\nDominant pole: {val:+.3}"),
                    None => format!("Dominant pole: {val:+.3}"),
                };
                tip_badge(ui, &format!("{} {:+.2}", title(axis), val), hue, Some(&tip));
            }
        });
    }
    if !restrained.is_empty() {
        if !dominant.is_empty() {
            ui.add_space(4.0_f32);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("Restrained")
                    .small()
                    .strong()
                    .color(p.ink(AMBER)),
            );
            for (axis, val) in &restrained {
                let tint = if *val <= -0.20 { AMBER } else { p.muted };
                let tip = match output_meaning(contract, axis) {
                    Some(meaning) => format!("{meaning}\nRestrained pole: {val:+.3}"),
                    None => format!("Restrained pole: {val:+.3}"),
                };
                tip_badge(
                    ui,
                    &format!("{} {:+.2}", title(axis), val),
                    tint,
                    Some(&tip),
                );
            }
        });
    }
}

fn show_profile_tensions_card(
    ui: &mut Ui,
    state: &Value,
    contract: &FeatureContract,
    hue: Color32,
    p: theme::Palette,
) -> bool {
    struct Tension<'a> {
        top_axis: &'a str,
        top_value: f64,
        bottom_axis: &'a str,
        bottom_value: f64,
        spread: f64,
    }
    let tensions: Vec<Tension<'_>> = state
        .get("profile_tensions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(Tension {
                top_axis: t.get("top_axis")?.as_str()?,
                top_value: t.get("top_value")?.as_f64()?,
                bottom_axis: t.get("bottom_axis")?.as_str()?,
                bottom_value: t.get("bottom_value")?.as_f64()?,
                spread: t.get("spread")?.as_f64()?,
            })
        })
        .collect();
    if tensions.is_empty() {
        return false;
    }
    let top_ink = p.ink(hue);
    let bottom_ink = p.ink(AMBER);
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section(ui, "Profile tensions", "Internal polarity");
        for (idx, t) in tensions.iter().enumerate() {
            if idx > 0 {
                ui.add_space(9.0_f32);
            }
            let top_name = title(t.top_axis);
            let bottom_name = title(t.bottom_axis);
            let spread_tip = format!(
                "{top_name} ({:+.3}) vs {bottom_name} ({:+.3})\nSpread: {:.3} of 2.000 max polarity",
                t.top_value, t.bottom_value, t.spread
            );
            ui.horizontal_wrapped(|ui| {
                let top_lbl = ui.label(RichText::new(&top_name).strong().color(top_ink));
                if let Some(m) = output_meaning(contract, t.top_axis) {
                    top_lbl.on_hover_text(m);
                }
                ui.label(
                    RichText::new(format!("{:+.2}", t.top_value))
                        .monospace()
                        .size(12.0_f32)
                        .color(top_ink),
                );
                ui.label(RichText::new("vs").small().color(p.muted));
                let bot_lbl = ui.label(RichText::new(&bottom_name).strong().color(bottom_ink));
                if let Some(m) = output_meaning(contract, t.bottom_axis) {
                    bot_lbl.on_hover_text(m);
                }
                ui.label(
                    RichText::new(format!("{:+.2}", t.bottom_value))
                        .monospace()
                        .size(12.0_f32)
                        .color(bottom_ink),
                );
                tip_badge(
                    ui,
                    &format!("spread {:.2}", t.spread),
                    PURPLE,
                    Some(&spread_tip),
                );
            });
            let (bar_rect, bar_resp) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 9.0_f32),
                egui::Sense::hover(),
            );
            let painter = ui.painter();
            let track_rect = egui::Rect::from_min_max(
                egui::pos2(bar_rect.left(), bar_rect.top() + 1.5_f32),
                egui::pos2(bar_rect.right(), bar_rect.bottom() - 1.5_f32),
            );
            painter.rect_filled(track_rect, 3, p.field);
            let map_x = |v: f64| -> f32 {
                let norm = ((v.clamp(-1.0, 1.0) + 1.0) * 0.5) as f32;
                track_rect.left() + norm * track_rect.width()
            };
            let lo_x = map_x(t.bottom_value.min(t.top_value));
            let hi_x = map_x(t.bottom_value.max(t.top_value));
            let span_rect = egui::Rect::from_min_max(
                egui::pos2(lo_x, track_rect.top()),
                egui::pos2(hi_x.max(lo_x + 2.0_f32), track_rect.bottom()),
            );
            painter.rect_filled(span_rect, 3, top_ink.gamma_multiply(0.45_f32));
            let zero_x = track_rect.center().x;
            painter.line_segment(
                [
                    egui::pos2(zero_x, bar_rect.top()),
                    egui::pos2(zero_x, bar_rect.bottom()),
                ],
                Stroke::new(1.0_f32, p.muted.gamma_multiply(0.65_f32)),
            );
            let cy = track_rect.center().y;
            painter.circle_filled(egui::pos2(map_x(t.bottom_value), cy), 3.5_f32, bottom_ink);
            painter.circle_filled(egui::pos2(map_x(t.top_value), cy), 3.5_f32, top_ink);
            bar_resp.on_hover_text(&spread_tip);
        }
    });
    true
}

fn vad_semantic_hue(key: &str, value: f64) -> Color32 {
    match (key, value >= 0.0_f64) {
        ("valence", true) => VAD_VALENCE_POS,
        ("valence", false) => VAD_VALENCE_NEG,
        ("arousal", true) => VAD_AROUSAL_POS,
        ("arousal", false) => VAD_AROUSAL_NEG,
        ("dominance", true) => VAD_DOMINANCE_POS,
        ("dominance", false) => VAD_DOMINANCE_NEG,
        (_, true) => TEAL,
        (_, false) => theme::ACCENT,
    }
}

fn vad_micro_label(key: &str, value: f64) -> &'static str {
    match key {
        "valence" => {
            if value >= 0.45_f64 {
                "Pleasant"
            } else if value >= 0.12_f64 {
                "Warm +"
            } else if value <= -0.45_f64 {
                "Strained"
            } else if value <= -0.12_f64 {
                "Guarded −"
            } else {
                "Balanced"
            }
        }
        "arousal" => {
            if value >= 0.45_f64 {
                "Charged"
            } else if value >= 0.12_f64 {
                "Alert"
            } else if value <= -0.45_f64 {
                "Still"
            } else if value <= -0.12_f64 {
                "Calm"
            } else {
                "Steady"
            }
        }
        "dominance" => {
            if value >= 0.45_f64 {
                "Commanding"
            } else if value >= 0.12_f64 {
                "Assured"
            } else if value <= -0.45_f64 {
                "Yielding"
            } else if value <= -0.12_f64 {
                "Deferent"
            } else {
                "Neutral"
            }
        }
        _ => "Neutral",
    }
}

struct VadSlot<'a> {
    key: &'static str,
    label: &'static str,
    low: &'static str,
    high: &'static str,
    value: Option<f64>,
    coupled_flag: Option<bool>,
    coupled_outputs: Vec<&'a str>,
    interpretation: Option<&'a str>,
}

fn paint_vad_dial_tile(ui: &mut Ui, slot: &VadSlot<'_>, p: theme::Palette) {
    let dark = palette_is_dark(p);
    let tile_w = ui.available_width().max(84.0_f32);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(tile_w, 106.0_f32), egui::Sense::hover());
    let painter = ui.painter_at(rect);

    let val_ink = slot
        .value
        .map(|v| p.ink(vad_semantic_hue(slot.key, v)))
        .unwrap_or(p.muted);

    // Recessed chronometer instrument well
    painter.rect_filled(rect, 7, if dark { p.plinth } else { p.field });
    let border_col = if resp.hovered() && slot.value.is_some() {
        val_ink.gamma_multiply(0.55_f32)
    } else {
        p.border.gamma_multiply(if dark { 0.85_f32 } else { 0.90_f32 })
    };
    painter.rect_stroke(
        rect,
        7,
        Stroke::new(1.0_f32, border_col),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            egui::pos2(rect.left() + 6.0_f32, rect.top() + 1.0_f32),
            egui::pos2(rect.right() - 6.0_f32, rect.top() + 1.0_f32),
        ],
        Stroke::new(1.0_f32, p.specular),
    );

    // Top-left axis label & top-right synaptic coupling indicator
    let header_y = rect.top() + 13.0_f32;
    painter.text(
        egui::pos2(rect.left() + 8.0_f32, header_y),
        egui::Align2::LEFT_CENTER,
        slot.label,
        FontId::proportional(10.5_f32),
        if slot.value.is_some() { p.text } else { p.muted },
    );
    if let Some(coupled) = slot.coupled_flag {
        let (dot_text, dot_color) = if coupled {
            let txt = if slot.coupled_outputs.is_empty() {
                "●".to_owned()
            } else {
                format!("● {}", slot.coupled_outputs.len())
            };
            (txt, p.ink(TEAL))
        } else {
            ("○".to_owned(), p.muted)
        };
        painter.text(
            egui::pos2(rect.right() - 8.0_f32, header_y),
            egui::Align2::RIGHT_CENTER,
            dot_text,
            FontId::monospace(9.5_f32),
            dot_color,
        );
    }

    // 220° calibrated bipolar arc (-200° to +20°, 0.0 at -90° = 12 o'clock)
    let center = egui::pos2(rect.center().x, rect.top() + 62.0_f32);
    let radius = 27.5_f32.min((rect.width() * 0.35_f32).max(20.0_f32));
    let start_rad = (-200.0_f32).to_radians();
    let end_rad = (20.0_f32).to_radians();
    let zero_rad = (-90.0_f32).to_radians();

    // Recessed background track arc
    let track_color = if dark {
        p.border.gamma_multiply(0.65_f32)
    } else {
        p.border.lerp_to_gamma(p.muted, 0.22_f32)
    };
    paint_arc(
        &painter,
        center,
        radius,
        start_rad,
        end_rad,
        Stroke::new(3.2_f32, track_color),
        28,
    );

    // Subtle calibration ticks at -1.0, -0.5, 0.0, +0.5, +1.0
    for step in [-1.0_f32, -0.5_f32, 0.0_f32, 0.5_f32, 1.0_f32] {
        let a = (-90.0_f32 + step * 110.0_f32).to_radians();
        let is_zero = step.abs() < 0.01_f32;
        let inner_r = radius - if is_zero { 4.5_f32 } else { 2.8_f32 };
        let outer_r = radius + if is_zero { 3.5_f32 } else { 2.2_f32 };
        let tick_col = if is_zero {
            p.muted.gamma_multiply(if dark { 0.85_f32 } else { 0.90_f32 })
        } else {
            p.muted.gamma_multiply(if dark { 0.38_f32 } else { 0.45_f32 })
        };
        painter.line_segment(
            [
                center + egui::vec2(a.cos() * inner_r, a.sin() * inner_r),
                center + egui::vec2(a.cos() * outer_r, a.sin() * outer_r),
            ],
            Stroke::new(if is_zero { 1.2_f32 } else { 0.8_f32 }, tick_col),
        );
    }

    if let Some(value) = slot.value {
        let clamped = value.clamp(-1.0_f64, 1.0_f64) as f32;
        let val_rad = (-90.0_f32 + clamped * 110.0_f32).to_radians();

        // Swept luminous glow arc + crisp core arc from 12 o'clock (0.0) to value
        if clamped.abs() > 0.015_f32 {
            paint_arc(
                &painter,
                center,
                radius,
                zero_rad,
                val_rad,
                Stroke::new(6.2_f32, val_ink.gamma_multiply(if dark { 0.24_f32 } else { 0.18_f32 })),
                20,
            );
            paint_arc(
                &painter,
                center,
                radius,
                zero_rad,
                val_rad,
                Stroke::new(3.0_f32, val_ink),
                20,
            );
        }

        // Glowing pointer orb at calibrated tip
        let tip = center + egui::vec2(val_rad.cos() * radius, val_rad.sin() * radius);
        painter.circle_filled(
            tip,
            5.8_f32,
            val_ink.gamma_multiply(if dark { 0.28_f32 } else { 0.22_f32 }),
        );
        painter.circle_filled(tip, 3.2_f32, val_ink);
        painter.circle_filled(
            tip,
            1.3_f32,
            if dark {
                Color32::from_rgb(248, 247, 240)
            } else {
                p.panel
            },
        );

        // Center monospace readout & qualitative micro-label
        painter.text(
            egui::pos2(center.x, center.y - 1.0_f32),
            egui::Align2::CENTER_CENTER,
            format!("{value:+.2}"),
            FontId::monospace(13.0_f32),
            val_ink,
        );
        painter.text(
            egui::pos2(center.x, rect.bottom() - 13.0_f32),
            egui::Align2::CENTER_CENTER,
            vad_micro_label(slot.key, value),
            FontId::proportional(10.0_f32),
            p.muted,
        );

        // Precision hover tooltip
        let mut tip_lines = vec![format!(
            "{}: {:+.3} ({} −1 … +1 {})",
            slot.label, value, slot.low, slot.high
        )];
        match slot.coupled_flag {
            Some(true) => {
                if slot.coupled_outputs.is_empty() {
                    tip_lines.push("Synaptic coupling: coupled in active model".to_owned());
                } else {
                    let outs: Vec<String> = slot.coupled_outputs.iter().map(|a| title(a)).collect();
                    tip_lines.push(format!("Couples → {}", outs.join(", ")));
                }
            }
            Some(false) => {
                tip_lines.push("Synaptic coupling: uncoupled in active model".to_owned());
            }
            None => {}
        }
        if let Some(interp) = slot.interpretation {
            tip_lines.push(interp.to_owned());
        }
        resp.on_hover_text(tip_lines.join("\n"));
    } else {
        // Unrecorded axis: quiet empty chronometer slot, zero fabricated value
        painter.text(
            egui::pos2(center.x, center.y - 1.0_f32),
            egui::Align2::CENTER_CENTER,
            "−",
            FontId::monospace(13.0_f32),
            p.muted.gamma_multiply(0.85_f32),
        );
        painter.text(
            egui::pos2(center.x, rect.bottom() - 13.0_f32),
            egui::Align2::CENTER_CENTER,
            "Unrecorded",
            FontId::proportional(9.5_f32),
            p.muted,
        );
        resp.on_hover_text(format!(
            "{}: no recorded value on this appraisal ({} −1 … +1 {})",
            slot.label, slot.low, slot.high
        ));
    }
}

fn show_modeled_affect_card(
    ui: &mut Ui,
    state: &Value,
    contract: &FeatureContract,
    p: theme::Palette,
) -> bool {
    const VAD_AXES: [(&str, &str, &str, &str); 3] = [
        ("valence", "Valence", "Unpleasant", "Pleasant"),
        ("arousal", "Arousal", "Low activation", "High activation"),
        ("dominance", "Dominance", "Low control", "High control"),
    ];
    let Some(affect) = state.get("modeled_affect").and_then(Value::as_object) else {
        return false;
    };
    let slots: Vec<VadSlot<'_>> = VAD_AXES
        .iter()
        .map(|&(key, label, low, high)| {
            let entry = affect.get(key);
            let value = entry
                .and_then(|e| e.get("value"))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite());
            let coupled_flag = entry
                .and_then(|e| e.get("network_coupled"))
                .and_then(Value::as_bool);
            let coupled_outputs = entry
                .and_then(|e| e.get("coupled_outputs"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let interpretation = entry
                .and_then(|e| e.get("interpretation"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            VadSlot {
                key,
                label,
                low,
                high,
                value,
                coupled_flag,
                coupled_outputs,
                interpretation,
            }
        })
        .collect();
    if slots.iter().all(|s| s.value.is_none()) {
        return false;
    }

    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section(ui, "Modeled affect (VAD)", "Valence · Arousal · Dominance");

        if ui.available_width() >= 320.0_f32 {
            // 3-Dial Bipolar Chronometer Triptych
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                ui.columns(3, |cols| {
                    for (idx, slot) in slots.iter().enumerate() {
                        paint_vad_dial_tile(&mut cols[idx], slot, p);
                    }
                });
            });
            // Compact Couples → strip & left-accented interpretation rows underneath
            let coupled_slots: Vec<(&VadSlot<'_>, f64)> = slots
                .iter()
                .filter_map(|s| (!s.coupled_outputs.is_empty()).then_some(s.value).flatten().map(|v| (s, v)))
                .collect();
            if !coupled_slots.is_empty() {
                ui.add_space(8.0_f32);
                for (i, &(slot, value)) in coupled_slots.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(3.0_f32);
                    }
                    let axis_hue = vad_semantic_hue(slot.key, value);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("{} couples →", slot.label))
                                .small()
                                .strong()
                                .color(p.ink(axis_hue)),
                        );
                        for out_axis in &slot.coupled_outputs {
                            tip_badge(
                                ui,
                                &title(out_axis),
                                PURPLE,
                                output_meaning(contract, out_axis),
                            );
                        }
                    });
                }
            }
            let interp_slots: Vec<(&VadSlot<'_>, f64, &str)> = slots
                .iter()
                .filter_map(|s| Some((s, s.value?, s.interpretation?)))
                .collect();
            if !interp_slots.is_empty() {
                ui.add_space(7.0_f32);
                for (i, &(slot, value, interp)) in interp_slots.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(4.0_f32);
                    }
                    let accent = p.ink(vad_semantic_hue(slot.key, value));
                    let row = egui::Frame::NONE
                        .inner_margin(egui::Margin {
                            left: 9,
                            right: 2,
                            top: 1,
                            bottom: 1,
                        })
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                ui.label(
                                    RichText::new(slot.label)
                                        .small()
                                        .strong()
                                        .color(accent),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(interp).small().color(p.muted),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                    let r = row.response.rect;
                    ui.painter().line_segment(
                        [
                            egui::pos2(r.left() + 2.0_f32, r.top() + 2.0_f32),
                            egui::pos2(r.left() + 2.0_f32, r.bottom() - 2.0_f32),
                        ],
                        Stroke::new(2.0_f32, accent.gamma_multiply(0.85_f32)),
                    );
                }
            }
        } else {
            // Graceful compact horizontal fallback for narrow viewports (< 320px)
            let mut shown = 0usize;
            for slot in &slots {
                let Some(value) = slot.value else {
                    continue;
                };
                if shown > 0 {
                    ui.add_space(9.0_f32);
                }
                shown += 1;
                let val_ink = p.ink(vad_semantic_hue(slot.key, value));
                ui.horizontal_wrapped(|ui| {
                    ui.strong(slot.label);
                    ui.label(
                        RichText::new(format!("{value:+.2}"))
                            .monospace()
                            .size(12.5_f32)
                            .strong()
                            .color(val_ink),
                    );
                    ui.small(vad_micro_label(slot.key, value));
                    match slot.coupled_flag {
                        Some(true) => tip_badge(
                            ui,
                            &if slot.coupled_outputs.is_empty() {
                                "● Coupled".to_owned()
                            } else {
                                format!("● {}", slot.coupled_outputs.len())
                            },
                            TEAL,
                            Some("Nonzero parameter paths connect this affect input to output inclinations"),
                        ),
                        Some(false) => tip_badge(
                            ui,
                            "○ Uncoupled",
                            p.muted,
                            Some("No nonzero weights connect this affect input to output inclinations in the active model"),
                        ),
                        None => {}
                    }
                });
                let (bar_rect, bar_resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 6.0_f32),
                    egui::Sense::hover(),
                );
                let mid = bar_rect.center().x;
                let end =
                    mid + (value.clamp(-1.0_f64, 1.0_f64) as f32) * (bar_rect.width() * 0.5_f32);
                let painter = ui.painter();
                painter.rect_filled(bar_rect, 2, p.field);
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(mid.min(end), bar_rect.top()),
                        egui::pos2(mid.max(end), bar_rect.bottom()),
                    ),
                    2,
                    val_ink,
                );
                painter.line_segment(
                    [
                        egui::pos2(mid, bar_rect.top() - 1.0_f32),
                        egui::pos2(mid, bar_rect.bottom() + 1.0_f32),
                    ],
                    Stroke::new(1.0_f32, p.muted),
                );
                bar_resp.on_hover_text(format!(
                    "{}: {:+.3} ({} −1 … +1 {})",
                    slot.label, value, slot.low, slot.high
                ));
                if !slot.coupled_outputs.is_empty() {
                    ui.add_space(3.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Couples →").small().color(p.muted));
                        for out_axis in &slot.coupled_outputs {
                            tip_badge(
                                ui,
                                &title(out_axis),
                                PURPLE,
                                output_meaning(contract, out_axis),
                            );
                        }
                    });
                }
                if let Some(interp) = slot.interpretation {
                    ui.add_space(3.0_f32);
                    let row = egui::Frame::NONE
                        .inner_margin(egui::Margin {
                            left: 8,
                            right: 2,
                            top: 1,
                            bottom: 1,
                        })
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(interp).small().color(p.muted))
                                    .wrap(),
                            );
                        });
                    let r = row.response.rect;
                    ui.painter().line_segment(
                        [
                            egui::pos2(r.left() + 2.0_f32, r.top() + 2.0_f32),
                            egui::pos2(r.left() + 2.0_f32, r.bottom() - 2.0_f32),
                        ],
                        Stroke::new(2.0_f32, val_ink.gamma_multiply(0.85_f32)),
                    );
                }
            }
        }
    });
    true
}

fn humanize_driver(raw: &str, contract: &FeatureContract) -> String {
    let is_axis_id = |tok: &str| {
        contract.inputs.iter().any(|a| a.id == tok)
            || contract.outputs.iter().any(|a| a.id == tok)
            || (tok.contains('_')
                && tok
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                && tok.bytes().any(|b| b.is_ascii_lowercase()))
    };
    let mut out = String::with_capacity(raw.len() + 8);
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let tok = &raw[start..i];
            if is_axis_id(tok) {
                out.push_str(&title(tok));
                if raw[i..].starts_with(".known")
                    && !bytes
                        .get(i + 6)
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    out.push_str(" · known");
                    i += 6;
                }
            } else if (start == 0 && matches!(tok, "bias" | "direct" | "hidden"))
                || (tok == "hidden" && bytes.get(i) == Some(&b'['))
            {
                out.push_str(&title(tok));
            } else {
                out.push_str(tok);
            }
        } else if raw[i..].starts_with("->") {
            out.push('→');
            i += 2;
        } else if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn show_shifts_card(
    ui: &mut Ui,
    heading: &str,
    subtitle: &str,
    shifts: &[ShiftEntry],
    reversed_label: &str,
    reversed_tip: &str,
    contract: &FeatureContract,
    p: theme::Palette,
) -> bool {
    if shifts.is_empty() {
        return false;
    }
    let amber_ink = p.ink(AMBER);
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section(ui, heading, subtitle);
        for (idx, shift) in shifts.iter().take(6).enumerate() {
            if idx > 0 {
                ui.add_space(6.0_f32);
            }
            let arrow = if shift.delta >= 0.0 { "▲" } else { "▼" };
            let delta_tint = if shift.delta >= 0.0 {
                TEAL
            } else {
                theme::ACCENT
            };
            let formatted_drivers: Vec<String> = shift
                .driven_by
                .iter()
                .map(|d| humanize_driver(d, contract))
                .collect();
            let drivers_tip = if formatted_drivers.is_empty() {
                None
            } else {
                Some(format!(
                    "Forward contributors:\n{}",
                    formatted_drivers.join("\n")
                ))
            };
            let delta_tip = match &drivers_tip {
                Some(d) => format!(
                    "{}: {:+.3} → {:+.3} ({:+.3})\n\n{d}",
                    title(&shift.axis),
                    shift.from,
                    shift.current,
                    shift.delta
                ),
                None => format!(
                    "{}: {:+.3} → {:+.3} ({:+.3})",
                    title(&shift.axis),
                    shift.from,
                    shift.current,
                    shift.delta
                ),
            };
            let draw_row = |ui: &mut Ui| {
                ui.horizontal_wrapped(|ui| {
                    let axis_lbl = ui.strong(title(&shift.axis));
                    if let Some(m) = output_meaning(contract, &shift.axis) {
                        axis_lbl.on_hover_text(m);
                    }
                    ui.monospace(format!("{:+.2} → {:+.2}", shift.from, shift.current));
                    tip_badge(
                        ui,
                        &format!("{arrow} {:+.2}", shift.delta),
                        delta_tint,
                        Some(&delta_tip),
                    );
                    if shift.reversed {
                        tip_badge(ui, reversed_label, AMBER, Some(reversed_tip));
                    }
                });
                if !formatted_drivers.is_empty() {
                    let tip_str = drivers_tip.as_deref().unwrap_or("");
                    for driver in formatted_drivers.iter().take(2) {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("↳ {driver}"))
                                    .size(12.0_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        )
                        .on_hover_text(tip_str);
                    }
                    if formatted_drivers.len() > 2 {
                        let extra = formatted_drivers.len() - 2;
                        ui.label(
                            RichText::new(format!(
                                "+{extra} more contributor{} (hover)",
                                if extra == 1 { "" } else { "s" }
                            ))
                            .small()
                            .color(p.muted),
                        )
                        .on_hover_text(tip_str);
                    }
                }
            };
            if shift.reversed {
                egui::Frame::new()
                    .fill(amber_ink.gamma_multiply(0.08_f32))
                    .stroke(Stroke::new(1.0_f32, amber_ink.gamma_multiply(0.32_f32)))
                    .corner_radius(5)
                    .inner_margin(egui::Margin::symmetric(7, 5))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        draw_row(ui);
                    });
            } else {
                draw_row(ui);
            }
        }
    });
    true
}

fn disposition_color(kind: &str, p: theme::Palette) -> Color32 {
    match kind {
        "supported" | "confirmed" | "adopted" | "change" | "activate" => TEAL,
        "trial" | "observed" | "practice" | "next_time" | "revisit" => PURPLE,
        "refuted" | "rejected" | "rollback" | "closed" => theme::ACCENT,
        "defer" | "deferred" | "open" | "undecided" => theme::BLUE,
        _ => p.muted,
    }
}

struct BehavioralStance {
    leading_drives: Vec<String>,
    restrained_axes: Vec<String>,
    discretionary_effect: String,
}

struct LatestStance {
    stance: BehavioralStance,
    accepted_utc: String,
    judgment_reason: String,
    response_ref: String,
    has_character_use: bool,
    decision: Value,
}

enum StanceAction {
    TracePaths,
    InspectDecision,
}

fn tab_text(
    ui: &Ui,
    label: &str,
    count: usize,
    selected: bool,
    p: theme::Palette,
) -> egui::WidgetText {
    if count == 0 {
        return label.into();
    }
    let button_font = egui::TextStyle::Button.resolve(ui.style());
    let primary_color = if selected {
        ui.visuals().widgets.active.fg_stroke.color
    } else {
        p.text
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(
        label,
        0.0_f32,
        egui::TextFormat {
            font_id: button_font.clone(),
            color: primary_color,
            ..Default::default()
        },
    );
    job.append(
        &format!(" · {count}"),
        0.0_f32,
        egui::TextFormat {
            font_id: button_font,
            color: p.muted,
            ..Default::default()
        },
    );
    job.into()
}

fn clean_stance_axis(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['↑', '↓'])
        .trim()
        .replace('_', " ")
}

fn stance_axis_id(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['↑', '↓', '+', '-'])
        .trim()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn parse_behavioral_stance(value: &Value) -> Option<BehavioralStance> {
    let obj = value.as_object()?;
    let list = |key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|raw| !clean_stance_axis(raw).is_empty())
            .map(str::to_owned)
            .collect()
    };
    let leading_drives = list("leading_drives");
    let restrained_axes = list("restrained_axes");
    let discretionary_effect = obj
        .get("discretionary_effect")
        .and_then(Value::as_str)
        .map(|raw| {
            raw.trim()
                .trim_matches(|c| matches!(c, '"' | '“' | '”'))
                .trim()
                .to_owned()
        })
        .unwrap_or_default();
    if leading_drives.is_empty()
        && restrained_axes.is_empty()
        && discretionary_effect.is_empty()
    {
        return None;
    }
    Some(BehavioralStance {
        leading_drives,
        restrained_axes,
        discretionary_effect,
    })
}

fn show_latest_stance_card(
    ui: &mut Ui,
    latest: &LatestStance,
    contract: &FeatureContract,
    hue: Color32,
    p: theme::Palette,
) -> Option<StanceAction> {
    let stance = &latest.stance;
    let dark = palette_is_dark(p);
    let spine_ink = p.ink(hue);
    let subtitle = latest
        .accepted_utc
        .get(5..16)
        .map(|ts| format!("{ts} UTC"))
        .unwrap_or_else(|| "Latest decision".to_owned());
    let mut action = None;
    let card_resp = card(ui)
        .inner_margin(egui::Margin {
            left: 16,
            right: 12,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            section(ui, "Latest behavioral stance", &subtitle);
            let mut has_drives = false;
            let mut has_body = false;
            if !stance.leading_drives.is_empty() || !stance.restrained_axes.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for raw in &stance.leading_drives {
                        let clean = clean_stance_axis(raw);
                        if clean.is_empty() {
                            continue;
                        }
                        let axis_id = stance_axis_id(raw);
                        let tip = match output_meaning(contract, &axis_id) {
                            Some(meaning) => format!("Leading drive · {meaning}"),
                            None => "Leading drive on latest decision".to_owned(),
                        };
                        tip_badge(ui, &format!("↑ {}", title(&clean)), TEAL, Some(&tip));
                    }
                    for raw in &stance.restrained_axes {
                        let clean = clean_stance_axis(raw);
                        if clean.is_empty() {
                            continue;
                        }
                        let axis_id = stance_axis_id(raw);
                        let tip = match output_meaning(contract, &axis_id) {
                            Some(meaning) => format!("Restrained axis · {meaning}"),
                            None => "Restrained axis on latest decision".to_owned(),
                        };
                        tip_badge(ui, &format!("↓ {}", title(&clean)), AMBER, Some(&tip));
                    }
                });
                has_drives = true;
                has_body = true;
            }
            if !stance.discretionary_effect.is_empty() {
                if has_drives {
                    let (conn_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 18.0_f32),
                        egui::Sense::hover(),
                    );
                    let cx = conn_rect.left() + 14.0_f32;
                    let conn_ink =
                        spine_ink.gamma_multiply(if dark { 0.78_f32 } else { 0.85_f32 });
                    let painter = ui.painter();
                    painter.line_segment(
                        [
                            egui::pos2(cx, conn_rect.top() + 1.0_f32),
                            egui::pos2(cx, conn_rect.center().y - 3.5_f32),
                        ],
                        Stroke::new(1.25_f32, conn_ink),
                    );
                    painter.text(
                        egui::pos2(cx, conn_rect.center().y + 1.5_f32),
                        egui::Align2::CENTER_CENTER,
                        "↓",
                        FontId::proportional(11.5_f32),
                        conn_ink,
                    );
                    painter.text(
                        egui::pos2(cx + 11.0_f32, conn_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "shapes discretionary voice",
                        FontId::proportional(10.5_f32),
                        p.muted,
                    );
                } else if has_body {
                    ui.add_space(6.0_f32);
                }
                let quote_well = egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(
                        1.0_f32,
                        p.border
                            .lerp_to_gamma(spine_ink, if dark { 0.30_f32 } else { 0.34_f32 }),
                    ))
                    .corner_radius(7)
                    .inner_margin(egui::Margin {
                        left: 26,
                        right: 12,
                        top: 9,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(&stance.discretionary_effect)
                                    .italics()
                                    .size(14.5_f32)
                                    .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                let qr = quote_well.response.rect;
                let q_painter = ui.painter_at(qr);
                q_painter.text(
                    egui::pos2(qr.left() + 8.0_f32, qr.top() + 2.0_f32),
                    egui::Align2::LEFT_TOP,
                    "“",
                    FontId::new(28.0_f32, egui::FontFamily::Name("Studio display".into())),
                    spine_ink.gamma_multiply(if dark { 0.36_f32 } else { 0.28_f32 }),
                );
                has_body = true;
            }
            let judgment_line = latest
                .judgment_reason
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let effect_norm = stance
                .discretionary_effect
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let judgment_norm = judgment_line
                .trim_matches(|c| matches!(c, '"' | '“' | '”'))
                .trim();
            if !judgment_norm.is_empty() && !judgment_norm.eq_ignore_ascii_case(&effect_norm) {
                if has_body {
                    ui.add_space(6.0_f32);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    ui.label(
                        RichText::new("Action →")
                            .size(theme::SMALL_TEXT - 0.5_f32)
                            .strong()
                            .color(p.ink(TEAL)),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&judgment_line)
                                .size(theme::SMALL_TEXT - 0.5_f32)
                                .color(p.muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&latest.judgment_reason);
                });
                has_body = true;
            }
            if latest.has_character_use || !latest.response_ref.is_empty() {
                if has_body {
                    ui.add_space(8.0_f32);
                }
                ui.horizontal_wrapped(|ui| {
                    if latest.has_character_use
                        && ui
                            .small_button("Trace neural paths…")
                            .on_hover_text(
                                "Inspect the forward pathways from appraisal inputs through hidden units into this decision",
                            )
                            .clicked()
                    {
                        action = Some(StanceAction::TracePaths);
                    }
                    if !latest.response_ref.is_empty()
                        && ui
                            .small_button("Inspect decision ↗")
                            .on_hover_text("Open the complete retained decision record")
                            .clicked()
                    {
                        action = Some(StanceAction::InspectDecision);
                    }
                });
            }
        });
    let cr = card_resp.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(cr.left() + 1.0_f32, cr.top() + 6.0_f32),
            egui::pos2(cr.left() + 4.0_f32, cr.bottom() - 6.0_f32),
        ),
        2,
        spine_ink,
    );
    action
}

impl App {
    fn evaluation(&self, view: InputView) -> Option<(Evaluation, bool)> {
        let character = self.snapshot.characters.get(&self.persona)?;
        let part = self.participation(&self.persona);
        let recorded = part["last_evaluation"]
            .as_str()
            .and_then(|r| self.snapshot.evaluations.get(r));
        let contextual = match view {
            InputView::Baseline => false,
            InputView::Recorded => true,
            InputView::Next => {
                let key = (self.work.clone(), self.persona.clone());
                match Basis::observed(&part, self.snapshot.appraisal_provenance.get(&key)) {
                    Basis::Contextual => true,
                    Basis::Baseline => false,
                    _ => return None,
                }
            }
        };
        if contextual {
            let evaluation = recorded?;
            if view == InputView::Next && evaluation.model != character.baseline.model {
                return None;
            }
            Some((evaluation.clone(), true))
        } else {
            Some((character.baseline.clone(), false))
        }
    }

    fn appraisal_origin(&mut self, ui: &mut Ui, compact: bool) {
        let key = (self.work.clone(), self.persona.clone());
        let part = self.participation(&self.persona);
        let provenance = self.snapshot.appraisal_provenance.get(&key);
        let opened = ui
            .push_id(("appraisal-origin", &key), |ui| {
                appraisal::panel(ui, &part, provenance, compact, |id| {
                    self.label(id).to_owned()
                })
            })
            .inner;
        if let Some(reference) = opened {
            self.open_resource(ui.ctx(), reference);
        }
    }

    fn sync_character_input(&mut self, ui: &Ui) {
        let manual_id = egui::Id::new((
            "character-input-manual",
            &self.root,
            &self.persona,
            &self.work,
        ));
        if let Some(chosen) = ui.data(|data| data.get_temp::<InputView>(manual_id)) {
            self.character_input = chosen;
            return;
        }
        let next_is_contextual = self
            .evaluation(InputView::Next)
            .is_some_and(|(_, contextual)| contextual);
        let recorded_is_contextual =
            self.evaluation(InputView::Recorded)
                .is_some_and(|(eval, contextual)| {
                    contextual && eval.appraisal.features.values().any(|f| f.value.is_some())
                });
        self.character_input = if !next_is_contextual && recorded_is_contextual {
            InputView::Recorded
        } else {
            InputView::Next
        };
    }

    fn character_view_options(&mut self, ui: &mut Ui) {
        self.sync_character_input(ui);
        let manual_id = egui::Id::new((
            "character-input-manual",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let mut manual_click = false;
        ui.horizontal_wrapped(|ui| {
            for (view, label) in [
                (InputView::Next, "Next input"),
                (InputView::Recorded, "Recorded appraisal"),
                (InputView::Baseline, "Baseline"),
            ] {
                let resp = ui.selectable_value(&mut self.character_input, view, label);
                if resp.clicked() || resp.changed() {
                    manual_click = true;
                }
            }
        });
        if manual_click {
            ui.data_mut(|data| data.insert_temp(manual_id, self.character_input));
        }
    }

    fn character_history(&self, ui: &Ui) -> Option<Arc<CharacterHistory>> {
        let recent: Vec<&Value> = self
            .character_decisions
            .iter()
            .rev()
            .filter(|d| d["actor"] == self.persona && d["work"] == self.work)
            .filter(|d| d["character_use"].is_string() || !s(d, "request").is_empty())
            .take(3)
            .collect();
        if recent.is_empty() {
            return None;
        }
        let id = egui::Id::new((
            "character-lab-history",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let owned_refs = || -> (Vec<String>, Vec<(Option<String>, String)>) {
            let keys = recent
                .iter()
                .copied()
                .map(|d| s(d, "invocation").to_owned())
                .collect();
            let refs = recent
                .iter()
                .copied()
                .map(|d| {
                    (
                        d["character_use"].as_str().map(str::to_owned),
                        s(d, "request").to_owned(),
                    )
                })
                .collect();
            (keys, refs)
        };
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let mut repaint_after = None;
        let result = ui.data_mut(|data| {
            let holder = data.get_temp_mut_or_insert_with(id, || {
                let (keys, refs) = owned_refs();
                CharacterHistorySlot {
                    keys,
                    pending: spawn_character_history_load(self.root.clone(), refs, ctx.clone()),
                    last: None,
                    retry_after: None,
                }
            });
            match holder.pending.get() {
                Some(Some(loaded)) => {
                    if holder
                        .last
                        .as_ref()
                        .is_none_or(|prev| !Arc::ptr_eq(prev, loaded))
                    {
                        holder.last = Some(Arc::clone(loaded));
                    }
                    holder.retry_after = None;
                }
                Some(None) => {
                    if holder.retry_after.is_none() {
                        holder.retry_after = Some(now + Duration::from_secs(2));
                    }
                }
                None => {}
            }
            let keys_match = holder.keys.len() == recent.len()
                && holder
                    .keys
                    .iter()
                    .zip(recent.iter().copied())
                    .all(|(k, d)| k.as_str() == s(d, "invocation"));
            let retry_due = matches!(holder.pending.get(), Some(None))
                && holder.retry_after.is_some_and(|at| now >= at);
            if !keys_match || retry_due {
                let (keys, refs) = owned_refs();
                holder.keys = keys;
                holder.retry_after = None;
                holder.pending =
                    spawn_character_history_load(self.root.clone(), refs, ctx.clone());
            } else if let Some(at) = holder.retry_after {
                repaint_after = Some(at.saturating_duration_since(now));
            }
            holder.last.clone()
        });
        if let Some(delay) = repaint_after {
            ctx.request_repaint_after(delay);
        }
        result
    }

    pub(super) fn show_inspector_window(&mut self, ctx: &egui::Context) {
        if !self.inspector_window { return; }
        let mut open = true;
        let bounds = ctx.content_rect();
        // The compact workspace uses a floating inspector. Its previous size
        // cannot be trusted after zoom or viewport changes.
        let width = (bounds.width() - 40.0_f32).max(1.0_f32);
        egui::Window::new("Inspector")
            .open(&mut open)
            .min_width(1.0_f32)
            .max_width(width)
            .default_width(330.0_f32.min(width))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height((bounds.height() - 100.0_f32).max(80.0_f32))
                    .auto_shrink([false,true])
                    .show(ui, |ui| self.inspector(ui));
            });
        self.inspector_window = open;
    }

    pub(super) fn inspector_panel(&mut self, ctx: &egui::Context) {
        let p = theme::Palette::new(self.layout.dark);
        let panel = egui::SidePanel::right("studio-inspector")
            .resizable(true)
            .default_width(self.layout.right_width)
            .width_range(260.0_f32..=460.0_f32)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(14))
            .show(ctx, |ui| {
                eyebrow(ui, "Inspector");
                ui.add_space(12.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt("inspector-body")
                    .show(ui, |ui| self.inspector(ui));
            });
        self.layout.right_width = panel.response.rect.width();
    }
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        if self.layout.editor == Editor::Artifacts && !self.selected_reference.is_empty() {
            self.artifact_inspector(ui);
            return;
        }
        let person = self.selected_person();
        if person.is_null() {
            ui.weak("Select a persona in the outliner.");
            return;
        }
        let p = theme::palette(ui);
        let label = s(&person, "label");
        let color = self.color(&self.persona);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        ui.horizontal(|ui| {
            let (av_rect, _) =
                ui.allocate_exact_size(egui::vec2(46.0_f32, 46.0_f32), egui::Sense::hover());
            self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter);
            ui.vertical(|ui| {
                ui.heading(label);
                ui.label(
                    RichText::new(self.persona_state(&self.persona))
                        .small()
                        .color(p.ink(color)),
                );
            });
        });
        ui.add_space(15.0_f32);
        eyebrow(ui, "Reasoning model");
        ui.add_space(4.0_f32);
        ui.strong(s(&person["provider"], "model"));
        ui.small(format!(
            "{} reasoning · {}",
            s(&person["provider"], "effort"),
            s(&person, "lifecycle")
        ));
        if ui.small_button("Change reasoning settings…").clicked() {
            if let Some(record) = self.records("personas").iter().find(|p| p["body"]["id"] == self.persona) {
                self.dialog = Some(Dialog::Reasoning { persona:self.persona.clone(),
                    expected:format!("persona:{}@{}",self.persona,record["reference"]["revision"]),
                    model:s(&person["provider"],"model").into(),effort:s(&person["provider"],"effort").into(),
                    reason:String::new() });
            }
        }
        ui.add_space(14.0_f32);
        let part = self.participation(&self.persona);
        let epoch = person["epoch"].as_u64().unwrap_or(0);
        ui.horizontal(|ui| {
            if epoch > 0 {
                theme::badge(ui, &format!("Epoch {epoch}"), color);
            } else {
                theme::badge(ui, "Not yet activated", p.muted);
            }
            ui.small(counted(part["turn"].as_u64().unwrap_or(0), "decision", "decisions"));
        });
        if !s(&part["last_judgment"], "reason").is_empty() {
            ui.collapsing("Current work & intention", |ui| {
                ui.label(s(&part["last_judgment"], "reason"));
                ui.add_space(5.0_f32);
                ui.weak(s(&part["continuation"], "purpose"));
            });
        }
        ui.add_space(16.0_f32);
        section(ui, "Character inclinations", "−1 … +1");
        if self.snapshot.characters.contains_key(&self.persona) {
            self.appraisal_origin(ui, true);
            if let Some((evaluation, _)) = self.evaluation(InputView::Next) {
                ui.add_space(8.0_f32);
                self.output_bars(ui, &evaluation, true);
            }
        } else {
            ui.weak("The persona has not activated a character model yet.");
        }
        ui.add_space(12.0_f32);
        if ui
            .add_sized(
                [ui.available_width(), 32.0_f32],
                theme::primary("Open Character Lab →"),
            )
            .clicked()
        {
            self.layout.editor = Editor::Character;
        }
        ui.add_space(12.0_f32);
        ui.collapsing("Starting profile", |ui| {
            ui.small(format!("Attributed to {}", s(&person, "seed_author")));
            ui.label(s(&person, "seed"));
        });
    }
    fn render_history(&self, ui:&mut Ui, metadata:&Value) -> Option<String> {
        let content=metadata["blob"].as_str().map(|digest|format!("object:{digest}"));
        let runs=self.model_renders.get(&self.selected_reference)
            .or_else(||content.as_ref().and_then(|reference|self.model_renders.get(reference)))?;
        let mut open=None;
        ui.add_space(10.0_f32);
        for &index in runs.iter().rev() {
            let event=&self.events[index];
            let result=&event["tool_outcome"];
            let newest=Some(&index)==runs.last();
            let by=if event["kind"]=="operator_render" {format!("Operator · {}",s(event,"actor"))} else {self.label(s(event,"actor")).to_owned()};
            egui::CollapsingHeader::new(format!("{} · {by}",s(result,"label")))
                .id_salt(("cad-render",&self.selected_reference,index)).default_open(newest).show(ui,|ui|{
                    ui.small(s(event,"created_utc"));
                    if let Some(version)=result["compiler_version"].as_str() { ui.small(version); }
                    let geometry=&result["geometry"];
                    if let Some(triangles)=geometry["triangles"].as_u64() {
                        ui.strong(counted(triangles, "triangle", "triangles"));
                        egui::Grid::new(("mesh-bounds",index)).spacing([9.0_f32, 2.0_f32]).show(ui,|ui|{
                            for label in ["Axis","Min","Max","Span"] { ui.small(label); }
                            ui.end_row();
                            for (axis,name) in ["X","Y","Z"].iter().enumerate() {
                                ui.strong(*name);
                                for key in ["minimum","maximum","span"] {
                                    if let Some(v)=geometry[key][axis].as_f64() {ui.monospace(format!("{v:.2}")).on_hover_text(v.to_string());}
                                }
                                ui.end_row();
                            }
                        });
                        ui.small("Model coordinates · STL stores no unit");
                    }
                    if let Some(error)=result["error"].as_str() { ui.label(error); }
                    for key in ["warnings","errors"] {
                        for line in result[key].as_array().into_iter().flatten().filter_map(Value::as_str) {
                            ui.small(line);
                        }
                    }
                    ui.horizontal_wrapped(|ui|{
                        for (key,label) in [("mesh","Open mesh"),("source","Editable source"),("result","Render receipt"),("diagnostics","Compiler log"),("installation","Compiler")] {
                            if let Some(reference)=result[key].as_str() {
                                if reference!=self.selected_reference && Some(reference)!=content.as_deref() && ui.small_button(label).clicked() {open=Some(reference.to_owned());}
                            }
                        }
                    });
                });
        }
        open
    }
    fn artifact_inspector(&mut self, ui: &mut Ui) {
        let asset = self
            .snapshot
            .assets
            .iter()
            .find(|a| a["reference"] == self.selected_reference)
            .cloned();
        let metadata = asset
            .as_ref()
            .map(|a| a["body"].clone())
            .filter(|_| self.preview_metadata.is_null())
            .unwrap_or_else(|| self.preview_metadata.clone());
        theme::glyph(ui, Icon::Files, theme::ACCENT);
        ui.add_space(8.0_f32);
        let path = s(&metadata, "path");
        ui.add(egui::Label::new(RichText::new(if path.is_empty() {
            match metadata["kind"].as_str() { _ if metadata["view"]=="provider_receipt_metadata" => "Provider receipt metadata", Some("job") => "Background command", Some("control") => "Execution control", Some("installation")=>"Installed program", Some("command_run")=>"Execution receipt", _ if metadata["format"]=="stl"=>"STL mesh", _ if self.model_renders.contains_key(&self.selected_reference)=>"OpenSCAD render receipt", _ => "Exact resource" }
        } else {
            path.rsplit('/').next().unwrap_or(path)
        }).size(18.0_f32).strong()).wrap());
        if !path.is_empty() && metadata["source_record"].is_null() {
            ui.add(egui::Label::new(RichText::new(path).small().weak()).wrap());
        }
        ui.add_space(12.0_f32);
        if !s(&metadata, "owner").is_empty() {
            theme::property(ui, "Owner", self.label(s(&metadata, "owner")));
        }
        if let Some(asset) = &asset {
            theme::property(ui, "Version", &asset["revision"].to_string());
            theme::property(ui, "Size", &asset_size(asset));
            theme::property(
                ui,
                "Retained",
                &time_label(asset["created"].as_i64().unwrap_or(0)),
            );
        }
        ui.add_space(12.0_f32);
        if let Some(reference)=self.render_history(ui,&metadata) { self.open_resource(ui.ctx(),reference); return; }
        eyebrow(ui, "Exact reference");
        ui.add(
            egui::Label::new(
                RichText::new(&self.selected_reference)
                    .monospace()
                    .size(11.0_f32),
            )
            .wrap(),
        );
        if ui.small_button("Copy reference").clicked() {
            ui.ctx().copy_text(self.selected_reference.clone());
        }
        if let Some(digest) = metadata["blob"].as_str().or_else(|| metadata["record_digest"].as_str()) {
            ui.add_space(12.0_f32);
            eyebrow(ui, if metadata["blob"].is_string() { "File SHA-256" } else { "Record SHA-256" });
            ui.add(egui::Label::new(RichText::new(digest).monospace().size(11.0_f32).weak()).wrap());
        }
        if metadata["kind"] == "control" {
            let control = &metadata["control"];
            ui.add_space(15.0_f32);
            ui.label(RichText::new("Control state").strong());
            ui.weak("At this recorded revision");
            for (label, value) in [
                ("Scope", s(control, "scope").to_owned()),
                ("State", title(s(control, "state"))),
                ("Control revision", control["revision"].to_string()),
                ("Changed by", s(&control["origin"], "actor").to_owned()),
                ("Origin", s(&control["origin"], "kind").to_owned()),
                ("Recorded", control["updated"].as_i64().map(time_label).unwrap_or_default()),
            ] {
                ui.add_space(5.0_f32);
                ui.label(RichText::new(label).small().weak());
                ui.add(egui::Label::new(value).wrap());
            }
            ui.add_space(8.0_f32);
            ui.label(s(control, "reason"));
            ui.weak("A control change is separate from process termination and participation resumption.");
            if let Some(reference) = control["previous"]["record"].as_str() {
                if ui.button("Open previous control record").clicked() { self.open_resource(ui.ctx(), reference.into()); }
            }
            return;
        }
        if let Some(receipt) = metadata["command_run"].as_str() {
            ui.add_space(12.0_f32);
            section(ui, if metadata["command_file_role"]=="outputs" {"Produced by"} else {"Supplied to"}, "");
            ui.strong(s(&metadata,"command_name"));
            ui.label(format!("{} · {}",s(&metadata,"command_origin"),self.label(s(&metadata,"command_actor"))));
            if let Some(code)=metadata["command_exit"].as_i64(){ui.small(format!("Exit {code}"));}
            if ui.add_enabled(!self.busy,egui::Button::new("Open execution receipt")).clicked() {
                let command=self.command_bench.locate(receipt.into());
                self.command(ui.ctx(),command);
            }
            return;
        }
        if let Some(source) = metadata["source_record"].as_str() {
            ui.add_space(12.0_f32);
            section(ui, "Attached to", "");
            let label = if source.starts_with("work:") {
                format!("Brief revision {}", source.rsplit_once('@').map_or("", |(_, rev)| rev))
            } else if source.starts_with("human_request:") {
                "Human request report".to_owned()
            } else {
                "Recorded exchange".to_owned()
            };
            if ui.link(label).on_hover_text(source).clicked() {
                self.open_resource(ui.ctx(), source.to_owned());
            }
            if let Some(bytes) = metadata["bytes"].as_u64() {
                ui.small(counted(bytes, "byte", "bytes"));
            }
            return;
        }
        if metadata["kind"] == "job" {
            let job = &metadata["job"];
            ui.add_space(15.0_f32);
            section(ui, "Execution", "At this recorded revision");
            theme::property(ui, "Version", &metadata["version"].to_string());
            ui.strong(match s(job, "state") {
                "submitted" => "Submitted; launch not yet recorded",
                "running" => "Process running",
                "completed" => "Terminal result recorded",
                "not_started" => "Process not started",
                "uncertain" => "Outcome uncertain",
                state => state,
            });
            for (field, label) in [("submitted", "Submitted"), ("started", "Launched"), ("finished", "Finished")] {
                if let Some(time) = job[field].as_i64() {
                    theme::property(ui, label, &time_label(time));
                }
            }
            if let Some(reason) = job["cancellation"]["reason"].as_str() {
                ui.label(format!("Cancellation requested: {reason}"));
            }
            for (field, label) in [("input", "Open command input"), ("result", "Open terminal receipt")] {
                if let Some(reference) = job[field].as_str() {
                    if ui.button(label).clicked() { self.open_resource(ui.ctx(), reference.into()); }
                }
            }
            let identity = self.selected_reference.rsplit_once('@').map(|(id, _)| id);
            let latest = self.snapshot.status["jobs"].as_array().into_iter().flatten()
                .filter_map(|job| job["reference"].as_str())
                .find(|reference| reference.rsplit_once('@').map(|(id, _)| id) == identity)
                .map(str::to_owned);
            if let Some(reference) = latest.filter(|reference| reference != &self.selected_reference) {
                if ui.button("Open latest job revision").clicked() { self.open_resource(ui.ctx(), reference); }
            }
            return;
        }
        if !self.selected_reference.starts_with("asset:") {
            if metadata["format"]!="stl" {
                ui.add_space(15.0_f32);
                section(ui, "Retained record", "");
                if metadata["view"]=="provider_receipt_metadata" {
                    ui.weak("This view shows the provider audit, usage and output-item counts. The reference identifies the original receipt.");
                } else {
                    ui.weak("The preview shows this exact stored record. Later observations remain separate.");
                }
            }
            return;
        }
        ui.add_space(15.0_f32);
        section(ui, "Qualifications", "From the author");
        let qualifications = metadata["qualifications"].as_array();
        if qualifications.is_none_or(|v| v.is_empty()) {
            ui.weak("No qualifications are recorded on this resource.");
        }
        for q in qualifications.into_iter().flatten() {
            ui.label(format!("• {}", q.as_str().unwrap_or("")));
            ui.add_space(4.0_f32);
        }
        let mut selected_result = None;
        if let Some(runs) = self.program_runs.get(&self.selected_reference) {
            ui.add_space(10.0_f32);
            egui::CollapsingHeader::new(format!("Recorded runs · {}",runs.len()))
                .id_salt(("program-runs",&self.selected_reference)).default_open(runs.len()==1)
                .show(ui,|ui| {
                    for &index in runs.iter().rev() {
                        let event = &self.events[index];
                        let result=&event["tool_outcome"];
                        ui.small(format!("{} · {}",self.label(s(event,"actor")),s(result,"label")));
                        if ui.small_button(s(event,"created_utc")).on_hover_text("Open the exact execution result").clicked() {
                            selected_result=Some(s(result,"result").to_owned());
                        }
                    }
                });
        }
        if let Some(reference)=selected_result { self.open_resource(ui.ctx(),reference); return; }
        if let Some(cues) = metadata["cues"].as_array() {
            ui.add_space(12.0_f32);
            eyebrow(ui, "Discovery cues");
            let cue_color = theme::palette(ui).ink(theme::ACCENT);
            for cue in cues {
                ui.add(egui::Label::new(RichText::new(cue.as_str().unwrap_or("")).small().color(cue_color)).wrap());
            }
        }
        let deliveries: Vec<Value> = self
            .records("deliveries")
            .iter()
            .filter(|d| {
                d["body"]["artifacts"].as_array().is_some_and(|a| {
                    a.iter()
                        .any(|r| r == &Value::String(self.selected_reference.clone()))
                })
            })
            .cloned()
            .collect();
        ui.add_space(15.0_f32);
        section(ui, "Delivery status", "");
        if deliveries.is_empty() {
            ui.weak("Retained working artifact. No delivery includes this exact revision.");
        }
        for d in deliveries {
            let b = &d["body"];
            ui.strong(s(b, "title"));
            theme::badge(ui, s(b, "scope"), theme::ACCENT);
            self.delivery_review(ui, &d);
            ui.label(s(b, "supported_use"));
            ui.add_space(8.0_f32);
        }
    }
    pub(super) fn character(&mut self, ui: &mut Ui) {
        eyebrow(ui, "Character Lab");
        ui.horizontal_wrapped(|ui| {
            ui.heading("Character models");
            if ui.button("Character Atlas →").on_hover_text("Compare people and generations on the same input").clicked() {
                self.layout.editor = Editor::Atlas;
            }
        });
        let p = theme::palette(ui);
        ui.add_space(10.0_f32);
        ui.horizontal_wrapped(|ui| {
            for person_rec in self.records("personas").to_vec() {
                let b = &person_rec["body"];
                let id = s(b, "id");
                let ep = b["epoch"].as_u64().unwrap_or(0);
                let label = if ep > 0 {
                    format!("{}  E{ep}", s(b, "label"))
                } else {
                    s(b, "label").to_owned()
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new(label).color(p.ink(self.color(id))))
                            .selected(self.persona == id),
                    )
                    .clicked()
                {
                    self.persona = id.into();
                }
            }
            if self.home_index.activities.len() > 1 {
                ui.add_space(12.0_f32);
                ui.small("Activity context");
                let cur_title = home::short_text(self.task_title(), 38);
                let mut picked_work = None;
                egui::ComboBox::from_id_salt("character-lab-activity")
                    .selected_text(cur_title)
                    .width(240.0_f32)
                    .show_ui(ui, |ui| {
                        for act in &self.home_index.activities {
                            if ui
                                .selectable_label(act.id == self.work, home::short_text(&act.title, 48))
                                .on_hover_text(&act.title)
                                .clicked()
                            {
                                picked_work = Some(act.id.clone());
                            }
                        }
                    });
                if let Some(work) = picked_work {
                    self.select_activity(&work);
                }
            }
        });
        let person = self.selected_person();
        let Some(character) = self.snapshot.characters.get(&self.persona).cloned() else {
            ui.add_space(20.0_f32);
            ui.weak("The selected persona has no active numerical character model yet.");
            return;
        };
        let epoch = person["epoch"].as_u64().unwrap_or(0);
        let revision_activations = self
            .events
            .iter()
            .filter(|e| e["kind"] == "model_changed" && e["actor"] == self.persona)
            .count();
        let revision_candidates = self
            .snapshot
            .candidates
            .iter()
            .filter(|c| c["body"]["owner"] == self.persona)
            .count();
        let revision_count = if revision_activations > 0 {
            revision_activations
        } else {
            revision_candidates
        };
        let dev_questions = self
            .records("development")
            .iter()
            .filter(|q| q["body"]["owner"] == self.persona)
            .count();
        let dev_decisions = self
            .character_decisions
            .iter()
            .filter(|d| {
                d["actor"] == self.persona
                    && (self.development_all_work || d["work"] == self.work)
            })
            .count();
        let development_count = if dev_decisions > 0 {
            dev_decisions
        } else {
            dev_questions
        };
        let comparison_count = self
            .snapshot
            .assessments
            .iter()
            .filter(|r| r["owner"] == self.persona)
            .count();
        ui.add_space(12.0_f32);
        let person_label = s(&person, "label");
        let display_name = if person_label.is_empty() {
            self.label(&self.persona).to_owned()
        } else {
            person_label.to_owned()
        };
        let person_color = self.color(&self.persona);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let mut jump_to_tab: Option<usize> = None;
        ui.horizontal(|ui| {
            let (av_rect, av_resp) =
                ui.allocate_exact_size(egui::vec2(42.0_f32, 42.0_f32), egui::Sense::hover());
            self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter);
            av_resp.on_hover_text(format!("{display_name} · live character sigil"));
            ui.add_space(4.0_f32);
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&display_name)
                            .size(18.0_f32)
                            .strong()
                            .color(p.ink(person_color)),
                    );
                    if epoch > 0 {
                        theme::badge(ui, &format!("Epoch {epoch}"), person_color);
                    } else {
                        theme::badge(ui, "Not yet activated", p.muted);
                    }
                    if epoch > 1 {
                        let teal_ink = p.ink(TEAL);
                        let (target_tab, jump_tip) =
                            if comparison_count > 0 && self.character_tab != 7 {
                                (
                                    7usize,
                                    format!(
                                        "Jump to Comparisons ({}) · inspect E1 → E{epoch} behavioral proof",
                                        counted(
                                            comparison_count as u64,
                                            "recorded comparison",
                                            "recorded comparisons",
                                        )
                                    ),
                                )
                            } else {
                                (
                                    3usize,
                                    format!(
                                        "Jump to Revisions · inspect E1 → E{epoch} activation history"
                                    ),
                                )
                            };
                        let pill = egui::Button::new(
                            RichText::new(format!("E1 → E{epoch}"))
                                .size(theme::SMALL_TEXT)
                                .strong()
                                .color(teal_ink),
                        )
                        .small()
                        .fill(teal_ink.gamma_multiply(0.12_f32))
                        .stroke(Stroke::new(0.85_f32, teal_ink.gamma_multiply(0.42_f32)))
                        .wrap_mode(egui::TextWrapMode::Extend);
                        if ui
                            .add(pill)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(jump_tip)
                            .clicked()
                        {
                            jump_to_tab = Some(target_tab);
                        }
                    }
                });
                ui.small(format!(
                    "{} inputs · {} · {} outputs · {}",
                    FeatureContract::standard().inputs.len(),
                    counted(
                        character.model.hidden_units as u64,
                        "hidden unit",
                        "hidden units"
                    ),
                    FeatureContract::standard().outputs.len(),
                    counted(
                        character.model.parameters.len() as u64,
                        "stored coefficient",
                        "stored coefficients"
                    )
                ));
            });
        });
        if let Some(tab) = jump_to_tab {
            self.character_tab = tab;
        }
        ui.add_space(12.0_f32);
        let revision_tip = match (revision_activations, revision_candidates) {
            (0, 0) => None,
            (a, 0) => Some(counted(a as u64, "recorded activation", "recorded activations")),
            (0, c) => Some(counted(c as u64, "authored candidate", "authored candidates")),
            (a, c) => Some(format!(
                "{} · {}",
                counted(a as u64, "recorded activation", "recorded activations"),
                counted(c as u64, "authored candidate", "authored candidates")
            )),
        };
        let dev_scope = if self.development_all_work {
            "across all tasks"
        } else {
            "in selected task"
        };
        let development_tip = match (dev_questions, dev_decisions) {
            (0, 0) => None,
            (q, 0) => Some(counted(
                q as u64,
                "development question",
                "development questions",
            )),
            (0, d) => Some(format!(
                "{} {dev_scope}",
                counted(d as u64, "accepted decision", "accepted decisions")
            )),
            (q, d) => Some(format!(
                "{} · {} {dev_scope}",
                counted(q as u64, "development question", "development questions"),
                counted(d as u64, "accepted decision", "accepted decisions")
            )),
        };
        let comparison_tip = (comparison_count > 0).then(|| {
            counted(
                comparison_count as u64,
                "recorded behavioral comparison",
                "recorded behavioral comparisons",
            )
        });
        ui.horizontal_wrapped(|ui| {
            for (i, label) in [
                "Characteristics",
                "Network",
                "Parameters",
                "Revisions",
                "Development",
                "What if…",
                "Life history",
                "Comparisons",
                "Relationships",
            ]
            .iter()
            .enumerate()
            {
                let (count, tip) = match i {
                    3 => (revision_count, revision_tip.as_deref()),
                    4 => (development_count, development_tip.as_deref()),
                    7 => (comparison_count, comparison_tip.as_deref()),
                    _ => (0, None),
                };
                let text = tab_text(ui, label, count, self.character_tab == i, p);
                let resp = ui.selectable_value(&mut self.character_tab, i, text);
                if let Some(tip) = tip {
                    resp.on_hover_text(tip);
                }
            }
        });
        ui.separator();
        match self.character_tab {
            0 => self.character_profile(ui, &person, &character),
            1 => self.character_network(ui, &character),
            2 => self.parameter_table(ui, &character),
            4 => self.character_development(ui),
            6 => self.life_history(ui),
            7 => self.comparisons(ui),
            8 => self.show_relationships(ui),
            5 => egui::ScrollArea::vertical().id_salt("character-explorer").show(ui,|ui| {
                self.explorer.show(ui,&character);
            }).inner,
            _ => self.character_revisions(ui, &character),
        }
    }
    fn character_profile(&mut self, ui: &mut Ui, person: &Value, character: &data::Character) {
        egui::ScrollArea::vertical().id_salt("character-profile").show(ui, |ui| {
            self.appraisal_origin(ui, false);
            ui.add_space(10.0_f32);
            self.character_view_options(ui);
            let Some((evaluation, contextual)) = self.evaluation(self.character_input) else {
                ui.weak(if self.character_input == InputView::Recorded {
                    "A recorded evaluation is unavailable for this persona in this activity."
                } else {
                    "The next numerical input is unavailable for this activity."
                });
                return;
            };
            let view = self.character_input;
            let contract = FeatureContract::standard();
            let provenance_age = if contextual {
                let key = (self.work.clone(), self.persona.clone());
                self.snapshot
                    .appraisal_provenance
                    .get(&key)
                    .and_then(|v| v["accepted_decisions_since"].as_u64())
            } else {
                None
            };
            let history = self.character_history(ui);
            let same_model = evaluation.model == character.baseline.model;
            let previous_eval = if view == InputView::Baseline {
                None
            } else if let Some(hist) = &history {
                if hist.latest_eval.as_ref() == Some(&evaluation) {
                    hist.prior_eval.as_ref()
                } else {
                    hist.latest_eval.as_ref()
                }
            } else {
                None
            };
            let mut character_state: Option<Value> = if same_model {
                projection::character_state_with_history(
                    &character.model,
                    &contract,
                    &evaluation,
                    &character.baseline,
                    contextual,
                    previous_eval,
                    if view == InputView::Baseline {
                        None
                    } else {
                        provenance_age
                    },
                )
                .ok()
            } else {
                history.as_ref().and_then(|h| {
                    (h.latest_eval.as_ref() == Some(&evaluation))
                        .then(|| h.latest_state.clone())
                        .flatten()
                })
            };
            if let (Some(state), Some(hist)) = (&mut character_state, &history) {
                if view != InputView::Baseline
                    && state.get("recent_shifts").is_none()
                    && hist.latest_eval.as_ref() == Some(&evaluation)
                {
                    if let Some(saved_recent) = hist
                        .latest_state
                        .as_ref()
                        .and_then(|s| s.get("recent_shifts"))
                        .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                    {
                        state["recent_shifts"] = saved_recent.clone();
                    }
                }
            }
            let freshness_age = if view == InputView::Baseline {
                None
            } else {
                character_state
                    .as_ref()
                    .and_then(|st| st.get("appraisal_age_decisions"))
                    .and_then(Value::as_u64)
                    .or(provenance_age)
            };
            let subtitle = if view == InputView::Recorded {
                Some(if same_model {
                    "Showing the saved numerical evaluation for this activity."
                } else {
                    "Showing the saved numerical evaluation from an earlier model."
                })
            } else if view == InputView::Baseline {
                Some("Showing the active model with all appraisal inputs unknown.")
            } else {
                None
            };
            if freshness_age.is_some() || subtitle.is_some() {
                ui.add_space(4.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if let Some(age) = freshness_age {
                        freshness_pill(ui, age);
                    }
                    if let Some(text) = subtitle {
                        ui.small(text);
                    }
                });
            }
            ui.add_space(12.0_f32);
            let p = theme::palette(ui);
            let hue = self.color(&self.persona);
            let recent_shifts: Vec<ShiftEntry> = character_state
                .as_ref()
                .map(|st| parse_shifts(st, "recent_shifts", "previous", "reversed_from_previous"))
                .unwrap_or_default();
            let situational_shifts: Vec<ShiftEntry> = if let Some(st) = &character_state {
                parse_shifts(
                    st,
                    "situational_shifts",
                    "baseline",
                    "reversed_from_baseline",
                )
            } else if contextual {
                let mut shifts: Vec<ShiftEntry> = contract
                    .outputs
                    .iter()
                    .filter_map(|axis| {
                        let cur = evaluation.outputs.get(&axis.id)?.value;
                        let base = character.baseline.outputs.get(&axis.id)?.value;
                        let delta = cur - base;
                        (delta.abs() >= 0.01).then(|| ShiftEntry {
                            axis: axis.id.clone(),
                            from: base,
                            current: cur,
                            delta,
                            reversed: (base * cur) < 0.0,
                            driven_by: Vec::new(),
                        })
                    })
                    .collect();
                shifts.sort_by(|a, b| {
                    b.delta
                        .abs()
                        .total_cmp(&a.delta.abs())
                        .then_with(|| a.axis.cmp(&b.axis))
                });
                shifts
            } else {
                Vec::new()
            };
            let latest_stance: Option<LatestStance> = self
                .character_decisions
                .iter()
                .rev()
                .filter(|d| d["actor"] == self.persona && d["work"] == self.work)
                .find_map(|d| {
                    let stance = parse_behavioral_stance(d.get("character_stance")?)?;
                    Some(LatestStance {
                        stance,
                        accepted_utc: s(d, "accepted_utc").to_owned(),
                        judgment_reason: s(&d["judgment"], "reason").trim().to_owned(),
                        response_ref: s(d, "response").to_owned(),
                        has_character_use: d["character_use"].is_string(),
                        decision: (*d).clone(),
                    })
                });
            let epoch = person["epoch"].as_u64().unwrap_or(0);
            let e1_available = epoch > 1 && character.epoch1.is_some();
            let ghost_toggle_id = egui::Id::new((
                "hero-compass-e1-ghost",
                &self.root,
                &self.persona,
                &self.work,
            ));
            let e1_cache_id = egui::Id::new((
                "hero-compass-e1-eval",
                &self.root,
                &self.persona,
                &self.work,
            ));
            let state_summary = character_state
                .as_ref()
                .and_then(|st| st.get("summary"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let radar_and_bars = |ui: &mut Ui| {
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let dark = palette_is_dark(p);
                    let mut show_e1_ghost = e1_available
                        && ui.data(|d| d.get_temp::<bool>(ghost_toggle_id).unwrap_or(false));
                    let header_resp = ui
                        .horizontal_wrapped(|ui| {
                            eyebrow(ui, "12-axis character compass");
                            if e1_available {
                                let ghost_ink = p.ink(GHOST_BRONZE);
                                let chip = egui::Button::new(
                                    RichText::new("┄ E1 ghost")
                                        .size(theme::SMALL_TEXT - 0.5_f32)
                                        .strong()
                                        .color(if show_e1_ghost { ghost_ink } else { p.muted }),
                                )
                                .small()
                                .fill(if show_e1_ghost {
                                    ghost_ink.gamma_multiply(if dark {
                                        0.18_f32
                                    } else {
                                        0.13_f32
                                    })
                                } else {
                                    p.field
                                })
                                .stroke(Stroke::new(
                                    if show_e1_ghost { 1.0_f32 } else { 0.85_f32 },
                                    if show_e1_ghost {
                                        ghost_ink.gamma_multiply(0.65_f32)
                                    } else {
                                        p.border
                                    },
                                ))
                                .wrap_mode(egui::TextWrapMode::Extend);
                                if ui
                                    .add(chip)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(if show_e1_ghost {
                                        "Hide Epoch 1 genesis dashed overlay and radial drift stems"
                                    } else {
                                        "Overlay Epoch 1 genesis dashed silhouette and radial drift stems"
                                    })
                                    .clicked()
                                {
                                    show_e1_ghost = !show_e1_ghost;
                                    ui.data_mut(|d| {
                                        d.insert_temp(ghost_toggle_id, show_e1_ghost);
                                    });
                                }
                            }
                        })
                        .response;
                    if let Some(summary) = state_summary {
                        header_resp.on_hover_text(summary);
                    }
                    let e1_resolved = if show_e1_ghost {
                        resolve_hero_e1_eval(
                            ui,
                            e1_cache_id,
                            character,
                            &contract,
                            &evaluation,
                            contextual,
                        )
                    } else {
                        None
                    };
                    ui.add_space(2.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                        ui.label(
                            RichText::new(if contextual {
                                "● Live contextual"
                            } else {
                                "● Active baseline"
                            })
                            .size(11.0_f32)
                            .color(p.ink(hue)),
                        );
                        if contextual {
                            ui.label(
                                RichText::new("○ Baseline")
                                    .size(11.0_f32)
                                    .color(p.muted),
                            );
                        }
                        if let Some((_, same_app)) = &e1_resolved {
                            ui.label(
                                RichText::new(if *same_app {
                                    "┄ E1 (same appraisal)"
                                } else {
                                    "┄ E1 (baseline)"
                                })
                                .size(11.0_f32)
                                .color(p.ink(GHOST_BRONZE)),
                            );
                        }
                    });
                    ui.add_space(6.0_f32);
                    paint_hero_compass(
                        ui,
                        &contract,
                        &evaluation,
                        &character.baseline,
                        contextual,
                        e1_resolved.as_ref().map(|(ev, same)| (ev, *same)),
                        state_summary,
                        hue,
                        p,
                    );
                    if let Some(state) = &character_state {
                        show_poles_strip(ui, state, &contract, hue, p);
                    }
                });
                ui.add_space(10.0_f32);
                section(ui, "Forward inclinations", "−1 … +1");
                self.output_bars(ui, &evaluation, false);
            };
            let mut stance_action = None;
            let mut intent = |ui: &mut Ui| {
                if let Some(latest) = &latest_stance {
                    if let Some(action) = show_latest_stance_card(ui, latest, &contract, hue, p) {
                        stance_action = Some(action);
                    }
                    ui.add_space(12.0_f32);
                }
                if let Some(state) = &character_state {
                    if show_profile_tensions_card(ui, state, &contract, hue, p) {
                        ui.add_space(12.0_f32);
                    }
                    if show_modeled_affect_card(ui, state, &contract, p) {
                        ui.add_space(12.0_f32);
                    }
                }
                if show_shifts_card(
                    ui,
                    "Recent shifts",
                    "Prior eval → Current",
                    &recent_shifts,
                    "↔ Reversed",
                    "Sign flipped compared to the prior evaluation (reversed_from_previous)",
                    &contract,
                    p,
                ) {
                    ui.add_space(12.0_f32);
                }
                if show_shifts_card(
                    ui,
                    "Live situational shifts",
                    "Baseline → Current",
                    &situational_shifts,
                    "↔ Reversed from baseline",
                    "Sign flipped relative to the unknown-input baseline (reversed_from_baseline)",
                    &contract,
                    p,
                ) {
                    ui.add_space(12.0_f32);
                }
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section(ui, "Authored intent", "Active model");
                    ui.add(egui::Label::new(&character.model.intent).wrap());
                    ui.add_space(12.0_f32);
                    ui.collapsing("Starting profile & attribution", |ui| {
                        ui.small(format!("From {}", s(person, "seed_author")));
                        ui.label(s(person, "seed"));
                    });
                    ui.add_space(8.0_f32);
                    ui.small("The persona authors numerical edits. Activation and rollback have separate records.");
                });
            };
            if ui.available_width() >= 680.0_f32 {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0_f32;
                    ui.columns(2, |cols| { radar_and_bars(&mut cols[0]); intent(&mut cols[1]); });
                });
            } else {
                radar_and_bars(ui);
                ui.add_space(14.0_f32);
                intent(ui);
            }
            if let (Some(action), Some(latest)) = (stance_action, &latest_stance) {
                match action {
                    StanceAction::TracePaths => {
                        self.character_paths
                            .open(ui.ctx(), &self.root, &latest.decision);
                    }
                    StanceAction::InspectDecision => {
                        self.open_resource(ui.ctx(), latest.response_ref.clone());
                    }
                }
            }
            ui.add_space(20.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.strong("Appraisal inputs");
                ui.small(if contextual { "Recorded values & evidence" } else { "Unknown at baseline" });
            });
            ui.add_space(7.0_f32);
            for axis in FeatureContract::standard().inputs {
                let feature = evaluation.appraisal.features.get(&axis.id);
                let value = feature.and_then(|f| f.value).map_or_else(|| "unknown".into(), |v| format!("{v:+.3}"));
                ui.collapsing(format!("{}   {value}", title(&axis.id)), |ui| {
                    ui.weak(&axis.meaning);
                    if let Some(feature) = feature {
                        ui.label(&feature.interpretation);
                        for reference in &feature.evidence {
                            if ui.small_button(excerpt(reference, 55)).on_hover_text(reference).clicked() {
                                self.open_resource(ui.ctx(), reference.clone());
                            }
                        }
                    }
                });
            }
        });
    }

    fn character_network(&mut self, ui: &mut Ui, character: &data::Character) {
        egui::ScrollArea::vertical().id_salt("character-network-tab").show(ui, |ui| {
            if let Some(decision) = self.character_decisions.iter().rev().find(|d|
                d["actor"] == self.persona && d["work"] == self.work && d["character_use"].is_string()) {
                if ui.button("Trace the latest decision…")
                    .on_hover_text("Inspect the numerical input supplied to the latest accepted choice in this activity").clicked() {
                    self.character_paths.open(ui.ctx(), &self.root, decision);
                }
            }
            self.appraisal_origin(ui, false);
            ui.add_space(10.0_f32);
            self.character_view_options(ui);
            let Some((evaluation, _)) = self.evaluation(self.character_input) else {
                ui.weak("The selected numerical input is unavailable for this activity.");
                return;
            };
            if evaluation.model != character.baseline.model {
                if ui.link("Open the earlier model used by this appraisal").clicked() {
                    self.open_resource(ui.ctx(), format!("object:{}", evaluation.model));
                }
                return;
            }
            ui.small("Teal shows positive weights · orange shows negative weights · bright curves & pips mark live forward signal · hover or click any node to spotlight paths.");
            ui.add_space(8.0_f32);
            egui::ScrollArea::horizontal().id_salt("character-network")
                .show(ui, |ui| self.network(ui, character, &evaluation));
        });
    }

    fn character_development(&mut self, ui: &mut Ui) {
        let scope = (self.persona.clone(), self.work.clone());
        if self.development_scope != scope {
            self.development_scope = scope;
            self.development_anchor.clear();
        }
        let width = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt(("character-development", &self.persona, &self.work, &self.development_anchor,
                self.development_filter, self.development_all_work))
            .show(ui, |ui| {
                ui.set_max_width(width.min(ui.available_width()));
                self.character_development_contents(ui);
            });
    }
    fn character_development_contents(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let questions: Vec<_> = self
            .records("development")
            .iter()
            .filter(|q| q["body"]["owner"] == self.persona)
            .cloned()
            .collect();
        section(ui, "Development questions", &format!("{}", questions.len()));
        if questions.is_empty() {
            card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("This persona has not opened a development question.");
            });
        }
        for question in questions {
            let body = &question["body"];
            let detail = &body["interpretation"];
            let id = s(&question["reference"], "id");
            let reference = format!("development:{id}@{}", question["reference"]["revision"]);
            let applications: Vec<_> = self
                .records("question_applications")
                .iter()
                .filter(|r| r["question_id"] == id)
                .cloned()
                .collect();
            let text = s(detail, "question");
            let pending = applications
                .iter()
                .flat_map(|a| a["linked_responses_now"].as_array().into_iter().flatten())
                .filter(|r| r["interpretations"].as_array().is_some_and(Vec::is_empty))
                .count();
            let closed = detail["disposition"] == "closed";
            let follow_ups = body["follow_ups"].as_array().map_or(0, Vec::len);
            let practice = body["disposition_subject"]["kind"] == "practice_application";
            let disp_raw = detail["disposition"].as_str().unwrap_or("");
            let disp_hue = disposition_color(disp_raw, p);
            let disposition = detail["disposition"].as_str().map(|s| match (practice, s) {
                (true, "supported") => "Practice supported".to_owned(),
                (true, _) => "Practice observed".to_owned(),
                _ => title(s),
            });
            ui.push_id(&reference, |ui| {
                let frame = card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        if let Some(status) = &disposition {
                            theme::badge(ui, status, p.ink(disp_hue));
                        }
                        if closed && disposition.as_deref() != Some("Closed") {
                            theme::badge(ui, "Closed", p.ink(theme::ACCENT));
                        }
                        if follow_ups > 0 {
                            theme::badge(
                                ui,
                                &counted(follow_ups as u64, "follow-up", "follow-ups"),
                                p.ink(PURPLE),
                            );
                        }
                        if !applications.is_empty() {
                            theme::badge(
                                ui,
                                &counted(applications.len() as u64, "application", "applications"),
                                p.muted,
                            );
                        }
                        if pending > 0 {
                            theme::badge(
                                ui,
                                &format!(
                                    "{} without finding",
                                    counted(pending as u64, "return", "returns")
                                ),
                                p.ink(theme::ACCENT),
                            );
                        }
                    });
                    ui.add_space(4.0_f32);
                    let heading = excerpt(text, if ui.available_width() < 510.0_f32 { 54 } else { 88 });
                    // CollapsingHeader's default single-line text otherwise widens the entire scroll area.
                    let wrap = (ui.available_width()
                        - ui.spacing().indent
                        - 2.0_f32 * ui.spacing().button_padding.x)
                        .max(1.0_f32);
                    let heading = egui::WidgetText::from(RichText::new(heading).strong())
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Wrap),
                            wrap,
                            egui::TextStyle::Button,
                        );
                    egui::CollapsingHeader::new(heading)
                        .id_salt("question")
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(text).strong()).wrap());
                            if let Some(status) = &disposition {
                                ui.horizontal_wrapped(|ui| {
                                    ui.small("Recorded disposition");
                                    theme::badge(ui, status, p.ink(disp_hue));
                                    if let Some(call) = body["origin_decision"].as_str() {
                                        if ui.link("Opening decision").clicked() {
                                            self.open_resource(
                                                ui.ctx(),
                                                format!("experience:{call}@1"),
                                            );
                                        }
                                    }
                                });
                            }
                            if closed {
                                if let Some(reason) = body["closure"]["reason"].as_str() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Closed · {reason}"))
                                                .color(p.ink(theme::ACCENT)),
                                        )
                                        .wrap(),
                                    );
                                    if let Some(decision) = body["closure"]["decision"].as_str() {
                                        if ui.small_button("Closure decision ↗").clicked() {
                                            self.open_resource(
                                                ui.ctx(),
                                                format!("experience:{decision}@1"),
                                            );
                                        }
                                    }
                                }
                            }
                            if practice {
                                ui.weak("This verdict is about one use of a practice, not changed weights. Trace the question history to check its evidence.");
                            }
                            self.development_follow_ups(ui, &reference, body);
                            if let Some(text) = detail["interpretation"].as_str() {
                                ui.add(egui::Label::new(text).wrap());
                            }
                            if let Some(text) = detail["prediction"].as_str() {
                                ui.small(format!("Prediction · {text}"));
                            }
                            if let Some(text) = detail["alternatives"].as_str() {
                                ui.small(format!("Alternative considered · {text}"));
                            }
                            if let Some(condition) = detail["revisit"]["condition"].as_str() {
                                let label = if closed {
                                    "Previous revisit condition"
                                } else {
                                    "Revisit when"
                                };
                                ui.small(format!("{label} · {condition}"));
                            }
                            for r in detail["evidence"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                            {
                                if ui.small_button(r).clicked() {
                                    self.open_resource(ui.ctx(), r.into());
                                }
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("Open full question").clicked() {
                                    self.open_resource(ui.ctx(), reference.clone());
                                }
                                if ui.small_button("Trace question history…").clicked() {
                                    self.question_history.open(
                                        ui.ctx(),
                                        &self.root,
                                        reference.clone(),
                                        text.to_owned(),
                                    );
                                }
                            });
                            for application in &applications {
                                ui.add_space(6.0_f32);
                                egui::Frame::new()
                                    .fill(p.field)
                                    .stroke(Stroke::new(1.0_f32, p.border))
                                    .corner_radius(6)
                                    .inner_margin(8)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        let work = self
                                            .records("work")
                                            .iter()
                                            .find(|w| w["body"]["id"] == application["work"])
                                            .map(|w| activity_title(&w["body"]))
                                            .unwrap_or("Activity");
                                        let role = if application["action"].is_object() {
                                            "Tried an action"
                                        } else {
                                            "Examined this question"
                                        };
                                        ui.horizontal_wrapped(|ui| {
                                            if let Some(ep) = application["epoch"]
                                                .as_u64()
                                                .filter(|&ep| ep > 0)
                                            {
                                                theme::badge(
                                                    ui,
                                                    &format!("Epoch {ep}"),
                                                    p.ink(TEAL),
                                                );
                                            }
                                            ui.strong(format!("{role} in {}", excerpt(work, 88)));
                                        });
                                        let watch = s(application, "watch_for");
                                        if !watch.is_empty() {
                                            ui.add(egui::Label::new(watch).wrap());
                                        }
                                        if ui
                                            .small_button("Application record ↗")
                                            .on_hover_text(s(application, "reference"))
                                            .clicked()
                                        {
                                            self.open_resource(
                                                ui.ctx(),
                                                s(application, "reference").into(),
                                            );
                                        }
                                        for feedback in application["linked_responses_now"]
                                            .as_array()
                                            .into_iter()
                                            .flatten()
                                        {
                                            let relation = title(s(feedback, "relation"));
                                            ui.horizontal_wrapped(|ui| {
                                                if ui
                                                    .small_button(format!(
                                                        "{relation} #{} from {} ↗",
                                                        feedback["sequence"],
                                                        self.label(s(feedback, "author"))
                                                    ))
                                                    .on_hover_text(s(feedback, "experience"))
                                                    .clicked()
                                                {
                                                    self.open_resource(
                                                        ui.ctx(),
                                                        s(feedback, "experience").into(),
                                                    );
                                                }
                                                if let Some(interpretations) =
                                                    feedback["interpretations"].as_array()
                                                {
                                                    if interpretations.is_empty() {
                                                        ui.weak("No recorded question finding");
                                                    }
                                                    for decision in interpretations
                                                        .iter()
                                                        .filter_map(Value::as_str)
                                                    {
                                                        if ui
                                                            .small_button("Interpreted ↗")
                                                            .on_hover_text(decision)
                                                            .clicked()
                                                        {
                                                            self.open_resource(
                                                                ui.ctx(),
                                                                decision.into(),
                                                            );
                                                        }
                                                    }
                                                }
                                            });
                                        }
                                        for item in body["question_observations"]
                                            .as_array()
                                            .into_iter()
                                            .flatten()
                                            .filter(|o| {
                                                o["observation"]["application"]
                                                    == application["reference"]
                                            })
                                        {
                                            let note = &item["observation"];
                                            let finding = s(note, "finding");
                                            ui.add_space(4.0_f32);
                                            ui.horizontal_wrapped(|ui| {
                                                theme::badge(
                                                    ui,
                                                    &title(finding),
                                                    p.ink(disposition_color(finding, p)),
                                                );
                                                if ui.small_button("Observed outcome ↗").clicked() {
                                                    self.open_resource(
                                                        ui.ctx(),
                                                        s(note, "outcome").into(),
                                                    );
                                                }
                                            });
                                            ui.add(
                                                egui::Label::new(s(note, "interpretation")).wrap(),
                                            );
                                        }
                                    });
                            }
                        });
                });
                let r = frame.response.rect.shrink(1.0_f32);
                ui.painter().line_segment(
                    [
                        r.left_top() + egui::vec2(1.0_f32, 7.0_f32),
                        r.left_bottom() + egui::vec2(1.0_f32, -7.0_f32),
                    ],
                    Stroke::new(2.5_f32, p.ink(disp_hue)),
                );
            });
            ui.add_space(8.0_f32);
        }
        ui.add_space(12.0_f32);

        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut self.development_all_work, "Across all tasks")
                .changed()
            {
                self.development_anchor.clear();
            }
            ui.weak(if self.development_all_work {
                "Continuing persona history"
            } else {
                "Selected task only"
            });
        });
        let decisions: Vec<&Value> = self
            .character_decisions
            .iter()
            .rev()
            .filter(|d| {
                d["actor"] == self.persona && (self.development_all_work || d["work"] == self.work)
            })
            .collect();
        if decisions.is_empty() {
            ui.add_space(10.0_f32);
            card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("No accepted character-maintenance decisions in this scope.");
            });
            return;
        }
        let no_change = decisions
            .iter()
            .filter(|d| d["maintenance"]["kind"] == "no_change")
            .count();
        let trials = decisions
            .iter()
            .filter(|d| d["maintenance"]["kind"] == "trial")
            .count();
        let edits = trials
            + decisions
                .iter()
                .flat_map(|d| d["operations"].as_array().into_iter().flatten())
                .filter(|op| op["tool"] == "persona.patch")
                .count();
        let bindings = decisions
            .iter()
            .filter(|d| matches!(d["next_model"]["kind"].as_str(), Some("activate" | "rollback")))
            .count();
        ui.add_space(10.0_f32);
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let items = [
                (
                    counted(decisions.len() as u64, "accepted decision", "accepted decisions"),
                    p.ink(self.color(&self.persona)),
                ),
                (
                    counted(no_change as u64, "no-change choice", "no-change choices"),
                    p.muted,
                ),
                (
                    format!(
                        "{edits} parameter {}",
                        if edits == 1 { "proposal" } else { "proposals" }
                    ),
                    p.ink(PURPLE),
                ),
                (
                    format!(
                        "{bindings} model {}",
                        if bindings == 1 { "switch" } else { "switches" }
                    ),
                    p.ink(TEAL),
                ),
            ];
            let columns = if ui.available_width() >= 820.0_f32 { 4 } else { 2 };
            ui.columns(columns, |columns| {
                let count = columns.len();
                for (index, (label, tint)) in items.iter().enumerate() {
                    theme::badge(&mut columns[index % count], label, *tint);
                    columns[index % count].add_space(6.0_f32);
                }
            });
            ui.add_space(6.0_f32);
            ui.weak("Includes initialization. Model switches are accepted activation or rollback choices. Counts describe decisions, not useful learning; appraisals, parameter proposals and comparisons remain distinct.");
        });
        ui.add_space(12.0_f32);
        ui.horizontal_wrapped(|ui| {
            for (index, label) in [
                "All choices",
                "No change",
                "Declared change",
                "Deferred",
                "Personal trials",
                "Behavior after a result",
                "Before acting",
            ]
            .iter()
            .enumerate()
            {
                if ui
                    .selectable_value(&mut self.development_filter, index, *label)
                    .changed()
                {
                    self.development_anchor.clear();
                }
            }
        });
        let visible: Vec<&Value> = decisions
            .into_iter()
            .filter(|d| match self.development_filter {
                1 => d["maintenance"]["kind"] == "no_change",
                2 => d["maintenance"]["kind"] == "change",
                3 => d["maintenance"]["kind"] == "defer",
                4 => d["maintenance"]["kind"] == "trial",
                5 => d["behavior"].is_object(),
                6 => d["next_appraisal"]["kind"] == "before_action" || d["pre_action"].is_object(),
                _ => true,
            })
            .collect();
        const PAGE: usize = 25;
        let mut start = visible
            .iter()
            .position(|d| d["invocation"] == self.development_anchor)
            .unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(start > 0, egui::Button::new("← Newer")).clicked() {
                start = start.saturating_sub(PAGE);
                self.development_anchor = if start == 0 {
                    String::new()
                } else {
                    s(visible[start], "invocation").into()
                };
            }
            ui.small(format!(
                "{}–{} of {}",
                if visible.is_empty() { 0 } else { start + 1 },
                (start + PAGE).min(visible.len()),
                counted(
                    visible.len() as u64,
                    "matching decision",
                    "matching decisions",
                )
            ));
            if ui
                .add_enabled(start + PAGE < visible.len(), egui::Button::new("Older →"))
                .clicked()
            {
                start += PAGE;
                self.development_anchor = s(visible[start], "invocation").into();
            }
        });
        // Only the visible page is copied before opening a resource can mutate
        // the editor; retaining history does not require laying it all out.
        let page: Vec<Value> = visible
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|d| (*d).clone())
            .collect();
        ui.add_space(8.0_f32);
        ui.vertical(|ui| {
            if page.is_empty() {
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.weak("No accepted choices match this filter.");
                });
            }
            for decision in &page {
                ui.push_id(s(decision, "invocation"), |ui| {
                    let maintenance = &decision["maintenance"];
                    let kind = s(maintenance, "kind");
                    let next = s(&decision["next_model"], "kind");
                    let disp_hue = disposition_color(kind, p);
                    let card_accent = if next == "activate" {
                        TEAL
                    } else if next == "rollback" {
                        theme::ACCENT
                    } else {
                        disp_hue
                    };
                    let frame = card(ui).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            let label = if kind.is_empty() {
                                "Disposition unavailable".into()
                            } else {
                                title(kind)
                            };
                            theme::badge(ui, &label, p.ink(disp_hue));
                            match next {
                                "activate" => theme::badge(ui, "Model switch · Activate", p.ink(TEAL)),
                                "rollback" => {
                                    theme::badge(ui, "Model switch · Rollback", p.ink(theme::ACCENT))
                                }
                                "" => {
                                    ui.weak("Next model unavailable");
                                }
                                other => {
                                    ui.weak(format!("Next model: {}", title(other)));
                                }
                            }
                            if let Some(basis) = decision["basis"].as_str() {
                                theme::badge(
                                    ui,
                                    &title(basis),
                                    if basis == "contextual" {
                                        p.ink(TEAL)
                                    } else {
                                        p.muted
                                    },
                                );
                            }
                            ui.small(
                                decision["accepted_utc"]
                                    .as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| format!("Unix {}", decision["accepted"])),
                            );
                        });
                        ui.add_space(7.0_f32);
                        let reason = s(maintenance, "reason");
                        ui.add(
                            egui::Label::new(if reason.is_empty() {
                                "No reason is present in this retained field; inspect the exact decision."
                            } else {
                                reason
                            })
                            .wrap(),
                        );
                        let behavior = &decision["behavior"];
                        if let Some(scope) = behavior["kind"].as_str() {
                            ui.add_space(5.0_f32);
                            let scope_label = match scope {
                                "local" => "Kept this result local",
                                "undecided" => "Reserved judgment",
                                "next_time" => "Experiment for a later occasion",
                                "practice" => "Tried an approach in this decision",
                                _ => "Behavioral choice",
                            };
                            theme::badge(ui, scope_label, p.ink(disposition_color(scope, p)));
                            if let Some(reason) = behavior["reason"].as_str() {
                                ui.add(egui::Label::new(reason).wrap());
                            }
                            let plan = &behavior["plan"];
                            if plan.is_object() {
                                for (label, key) in [
                                    ("When", "when"),
                                    ("Approach", "approach"),
                                    ("Alternative", "alternative"),
                                    ("Prediction", "watch_for"),
                                    ("Worth preserving", "preserve"),
                                ] {
                                    if let Some(text) = plan[key].as_str() {
                                        ui.label(format!("{label}: {text}"));
                                    }
                                }
                                if let Some(r) = plan["outcome"].as_str() {
                                    if ui
                                        .small_button("Observed consequence →")
                                        .on_hover_text(r)
                                        .clicked()
                                    {
                                        self.open_resource(ui.ctx(), r.into());
                                    }
                                }
                                if behavior["action"].is_object() {
                                    ui.label(format!("Action tried: {}", behavior["action"]));
                                }
                                ui.weak("A forecast, not a finding. Look for a later observation and the author’s interpretation.");
                            }
                        }
                        if maintenance["kind"] == "trial" {
                            ui.add_space(6.0_f32);
                            egui::Frame::new()
                                .fill(p.field)
                                .stroke(Stroke::new(1.0_f32, p.border))
                                .corner_radius(6)
                                .inner_margin(8)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.strong(s(maintenance, "question"));
                                    if maintenance.get("outcome").is_some_and(Value::is_null) {
                                        ui.label("Based on the earlier choice itself; no outcome cited.");
                                    }
                                    for (label, key) in [
                                        ("Prediction", "prediction"),
                                        ("Worth preserving", "preserve"),
                                        ("Other possible cause", "alternative_explanation"),
                                    ] {
                                        ui.label(format!("{label}: {}", s(maintenance, key)));
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        for (label, key) in [
                                            ("Earlier choice", "decision"),
                                            ("Observed outcome", "outcome"),
                                        ] {
                                            if let Some(r) = maintenance[key].as_str() {
                                                if ui
                                                    .small_button(label)
                                                    .on_hover_text(r)
                                                    .clicked()
                                                {
                                                    self.open_resource(ui.ctx(), r.into());
                                                }
                                            }
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        for (label, key) in [
                                            ("Candidate as proposed", "candidate"),
                                            ("Personal question", "development"),
                                            ("Before & after on recorded inputs", "result"),
                                        ] {
                                            if let Some(r) = decision["trial"][key].as_str() {
                                                if ui
                                                    .small_button(label)
                                                    .on_hover_text(r)
                                                    .clicked()
                                                {
                                                    self.open_resource(ui.ctx(), r.into());
                                                }
                                            }
                                        }
                                    });
                                    ui.weak("Proposed numerical experiment. Comparison, adoption and benefit are separate observations.");
                                });
                        }
                        for version in decision["deferred_questions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                        {
                            if let Some(reference) = version["written"].as_str() {
                                if ui
                                    .small_button("Open the question this choice retained →")
                                    .on_hover_text(reference)
                                    .clicked()
                                {
                                    self.open_resource(ui.ctx(), reference.into());
                                }
                            }
                        }
                        if let Some(source) = decision["pre_action"]["source"].as_str() {
                            ui.strong("Received the pre-action appraisal");
                            ui.label(s(&decision["judgment"], "reason"));
                            if ui
                                .small_button("Open earlier pause →")
                                .on_hover_text(source)
                                .clicked()
                            {
                                self.open_resource(ui.ctx(), source.to_owned());
                            }
                            ui.weak("The numerical result and its grounds reached this choice. That does not show what the person would have chosen without them.");
                        } else if let Some(error) = decision["pre_action"]["error"].as_str() {
                            ui.label(format!("Pre-action link not verified: {error}"));
                        }
                        if decision["next_appraisal"]["kind"] == "before_action" {
                            ui.strong("Paused before choosing");
                            for (index, option) in decision["next_appraisal"]["alternatives"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .enumerate()
                            {
                                if let Some(text) =
                                    option.as_str().or(option["action"].as_str())
                                {
                                    ui.label(format!("{}. {text}", index + 1));
                                }
                            }
                            if decision["next_appraisal"]["alternatives"]
                                .as_array()
                                .is_none_or(Vec::is_empty)
                            {
                                ui.weak("No options named at the pause.");
                            } else {
                                ui.weak("These are the person's options, not actions performed by the pause.");
                            }
                        }
                        if let Some(choice) = decision["next_appraisal"]["kind"].as_str() {
                            ui.small(format!("Next appraisal · {}", title(choice)));
                            if let Some(reason) = decision["next_appraisal"]["reason"].as_str() {
                                ui.label(reason);
                            }
                        }
                        for operation in decision["operations"].as_array().into_iter().flatten() {
                            let label = match s(operation, "tool") {
                                "persona.initialize" => "Initial parameters",
                                "persona.evaluate" => "Contextual appraisal",
                                "persona.paths" => "Recorded numerical paths",
                                "persona.replay_input" => "Preview of a prior encounter",
                                "persona.patch" => "Parameter candidate",
                                "persona.assess" => "Character comparison",
                                other => other,
                            };
                            ui.small(format!("Requested: {label}"));
                        }
                        if decision["next_model"]["kind"] != "preserve" {
                            let reason = s(&decision["next_model"], "reason");
                            if !reason.is_empty() {
                                ui.add(egui::Label::new(reason).wrap());
                            }
                            if let Some(candidate) = decision["next_model"]["candidate"].as_str() {
                                if ui.small_button("Inspect chosen candidate →").clicked() {
                                    self.open_resource(ui.ctx(), candidate.into());
                                }
                            }
                        }
                        if self.development_all_work {
                            let work = s(decision, "work");
                            let need = self
                                .records("work")
                                .iter()
                                .find(|w| w["body"]["id"] == work)
                                .map(|w| activity_title(&w["body"]))
                                .unwrap_or(work);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("Task: {}", excerpt(need, 100)))
                                        .small()
                                        .weak(),
                                )
                                .wrap(),
                            )
                            .on_hover_text(need);
                        }
                        ui.add_space(8.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(r) = decision["character_use"].as_str() {
                                if ui.small_button("Numerical paths…").clicked() {
                                    self.character_paths.open(ui.ctx(), &self.root, decision);
                                }
                                if ui.small_button("Character supplied →").clicked() {
                                    self.open_resource(ui.ctx(), r.into());
                                }
                            }
                            if ui.small_button("Inspect decision →").clicked() {
                                self.open_resource(ui.ctx(), s(decision, "response").into());
                            }
                            if ui.small_button("Supplied context →").clicked() {
                                self.open_resource(ui.ctx(), s(decision, "request").into());
                            }
                        });
                    });
                    let r = frame.response.rect.shrink(1.0_f32);
                    ui.painter().line_segment(
                        [
                            r.left_top() + egui::vec2(1.0_f32, 7.0_f32),
                            r.left_bottom() + egui::vec2(1.0_f32, -7.0_f32),
                        ],
                        Stroke::new(2.5_f32, p.ink(card_accent)),
                    );
                });
                ui.add_space(9.0_f32);
            }
        });
    }
    fn output_bars(&self, ui: &mut Ui, evaluation: &Evaluation, compact: bool) {
        let p = theme::palette(ui);
        let color = p.ink(self.color(&self.persona));
        let neg_color = p.ink(theme::ACCENT);
        for axis in FeatureContract::standard().outputs {
            let Some(output) = evaluation.outputs.get(&axis.id) else {
                continue;
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(title(&axis.id)).size(if compact { 12.0_f32 } else { 15.0_f32 }));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:+.3}", output.value))
                            .monospace()
                            .size(if compact { 11.0_f32 } else { 13.0_f32 })
                            .color(if output.value >= 0.0 { color } else { neg_color }),
                    );
                });
            });
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), if compact { 5.0_f32 } else { 8.0_f32 }),
                egui::Sense::hover(),
            );
            let midpoint = rect.center().x;
            let end = midpoint + output.value as f32 * rect.width() / 2.0_f32;
            ui.painter().rect_filled(rect, 2, p.field);
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(midpoint.min(end), rect.top()),
                    egui::pos2(midpoint.max(end), rect.bottom()),
                ),
                2,
                if output.value >= 0.0 { color } else { neg_color },
            );
            ui.painter().line_segment(
                [
                    egui::pos2(midpoint, rect.top() - 1.0_f32),
                    egui::pos2(midpoint, rect.bottom() + 1.0_f32),
                ],
                Stroke::new(1.0_f32, p.muted),
            );
            response.on_hover_text(format!("{}\nOutput = tanh(bias + direct + interaction)\nBias {:+.4} · direct {:+.4} · interaction {:+.4}",axis.meaning,output.bias,output.direct,output.interaction));
            ui.add_space(if compact { 4.0_f32 } else { 10.0_f32 });
        }
    }
    fn network(&self, ui: &mut Ui, character: &data::Character, evaluation: &Evaluation) {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum NetworkNode {
            Input(usize),
            Hidden(usize),
            Output(usize),
        }

        #[derive(Clone, Copy)]
        struct SynapseEdge {
            tensor: Tensor,
            src: NetworkNode,
            dst: NetworkNode,
            channel_known: bool,
            weight: f64,
            signal: f64,
            ctrl: [egui::Pos2; 4],
            midpoint: egui::Pos2,
        }

        let contract = FeatureContract::standard();
        let palette = theme::palette(ui);
        let dark = palette_is_dark(palette);
        let pos_ink = palette.ink(TEAL);
        let neg_ink = palette.ink(theme::ACCENT);
        let hidden_ink = palette.ink(PURPLE);
        let person_ink = palette.ink(self.color(&self.persona));
        let vad_rose_ink = palette.ink(VAD_WARM_ROSE);
        let amber_ink = palette.ink(AMBER);

        let is_vad_axis = |id: &str| matches!(id, "valence" | "arousal" | "dominance");
        let mut sit_indices = Vec::new();
        let mut vad_indices = Vec::new();
        for (i, axis) in contract.inputs.iter().enumerate() {
            if is_vad_axis(&axis.id) {
                vad_indices.push(i);
            } else {
                sit_indices.push(i);
            }
        }

        let input_values: Vec<Option<f64>> = contract
            .inputs
            .iter()
            .map(|axis| {
                evaluation
                    .appraisal
                    .features
                    .get(&axis.id)
                    .and_then(|f| f.value)
                    .filter(|v| v.is_finite())
            })
            .collect();
        let mut input_channels = Vec::with_capacity(contract.inputs.len() * 2);
        for val in &input_values {
            match val {
                Some(v) => {
                    input_channels.push(*v);
                    input_channels.push(1.0_f64);
                }
                None => {
                    input_channels.push(0.0_f64);
                    input_channels.push(0.0_f64);
                }
            }
        }

        let hidden_count = character.model.hidden_units;
        let mut hidden_biases = vec![0.0_f64; hidden_count];
        for param in &character.model.parameters {
            if param.tensor == Tensor::HiddenBias && param.row < hidden_count {
                hidden_biases[param.row] = param.value;
            }
        }

        let medallion_r: f32 = if hidden_count > 9 { 18.0_f32 } else { 21.0_f32 };
        let header_h = 90.0_f32;
        let footer_h = 28.0_f32;
        let row_step = 26.5_f32;
        let group_gap = if !sit_indices.is_empty() && !vad_indices.is_empty() {
            34.0_f32
        } else {
            0.0_f32
        };
        let sit_span = sit_indices.len().saturating_sub(1) as f32 * row_step;
        let vad_span = vad_indices.len().saturating_sub(1) as f32 * row_step;
        let input_total_span = sit_span + group_gap + vad_span;
        let hidden_needed = if hidden_count > 0 {
            hidden_count as f32 * (medallion_r * 2.0_f32 + 24.0_f32)
        } else {
            0.0_f32
        };
        let output_needed = contract.outputs.len().saturating_sub(1) as f32 * 36.0_f32;
        let body_span = input_total_span
            .max(hidden_needed)
            .max(output_needed)
            .max(460.0_f32);
        let height = header_h + body_span + footer_h;
        let width = ui.available_width().max(780.0_f32);

        let (rect, bg_resp) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
        let left = rect.left() + 206.0_f32;
        let right = rect.right() - 220.0_f32;
        let mid = (left + right) * 0.5_f32;
        let top = rect.top() + header_h;

        let input_y0 = top + (body_span - input_total_span).max(0.0_f32) * 0.5_f32;
        let vad_y0 = input_y0 + sit_span + group_gap;
        let mut input_pos = vec![egui::Pos2::ZERO; contract.inputs.len()];
        for (slot, &idx) in sit_indices.iter().enumerate() {
            input_pos[idx] = egui::pos2(left, input_y0 + slot as f32 * row_step);
        }
        for (slot, &idx) in vad_indices.iter().enumerate() {
            input_pos[idx] = egui::pos2(left, vad_y0 + slot as f32 * row_step);
        }
        let hidden_pos: Vec<egui::Pos2> = (0..hidden_count)
            .map(|i| {
                egui::pos2(
                    mid,
                    top + body_span * (i + 1) as f32 / (hidden_count + 1) as f32,
                )
            })
            .collect();
        let out_top = top + 10.0_f32;
        let out_span = (body_span - 20.0_f32).max(1.0_f32);
        let output_pos: Vec<egui::Pos2> = (0..contract.outputs.len())
            .map(|i| {
                egui::pos2(
                    right,
                    out_top + out_span * i as f32 / contract.outputs.len().saturating_sub(1).max(1) as f32,
                )
            })
            .collect();

        // Build curved synaptic edges with live forward signals
        let mut edges = Vec::new();
        let arch_y_min = rect.top() + 74.0_f32;
        let arch_y_max = rect.bottom() - 10.0_f32;
        let body_center_y = top + body_span * 0.5_f32;
        for param in &character.model.parameters {
            if param.value == 0.0_f64 {
                continue;
            }
            match param.tensor {
                Tensor::Hidden => {
                    let in_idx = param.column / 2;
                    let h_idx = param.row;
                    let known = param.column % 2 == 1;
                    if in_idx >= input_pos.len() || h_idx >= hidden_pos.len() {
                        continue;
                    }
                    let a = input_pos[in_idx]
                        + egui::vec2(5.0_f32, if known { 3.5_f32 } else { -3.5_f32 });
                    let b = hidden_pos[h_idx] - egui::vec2(medallion_r + 2.0_f32, 0.0_f32);
                    let dx = (b.x - a.x) * 0.48_f32;
                    let ctrl = [a, egui::pos2(a.x + dx, a.y), egui::pos2(b.x - dx, b.y), b];
                    let signal =
                        param.value * input_channels.get(param.column).copied().unwrap_or(0.0_f64);
                    edges.push(SynapseEdge {
                        tensor: Tensor::Hidden,
                        src: NetworkNode::Input(in_idx),
                        dst: NetworkNode::Hidden(h_idx),
                        channel_known: known,
                        weight: param.value,
                        signal,
                        ctrl,
                        midpoint: cubic_bezier_point(ctrl, 0.5_f32),
                    });
                }
                Tensor::Output => {
                    let h_idx = param.column;
                    let out_idx = param.row;
                    if h_idx >= hidden_pos.len() || out_idx >= output_pos.len() {
                        continue;
                    }
                    let a = hidden_pos[h_idx] + egui::vec2(medallion_r + 2.0_f32, 0.0_f32);
                    let b = output_pos[out_idx] - egui::vec2(8.0_f32, 0.0_f32);
                    let dx = (b.x - a.x) * 0.48_f32;
                    let ctrl = [a, egui::pos2(a.x + dx, a.y), egui::pos2(b.x - dx, b.y), b];
                    let h_act = evaluation.hidden.get(h_idx).copied().unwrap_or(0.0_f64);
                    let signal = param.value * h_act;
                    edges.push(SynapseEdge {
                        tensor: Tensor::Output,
                        src: NetworkNode::Hidden(h_idx),
                        dst: NetworkNode::Output(out_idx),
                        channel_known: false,
                        weight: param.value,
                        signal,
                        ctrl,
                        midpoint: cubic_bezier_point(ctrl, 0.5_f32),
                    });
                }
                Tensor::Direct => {
                    let in_idx = param.column / 2;
                    let out_idx = param.row;
                    let known = param.column % 2 == 1;
                    if in_idx >= input_pos.len() || out_idx >= output_pos.len() {
                        continue;
                    }
                    let a = input_pos[in_idx]
                        + egui::vec2(5.0_f32, if known { 3.5_f32 } else { -3.5_f32 });
                    let b = output_pos[out_idx] - egui::vec2(8.0_f32, 0.0_f32);
                    let avg_y = (a.y + b.y) * 0.5_f32;
                    let arch_dir = if avg_y <= body_center_y {
                        -1.0_f32
                    } else {
                        1.0_f32
                    };
                    let lane = ((in_idx * 3 + out_idx) % 4) as f32;
                    let lift = (48.0_f32 + lane * 11.0_f32) * arch_dir;
                    let dx = (b.x - a.x) * 0.34_f32;
                    let ctrl = [
                        a,
                        egui::pos2(a.x + dx, (a.y + lift).clamp(arch_y_min, arch_y_max)),
                        egui::pos2(b.x - dx, (b.y + lift).clamp(arch_y_min, arch_y_max)),
                        b,
                    ];
                    let signal =
                        param.value * input_channels.get(param.column).copied().unwrap_or(0.0_f64);
                    edges.push(SynapseEdge {
                        tensor: Tensor::Direct,
                        src: NetworkNode::Input(in_idx),
                        dst: NetworkNode::Output(out_idx),
                        channel_known: known,
                        weight: param.value,
                        signal,
                        ctrl,
                        midpoint: cubic_bezier_point(ctrl, 0.5_f32),
                    });
                }
                Tensor::Bias | Tensor::HiddenBias => {}
            }
        }

        // Load & validate pinned node state
        let pin_id = egui::Id::new((
            "synaptic-cathedral-pin",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let mut pinned = ui
            .data(|d| d.get_temp::<Option<NetworkNode>>(pin_id).flatten())
            .filter(|node| match *node {
                NetworkNode::Input(i) => i < contract.inputs.len(),
                NetworkNode::Hidden(i) => i < hidden_count,
                NetworkNode::Output(i) => i < contract.outputs.len(),
            });

        // Pre-pass interaction hit boxes so hover & click-to-pin take effect on the same frame
        let mut hovered_node: Option<NetworkNode> = None;
        let mut clicked_node: Option<NetworkNode> = None;
        let mut unpin_clicked = false;

        let unpin_rect = if pinned.is_some() {
            let r = egui::Rect::from_min_max(
                egui::pos2(rect.right() - 210.0_f32, rect.top() + 6.0_f32),
                egui::pos2(rect.right() - 12.0_f32, rect.top() + 27.0_f32),
            );
            let resp = ui
                .interact(r, ui.id().with("cathedral-unpin"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Clear pinned pathway spotlight");
            if resp.clicked() {
                unpin_clicked = true;
            }
            Some((r, resp.hovered()))
        } else {
            None
        };

        for (i, axis) in contract.inputs.iter().enumerate() {
            let pos = input_pos[i];
            let hit = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 8.0_f32, pos.y - 11.5_f32),
                egui::pos2(pos.x + 8.0_f32, pos.y + 11.5_f32),
            );
            let outgoing = edges
                .iter()
                .filter(|e| e.src == NetworkNode::Input(i))
                .count();
            let tip = format!(
                "{}\n{}\n{}\nClick to pin or unpin pathway spotlight",
                title(&axis.id),
                axis.meaning,
                match input_values[i] {
                    Some(v) => format!(
                        "Recorded value: {v:+.4} · {}",
                        counted(outgoing as u64, "outgoing weight", "outgoing weights")
                    ),
                    None => format!(
                        "Unknown input (value = 0, known = 0) · {}",
                        counted(outgoing as u64, "outgoing weight", "outgoing weights")
                    ),
                }
            );
            let resp = ui
                .interact(hit, ui.id().with(("cathedral-input", i)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip);
            if resp.hovered() {
                hovered_node = Some(NetworkNode::Input(i));
            }
            if resp.clicked() {
                clicked_node = Some(NetworkNode::Input(i));
            }
        }

        for (i, &pos) in hidden_pos.iter().enumerate() {
            let act = evaluation.hidden.get(i).copied().unwrap_or(0.0_f64);
            let bias = hidden_biases.get(i).copied().unwrap_or(0.0_f64);
            let in_count = edges
                .iter()
                .filter(|e| e.dst == NetworkNode::Hidden(i))
                .count();
            let out_count = edges
                .iter()
                .filter(|e| e.src == NetworkNode::Hidden(i))
                .count();
            let state_line = if act > 1e-6_f64 {
                format!("ReLU firing: {act:.4} (bias {bias:+.3})")
            } else {
                format!("ReLU dormant: 0.0000 (bias {bias:+.3})")
            };
            let tip = format!(
                "Hidden unit h{}\n{state_line}\n{} → {} \nClick to pin or unpin pathway spotlight",
                i + 1,
                counted(in_count as u64, "incoming weight", "incoming weights"),
                counted(out_count as u64, "outgoing weight", "outgoing weights")
            );
            let hit = egui::Rect::from_center_size(
                pos,
                egui::Vec2::splat((medallion_r + 6.0_f32) * 2.0_f32),
            );
            let resp = ui
                .interact(hit, ui.id().with(("cathedral-hidden", i)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip);
            if resp.hovered() {
                hovered_node = Some(NetworkNode::Hidden(i));
            }
            if resp.clicked() {
                clicked_node = Some(NetworkNode::Hidden(i));
            }
        }

        for (i, axis) in contract.outputs.iter().enumerate() {
            let pos = output_pos[i];
            let hit = egui::Rect::from_min_max(
                egui::pos2(pos.x - 10.0_f32, pos.y - 12.5_f32),
                egui::pos2(rect.right() - 8.0_f32, pos.y + 12.5_f32),
            );
            let out = evaluation.outputs.get(&axis.id);
            let tip = match out {
                Some(o) => format!(
                    "{}   {:+.4}\n{}\nBias {:+.4} · direct {:+.4} · interaction {:+.4}\nClick to pin or unpin pathway spotlight",
                    title(&axis.id),
                    o.value,
                    axis.meaning,
                    o.bias,
                    o.direct,
                    o.interaction
                ),
                None => format!(
                    "{}\n{}\nClick to pin or unpin pathway spotlight",
                    title(&axis.id),
                    axis.meaning
                ),
            };
            let resp = ui
                .interact(hit, ui.id().with(("cathedral-output", i)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tip);
            if resp.hovered() {
                hovered_node = Some(NetworkNode::Output(i));
            }
            if resp.clicked() {
                clicked_node = Some(NetworkNode::Output(i));
            }
        }

        if unpin_clicked {
            pinned = None;
            ui.data_mut(|d| d.insert_temp(pin_id, pinned));
        } else if let Some(node) = clicked_node {
            pinned = if pinned == Some(node) {
                None
            } else {
                Some(node)
            };
            ui.data_mut(|d| d.insert_temp(pin_id, pinned));
        } else if bg_resp.clicked() && pinned.is_some() {
            pinned = None;
            ui.data_mut(|d| d.insert_temp(pin_id, pinned));
        }

        let active_focus = hovered_node.or(pinned);

        // Compute 2-hop spotlight membership for edges and nodes
        let mut focus_hidden = vec![false; hidden_count];
        match active_focus {
            Some(NetworkNode::Input(in_idx)) => {
                for e in &edges {
                    if e.src == NetworkNode::Input(in_idx) {
                        if let NetworkNode::Hidden(h) = e.dst {
                            if h < focus_hidden.len() {
                                focus_hidden[h] = true;
                            }
                        }
                    }
                }
            }
            Some(NetworkNode::Output(out_idx)) => {
                for e in &edges {
                    if e.dst == NetworkNode::Output(out_idx) {
                        if let NetworkNode::Hidden(h) = e.src {
                            if h < focus_hidden.len() {
                                focus_hidden[h] = true;
                            }
                        }
                    }
                }
            }
            Some(NetworkNode::Hidden(h_idx)) => {
                if h_idx < focus_hidden.len() {
                    focus_hidden[h_idx] = true;
                }
            }
            None => {}
        }

        let edge_direct_hit = |e: &SynapseEdge| -> bool {
            match active_focus {
                Some(node) => e.src == node || e.dst == node,
                None => false,
            }
        };
        let edge_in_spotlight = |e: &SynapseEdge| -> bool {
            match active_focus {
                None => true,
                Some(NetworkNode::Input(in_idx)) => {
                    e.src == NetworkNode::Input(in_idx)
                        || matches!(e.src, NetworkNode::Hidden(h) if focus_hidden.get(h).copied().unwrap_or(false))
                }
                Some(NetworkNode::Hidden(h_idx)) => {
                    e.src == NetworkNode::Hidden(h_idx) || e.dst == NetworkNode::Hidden(h_idx)
                }
                Some(NetworkNode::Output(out_idx)) => {
                    e.dst == NetworkNode::Output(out_idx)
                        || matches!(e.dst, NetworkNode::Hidden(h) if focus_hidden.get(h).copied().unwrap_or(false))
                }
            }
        };
        let node_in_spotlight = |node: NetworkNode| -> bool {
            match active_focus {
                None => true,
                Some(focus) if focus == node => true,
                Some(_) => edges
                    .iter()
                    .any(|e| edge_in_spotlight(e) && (e.src == node || e.dst == node)),
            }
        };

        // --- PAINTING LAYER 1: Recessed Cathedral Well, Column Guides & Input Group Framing ---
        let p = ui.painter_at(rect);
        let well_fill = if dark { palette.plinth } else { palette.field };
        p.rect(
            rect,
            9,
            well_fill,
            Stroke::new(1.0_f32, palette.border),
            egui::StrokeKind::Inside,
        );
        p.line_segment(
            [
                egui::pos2(rect.left() + 8.0_f32, rect.top() + 1.0_f32),
                egui::pos2(rect.right() - 8.0_f32, rect.top() + 1.0_f32),
            ],
            Stroke::new(1.0_f32, palette.specular),
        );

        // Top cathedral toolbar strip (separate from column headers so pin chip never overlaps)
        let toolbar_y = rect.top() + 16.5_f32;
        p.text(
            egui::pos2(rect.left() + 14.0_f32, toolbar_y),
            egui::Align2::LEFT_CENTER,
            "LIVE SYNAPTIC CATHEDRAL",
            FontId::monospace(10.0_f32),
            palette.muted,
        );
        if pinned.is_none() {
            p.text(
                egui::pos2(rect.right() - 14.0_f32, toolbar_y),
                egui::Align2::RIGHT_CENTER,
                "Hover or click any node to spotlight paths",
                FontId::proportional(10.5_f32),
                palette.muted,
            );
        }
        p.line_segment(
            [
                egui::pos2(rect.left() + 10.0_f32, rect.top() + 32.0_f32),
                egui::pos2(rect.right() - 10.0_f32, rect.top() + 32.0_f32),
            ],
            Stroke::new(0.8_f32, palette.hairline),
        );

        let rail_stroke = Stroke::new(
            0.75_f32,
            palette
                .hairline
                .gamma_multiply(if dark { 0.55_f32 } else { 0.70_f32 }),
        );
        for x in [left, mid, right] {
            p.line_segment(
                [
                    egui::pos2(x, top - 16.0_f32),
                    egui::pos2(x, rect.bottom() - 14.0_f32),
                ],
                rail_stroke,
            );
        }

        // Column headers
        let active_hidden_count = (0..hidden_count)
            .filter(|&i| evaluation.hidden.get(i).copied().unwrap_or(0.0_f64) > 1e-6_f64)
            .count();
        p.text(
            egui::pos2(left - 8.0_f32, rect.top() + 46.0_f32),
            egui::Align2::RIGHT_CENTER,
            "APPRAISAL INPUTS",
            FontId::monospace(10.5_f32),
            palette.muted,
        );
        p.text(
            egui::pos2(left - 8.0_f32, rect.top() + 61.0_f32),
            egui::Align2::RIGHT_CENTER,
            "● value   ○ known",
            FontId::proportional(9.8_f32),
            palette.muted,
        );
        p.text(
            egui::pos2(mid, rect.top() + 46.0_f32),
            egui::Align2::CENTER_CENTER,
            "HIDDEN · ReLU",
            FontId::monospace(10.5_f32),
            palette.muted,
        );
        p.text(
            egui::pos2(mid, rect.top() + 61.0_f32),
            egui::Align2::CENTER_CENTER,
            if hidden_count == 0 {
                "direct linear only".to_owned()
            } else {
                format!("{active_hidden_count}/{hidden_count} firing")
            },
            FontId::monospace(9.8_f32),
            if active_hidden_count > 0 {
                hidden_ink
            } else {
                palette.muted
            },
        );
        p.text(
            egui::pos2(right + 12.0_f32, rect.top() + 46.0_f32),
            egui::Align2::LEFT_CENTER,
            "INCLINATIONS · tanh",
            FontId::monospace(10.5_f32),
            palette.muted,
        );
        p.text(
            egui::pos2(right + 12.0_f32, rect.top() + 61.0_f32),
            egui::Align2::LEFT_CENTER,
            "−1 … +1 output",
            FontId::proportional(9.8_f32),
            palette.muted,
        );

        // Situational vs AFFECT · VAD grouping headers and left bracket
        if !sit_indices.is_empty() {
            p.text(
                egui::pos2(rect.left() + 14.0_f32, input_y0 - 15.0_f32),
                egui::Align2::LEFT_CENTER,
                "SITUATIONAL",
                FontId::monospace(9.2_f32),
                palette.muted,
            );
        }
        if !vad_indices.is_empty() {
            let divider_y = vad_y0 - 22.0_f32;
            p.line_segment(
                [
                    egui::pos2(rect.left() + 12.0_f32, divider_y),
                    egui::pos2(left + 6.0_f32, divider_y),
                ],
                Stroke::new(0.85_f32, palette.hairline),
            );
            p.text(
                egui::pos2(rect.left() + 14.0_f32, vad_y0 - 13.0_f32),
                egui::Align2::LEFT_CENTER,
                "AFFECT · VAD",
                FontId::monospace(9.5_f32),
                vad_rose_ink,
            );
            let vad_top_y = vad_y0 - 6.0_f32;
            let vad_bot_y = vad_y0 + vad_span + 6.0_f32;
            p.line_segment(
                [
                    egui::pos2(rect.left() + 10.0_f32, vad_top_y),
                    egui::pos2(rect.left() + 10.0_f32, vad_bot_y),
                ],
                Stroke::new(2.0_f32, vad_rose_ink.gamma_multiply(0.65_f32)),
            );
        }

        // --- PAINTING LAYER 2 & 3: Curved Synaptic Bezier Pathways (dimmed back, spotlighted front) ---
        let paint_synapse = |e: &SynapseEdge, spotlight: bool| {
            let base_col = if e.weight >= 0.0_f64 { pos_ink } else { neg_ink };
            let sig_mag = e.signal.abs();
            let is_live = sig_mag >= 1e-4_f64;
            let base_w = 0.85_f32 + (e.weight.abs() as f32 * 1.25_f32).min(2.1_f32);
            let direct_hit = edge_direct_hit(e);

            if active_focus.is_some() && !spotlight {
                let dim_alpha = if e.tensor == Tensor::Direct {
                    0.045_f32
                } else {
                    0.07_f32
                };
                paint_bezier_curve(
                    &p,
                    e.ctrl,
                    Stroke::new(0.75_f32, base_col.gamma_multiply(dim_alpha)),
                    22,
                );
                return;
            }

            let energy = if is_live {
                (sig_mag as f32 / 0.55_f32).clamp(0.22_f32, 1.0_f32)
            } else {
                0.0_f32
            };

            let alpha = if active_focus.is_some() {
                if direct_hit {
                    if is_live {
                        0.72_f32 + 0.26_f32 * energy
                    } else {
                        0.52_f32
                    }
                } else if is_live {
                    0.50_f32 + 0.30_f32 * energy
                } else {
                    0.30_f32
                }
            } else if is_live {
                let floor = if e.tensor == Tensor::Direct {
                    0.34_f32
                } else {
                    0.46_f32
                };
                floor + (0.94_f32 - floor) * energy
            } else if e.tensor == Tensor::Direct {
                if dark { 0.13_f32 } else { 0.16_f32 }
            } else if dark {
                0.24_f32
            } else {
                0.28_f32
            };

            let stroke_w = if direct_hit {
                base_w + 0.65_f32
            } else if is_live {
                base_w + 0.35_f32 * energy
            } else {
                base_w * 0.85_f32
            };

            if is_live || direct_hit {
                let glow_alpha = if direct_hit {
                    if dark { 0.22_f32 } else { 0.14_f32 }
                } else {
                    (if dark { 0.17_f32 } else { 0.10_f32 }) * energy
                };
                paint_bezier_curve(
                    &p,
                    e.ctrl,
                    Stroke::new(stroke_w + 3.0_f32, base_col.gamma_multiply(glow_alpha)),
                    26,
                );
            }
            paint_bezier_curve(&p, e.ctrl, Stroke::new(stroke_w, base_col.gamma_multiply(alpha)), 26);

            // Live midpoint signal pip
            if sig_mag >= 0.01_f64 {
                let pip_r = 1.9_f32 + 1.3_f32 * energy;
                p.circle_filled(
                    e.midpoint,
                    pip_r * 2.0_f32,
                    base_col.gamma_multiply(if dark { 0.28_f32 } else { 0.18_f32 }),
                );
                p.circle_filled(e.midpoint, pip_r, base_col);
                p.circle_filled(
                    e.midpoint,
                    (pip_r * 0.42_f32).max(0.8_f32),
                    if dark {
                        Color32::from_rgb(252, 249, 242)
                    } else {
                        palette.panel
                    },
                );
            }
        };

        // Pass 1: Non-spotlight edges (or bypass curves first when unfocused)
        for e in &edges {
            let in_spot = edge_in_spotlight(e);
            if active_focus.is_some() {
                if !in_spot {
                    paint_synapse(e, false);
                }
            } else if e.tensor == Tensor::Direct {
                paint_synapse(e, true);
            }
        }
        // Pass 2: Spotlight edges (or Hidden/Output curves on top when unfocused)
        for e in &edges {
            let in_spot = edge_in_spotlight(e);
            if active_focus.is_some() {
                if in_spot && !edge_direct_hit(e) {
                    paint_synapse(e, true);
                }
            } else if e.tensor != Tensor::Direct {
                paint_synapse(e, true);
            }
        }
        // Pass 3: Directly incident spotlight edges on top
        if active_focus.is_some() {
            for e in &edges {
                if edge_direct_hit(e) {
                    paint_synapse(e, true);
                }
            }
        }

        // --- PAINTING LAYER 4A: Input Nodes (Situational + AFFECT · VAD) ---
        for (i, axis) in contract.inputs.iter().enumerate() {
            let pos = input_pos[i];
            let node = NetworkNode::Input(i);
            let focused = node_in_spotlight(node);
            let is_primary = active_focus == Some(node);
            let is_pinned = pinned == Some(node);
            let val = input_values[i];
            let is_vad = is_vad_axis(&axis.id);

            if is_primary || is_pinned {
                let row_rect = egui::Rect::from_min_max(
                    egui::pos2(rect.left() + 14.0_f32, pos.y - 10.5_f32),
                    egui::pos2(pos.x + 8.0_f32, pos.y + 10.5_f32),
                );
                let hi_col = if is_pinned { amber_ink } else { pos_ink };
                p.rect(
                    row_rect,
                    5,
                    hi_col.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    Stroke::new(0.9_f32, hi_col.gamma_multiply(0.55_f32)),
                    egui::StrokeKind::Inside,
                );
            }

            let port_color = match val {
                Some(v) if is_vad => palette.ink(vad_semantic_hue(&axis.id, v)),
                Some(v) if v >= 0.0_f64 => pos_ink,
                Some(_) => neg_ink,
                None => palette.muted.gamma_multiply(if focused { 0.85_f32 } else { 0.45_f32 }),
            };
            let port_col_eff = if active_focus.is_some() && !focused {
                port_color.gamma_multiply(0.35_f32)
            } else {
                port_color
            };

            // Value port (solid dot) & Known-mask port (ring)
            let val_port = pos - egui::vec2(0.0_f32, 3.5_f32);
            let known_port = pos + egui::vec2(0.0_f32, 3.5_f32);
            if val.is_some() && focused {
                p.circle_filled(
                    val_port,
                    5.2_f32,
                    port_col_eff.gamma_multiply(if dark { 0.25_f32 } else { 0.16_f32 }),
                );
            }
            p.circle_filled(val_port, 3.1_f32, port_col_eff);
            if val.is_some() {
                p.circle_filled(known_port, 2.7_f32, port_col_eff.gamma_multiply(0.28_f32));
            }
            p.circle_stroke(known_port, 2.7_f32, Stroke::new(1.1_f32, port_col_eff));

            let label_col = if is_primary {
                palette.text
            } else if active_focus.is_some() && !focused {
                palette.muted.gamma_multiply(0.45_f32)
            } else if val.is_some() {
                palette.text
            } else {
                palette.muted
            };
            let name_x = if let Some(v) = val {
                p.text(
                    pos - egui::vec2(10.0_f32, 0.0_f32),
                    egui::Align2::RIGHT_CENTER,
                    format!("{v:+.2}"),
                    FontId::monospace(10.0_f32),
                    port_col_eff,
                );
                pos.x - 48.0_f32
            } else {
                pos.x - 12.0_f32
            };
            p.text(
                egui::pos2(name_x, pos.y),
                egui::Align2::RIGHT_CENTER,
                title(&axis.id),
                FontId::proportional(11.5_f32),
                label_col,
            );
        }

        // --- PAINTING LAYER 4B: Glowing ReLU Hidden-Unit Medallions (3 halos + 270° arc vs dashed dormant) ---
        let start_arc = 135.0_f32.to_radians();
        let sweep_270 = 270.0_f32.to_radians();
        for (i, &pos) in hidden_pos.iter().enumerate() {
            let node = NetworkNode::Hidden(i);
            let focused = node_in_spotlight(node);
            let is_primary = active_focus == Some(node);
            let is_pinned = pinned == Some(node);
            let dimmed = active_focus.is_some() && !focused;
            let act = evaluation.hidden.get(i).copied().unwrap_or(0.0_f64);
            let firing = act > 1e-6_f64;

            if firing {
                let act_frac = ((act / 1.5_f64).min(1.0_f64)).max(0.08_f64) as f32;
                let halo_scale = if dimmed {
                    0.28_f32
                } else if is_primary {
                    1.25_f32
                } else {
                    1.0_f32
                };
                // 3 concentric luminous halos
                p.circle_filled(
                    pos,
                    medallion_r + 11.5_f32,
                    hidden_ink.gamma_multiply((if dark { 0.08_f32 } else { 0.05_f32 }) * halo_scale),
                );
                p.circle_filled(
                    pos,
                    medallion_r + 6.5_f32,
                    hidden_ink.gamma_multiply((if dark { 0.14_f32 } else { 0.09_f32 }) * halo_scale),
                );
                p.circle_filled(
                    pos,
                    medallion_r + 2.8_f32,
                    hidden_ink.gamma_multiply((if dark { 0.24_f32 } else { 0.16_f32 }) * halo_scale),
                );

                // Recessed glowing medallion body
                let med_fill = palette.panel.lerp_to_gamma(
                    hidden_ink,
                    if dimmed {
                        0.04_f32
                    } else if dark {
                        0.13_f32
                    } else {
                        0.08_f32
                    },
                );
                p.circle_filled(pos, medallion_r, med_fill);
                p.circle_stroke(
                    pos,
                    medallion_r,
                    Stroke::new(
                        1.0_f32,
                        hidden_ink.gamma_multiply(if dimmed { 0.25_f32 } else { 0.45_f32 }),
                    ),
                );

                // 270° background track + swept radial activation arc
                let arc_r = medallion_r - 2.0_f32;
                paint_arc(
                    &p,
                    pos,
                    arc_r,
                    start_arc,
                    start_arc + sweep_270,
                    Stroke::new(2.2_f32, palette.border.gamma_multiply(0.65_f32)),
                    24,
                );
                let end_arc = start_arc + sweep_270 * act_frac;
                let arc_col = hidden_ink.gamma_multiply(if dimmed { 0.35_f32 } else { 1.0_f32 });
                paint_arc(
                    &p,
                    pos,
                    arc_r,
                    start_arc,
                    end_arc,
                    Stroke::new(4.6_f32, arc_col.gamma_multiply(0.24_f32)),
                    22,
                );
                paint_arc(&p, pos, arc_r, start_arc, end_arc, Stroke::new(2.4_f32, arc_col), 22);
                let tip = pos + egui::vec2(end_arc.cos() * arc_r, end_arc.sin() * arc_r);
                p.circle_filled(tip, 2.3_f32, arc_col);

                p.text(
                    pos - egui::vec2(0.0_f32, 5.0_f32),
                    egui::Align2::CENTER_CENTER,
                    format!("h{}", i + 1),
                    FontId::monospace(11.5_f32),
                    if dimmed { palette.muted } else { palette.text },
                );
                p.text(
                    pos + egui::vec2(0.0_f32, 6.5_f32),
                    egui::Align2::CENTER_CENTER,
                    format!("{act:.2}"),
                    FontId::monospace(9.5_f32),
                    arc_col,
                );
            } else {
                // Dormant ReLU unit: quiet recessed disc + dashed ring
                let dormant_fill = palette.field.lerp_to_gamma(palette.panel, 0.45_f32);
                p.circle_filled(pos, medallion_r, dormant_fill);
                paint_dashed_ring(
                    &p,
                    pos,
                    medallion_r,
                    Stroke::new(
                        if is_primary { 1.5_f32 } else { 1.25_f32 },
                        palette.muted.gamma_multiply(if dimmed {
                            0.25_f32
                        } else if is_primary {
                            0.90_f32
                        } else {
                            0.55_f32
                        }),
                    ),
                    14,
                );
                let dormant_txt = palette.muted.gamma_multiply(if dimmed { 0.45_f32 } else { 1.0_f32 });
                p.text(
                    pos - egui::vec2(0.0_f32, 5.0_f32),
                    egui::Align2::CENTER_CENTER,
                    format!("h{}", i + 1),
                    FontId::monospace(11.0_f32),
                    dormant_txt,
                );
                p.text(
                    pos + egui::vec2(0.0_f32, 6.5_f32),
                    egui::Align2::CENTER_CENTER,
                    "0.00",
                    FontId::monospace(9.2_f32),
                    dormant_txt,
                );
            }

            if is_pinned {
                p.circle_stroke(
                    pos,
                    medallion_r + 4.5_f32,
                    Stroke::new(1.4_f32, amber_ink),
                );
            } else if is_primary {
                p.circle_stroke(
                    pos,
                    medallion_r + 3.5_f32,
                    Stroke::new(1.2_f32, hidden_ink),
                );
            }
        }

        // --- PAINTING LAYER 4C: Polarity Output Orbs + 42px Micro-Bars ---
        for (i, axis) in contract.outputs.iter().enumerate() {
            let pos = output_pos[i];
            let node = NetworkNode::Output(i);
            let focused = node_in_spotlight(node);
            let is_primary = active_focus == Some(node);
            let is_pinned = pinned == Some(node);
            let dimmed = active_focus.is_some() && !focused;
            let value = evaluation
                .outputs
                .get(&axis.id)
                .map(|o| o.value)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0_f64);
            let mag = value.abs().clamp(0.0_f64, 1.0_f64) as f32;
            let base_orb = if value >= 0.0_f64 { person_ink } else { neg_ink };
            let orb_ink = if dimmed {
                base_orb.gamma_multiply(0.38_f32)
            } else {
                base_orb
            };

            if is_primary || is_pinned {
                let row_rect = egui::Rect::from_min_max(
                    egui::pos2(pos.x - 10.0_f32, pos.y - 11.5_f32),
                    egui::pos2(rect.right() - 10.0_f32, pos.y + 11.5_f32),
                );
                let hi_col = if is_pinned { amber_ink } else { base_orb };
                p.rect(
                    row_rect,
                    5,
                    hi_col.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 }),
                    Stroke::new(0.9_f32, hi_col.gamma_multiply(0.55_f32)),
                    egui::StrokeKind::Inside,
                );
            }

            // Polarity output orb with magnitude-scaled luminous halo
            let orb_r = 4.2_f32 + 1.8_f32 * mag;
            if !dimmed {
                p.circle_filled(
                    pos,
                    orb_r + 3.2_f32 + 2.0_f32 * mag,
                    orb_ink.gamma_multiply(if dark { 0.25_f32 } else { 0.15_f32 }),
                );
            }
            p.circle_filled(pos, orb_r, orb_ink);
            p.circle_filled(
                pos,
                1.5_f32,
                if dark {
                    Color32::from_rgb(252, 249, 242)
                } else {
                    palette.panel
                },
            );
            if is_primary || is_pinned {
                p.circle_stroke(
                    pos,
                    orb_r + 2.4_f32,
                    Stroke::new(1.2_f32, if is_pinned { amber_ink } else { base_orb }),
                );
            }

            // Output label + monospace readout + 42px bipolar micro-bar
            p.text(
                egui::pos2(pos.x + 12.0_f32, pos.y),
                egui::Align2::LEFT_CENTER,
                title(&axis.id),
                FontId::proportional(11.5_f32),
                if dimmed {
                    palette.muted.gamma_multiply(0.45_f32)
                } else if is_primary {
                    base_orb
                } else {
                    palette.text
                },
            );
            let bar_right = rect.right() - 16.0_f32;
            let bar_left = bar_right - 42.0_f32;
            p.text(
                egui::pos2(bar_left - 8.0_f32, pos.y),
                egui::Align2::RIGHT_CENTER,
                format!("{value:+.2}"),
                FontId::monospace(10.2_f32),
                orb_ink,
            );
            let bar_rect = egui::Rect::from_min_max(
                egui::pos2(bar_left, pos.y - 3.2_f32),
                egui::pos2(bar_right, pos.y + 3.2_f32),
            );
            let bar_mid = bar_rect.center().x;
            let bar_end = bar_mid + (value.clamp(-1.0_f64, 1.0_f64) as f32) * 21.0_f32;
            p.rect_filled(bar_rect, 2, palette.header);
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(bar_mid.min(bar_end), bar_rect.top()),
                    egui::pos2(bar_mid.max(bar_end), bar_rect.bottom()),
                ),
                2,
                orb_ink,
            );
            p.line_segment(
                [
                    egui::pos2(bar_mid, bar_rect.top() - 1.0_f32),
                    egui::pos2(bar_mid, bar_rect.bottom() + 1.0_f32),
                ],
                Stroke::new(1.0_f32, palette.muted.gamma_multiply(if dimmed { 0.35_f32 } else { 0.80_f32 })),
            );
        }

        // --- PAINTING LAYER 5: Spotlight Midpoint Weight Pills (topmost, collision-nudged) ---
        if active_focus.is_some() {
            let mut pill_edges: Vec<&SynapseEdge> =
                edges.iter().filter(|e| edge_direct_hit(e)).collect();
            if pill_edges.len() < 4 {
                for e in &edges {
                    if edge_in_spotlight(e) && !edge_direct_hit(e) {
                        pill_edges.push(e);
                    }
                }
            }
            pill_edges.sort_by(|a, b| {
                (b.signal.abs() >= 1e-4_f64)
                    .cmp(&(a.signal.abs() >= 1e-4_f64))
                    .then_with(|| b.signal.abs().total_cmp(&a.signal.abs()))
                    .then_with(|| b.weight.abs().total_cmp(&a.weight.abs()))
            });
            pill_edges.truncate(10);

            let mut placed: Vec<egui::Pos2> = Vec::with_capacity(pill_edges.len());
            for e in pill_edges {
                let col = if e.weight >= 0.0_f64 { pos_ink } else { neg_ink };
                let text = if e.channel_known {
                    format!("{:+.2}k", e.weight)
                } else {
                    format!("{:+.2}", e.weight)
                };
                let mut pos = e.midpoint;
                for _ in 0..4 {
                    let mut bumped = false;
                    for prev in &placed {
                        if (pos.x - prev.x).abs() < 46.0_f32 && (pos.y - prev.y).abs() < 16.0_f32 {
                            pos.y += if pos.y >= prev.y { 16.5_f32 } else { -16.5_f32 };
                            pos.y = pos.y.clamp(rect.top() + 74.0_f32, rect.bottom() - 14.0_f32);
                            bumped = true;
                        }
                    }
                    if !bumped {
                        break;
                    }
                }
                placed.push(pos);

                let pill_w = if e.channel_known { 44.0_f32 } else { 38.0_f32 };
                let pill_rect = egui::Rect::from_center_size(pos, egui::vec2(pill_w, 15.0_f32));
                p.rect(
                    pill_rect,
                    4,
                    palette.panel,
                    Stroke::new(
                        if e.signal.abs() >= 1e-4_f64 { 1.15_f32 } else { 0.85_f32 },
                        col.gamma_multiply(if e.signal.abs() >= 1e-4_f64 { 0.88_f32 } else { 0.55_f32 }),
                    ),
                    egui::StrokeKind::Inside,
                );
                p.text(
                    pill_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    FontId::monospace(9.5_f32),
                    col,
                );
            }
        }

        // --- PAINTING LAYER 6: Top-Right Pin Indicator Chip ---
        if let (Some(pin_node), Some((chip_rect, chip_hovered))) = (pinned, unpin_rect) {
            let pin_label = match pin_node {
                NetworkNode::Input(i) => contract
                    .inputs
                    .get(i)
                    .map(|a| title(&a.id))
                    .unwrap_or_else(|| format!("Input {}", i + 1)),
                NetworkNode::Hidden(i) => format!("Hidden h{}", i + 1),
                NetworkNode::Output(i) => contract
                    .outputs
                    .get(i)
                    .map(|a| title(&a.id))
                    .unwrap_or_else(|| format!("Output {}", i + 1)),
            };
            p.rect(
                chip_rect,
                6,
                amber_ink.gamma_multiply(if chip_hovered { 0.22_f32 } else { 0.14_f32 }),
                Stroke::new(0.95_f32, amber_ink.gamma_multiply(0.65_f32)),
                egui::StrokeKind::Inside,
            );
            p.text(
                chip_rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("× Pinned: {}", excerpt(&pin_label, 14)),
                FontId::monospace(9.8_f32),
                amber_ink,
            );
        }
    }
    fn parameter_table(&mut self, ui: &mut Ui, character: &data::Character) {
        let p = theme::palette(ui);
        let contract = FeatureContract::standard();
        let mut output_bias = 0usize;
        let mut hidden_bias = 0usize;
        let mut direct_count = 0usize;
        let mut hidden_in_count = 0usize;
        let mut hidden_out_count = 0usize;
        let mut positive_count = 0usize;
        let mut negative_count = 0usize;
        let mut max_abs = 0.0_f64;
        for param in &character.model.parameters {
            match param.tensor {
                Tensor::Bias => output_bias += 1,
                Tensor::HiddenBias => hidden_bias += 1,
                Tensor::Direct => direct_count += 1,
                Tensor::Hidden => hidden_in_count += 1,
                Tensor::Output => hidden_out_count += 1,
            }
            if param.value >= 0.0 {
                positive_count += 1;
            } else {
                negative_count += 1;
            }
            max_abs = max_abs.max(param.value.abs());
        }
        let bias_total = output_bias + hidden_bias;
        let hidden_total = hidden_in_count + hidden_out_count;
        let pos_ink = p.ink(TEAL);
        let neg_ink = p.ink(theme::ACCENT);

        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                eyebrow(ui, "Stored coefficients");
                theme::badge(ui, &format!("Bias · {bias_total}"), p.muted);
                theme::badge(ui, &format!("Direct · {direct_count}"), pos_ink);
                theme::badge(ui, &format!("Hidden · {hidden_total}"), p.ink(PURPLE));
                ui.label(
                    RichText::new(format!("+{positive_count}"))
                        .monospace()
                        .size(12.0_f32)
                        .strong()
                        .color(pos_ink),
                )
                .on_hover_text("Non-negative stored coefficients");
                ui.label(
                    RichText::new(format!("−{negative_count}"))
                        .monospace()
                        .size(12.0_f32)
                        .strong()
                        .color(neg_ink),
                )
                .on_hover_text("Negative stored coefficients");
            });
            ui.add_space(4.0_f32);
            ui.small("Literal numerical coefficients authored by the persona. Unspecified coordinates are exactly zero.");
        });
        ui.add_space(8.0_f32);

        fn tensor_display(t: &str) -> &str {
            match t {
                "" => "All tensors",
                "bias" => "Output bias",
                "direct" => "Direct (Input → Output)",
                "hidden" => "Hidden (Input → Hidden)",
                "hidden_bias" => "Hidden bias",
                "output" => "Hidden → Output",
                other => other,
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.parameter_filter)
                    .hint_text("Filter axis, hidden unit, or coordinate…")
                    .desired_width(260.0_f32),
            );
            egui::ComboBox::from_id_salt("tensor-filter")
                .selected_text(tensor_display(&self.tensor_filter))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.tensor_filter, String::new(), "All tensors");
                    for name in ["bias", "direct", "hidden", "hidden_bias", "output"] {
                        ui.selectable_value(
                            &mut self.tensor_filter,
                            name.into(),
                            tensor_display(name),
                        );
                    }
                });
        });

        let output_name = |row: usize| {
            contract
                .outputs
                .get(row)
                .map(|a| title(&a.id))
                .unwrap_or_else(|| format!("Output {}", row + 1))
        };
        let input_name = |col: usize| {
            let axis = contract
                .inputs
                .get(col / 2)
                .map(|a| title(&a.id))
                .unwrap_or_else(|| format!("Input {}", col / 2 + 1));
            let channel = if col % 2 == 0 { "value" } else { "known" };
            (axis, channel)
        };

        let query = self.parameter_filter.to_lowercase();
        struct ParamRow {
            role: &'static str,
            role_color: Color32,
            pathway: String,
            coordinate: String,
            value: f64,
        }
        let rows: Vec<ParamRow> = character
            .model
            .parameters
            .iter()
            .filter_map(|param| {
                let (tensor, role, role_color) = match param.tensor {
                    Tensor::Bias => ("bias", "Bias", p.muted),
                    Tensor::Direct => ("direct", "Input → Output", TEAL),
                    Tensor::Hidden => ("hidden", "Input → Hidden", PURPLE),
                    Tensor::HiddenBias => ("hidden_bias", "Hidden bias", p.muted),
                    Tensor::Output => ("output", "Hidden → Output", theme::BLUE),
                };
                let raw_target = if matches!(param.tensor, Tensor::Hidden | Tensor::HiddenBias) {
                    format!("h{}", param.row + 1)
                } else {
                    contract
                        .outputs
                        .get(param.row)
                        .map(|a| a.id.clone())
                        .unwrap_or_else(|| format!("output_{}", param.row))
                };
                let raw_from = match param.tensor {
                    Tensor::Bias | Tensor::HiddenBias => "constant".into(),
                    Tensor::Output => format!("h{}", param.column + 1),
                    _ => format!(
                        "{} / {}",
                        contract
                            .inputs
                            .get(param.column / 2)
                            .map(|a| a.id.as_str())
                            .unwrap_or("input"),
                        if param.column % 2 == 0 { "value" } else { "known" }
                    ),
                };
                let pathway = match param.tensor {
                    Tensor::Bias => format!("Bias → {}", output_name(param.row)),
                    Tensor::HiddenBias => format!("Bias → Hidden h{}", param.row + 1),
                    Tensor::Direct => {
                        let (inp, ch) = input_name(param.column);
                        format!("{inp} ({ch}) → {}", output_name(param.row))
                    }
                    Tensor::Hidden => {
                        let (inp, ch) = input_name(param.column);
                        format!("{inp} ({ch}) → Hidden h{}", param.row + 1)
                    }
                    Tensor::Output => {
                        format!("Hidden h{} → {}", param.column + 1, output_name(param.row))
                    }
                };
                let coordinate = format!("{tensor}[{},{}]", param.row, param.column);
                if (!self.tensor_filter.is_empty() && self.tensor_filter != tensor)
                    || (!query.is_empty()
                        && !format!("{coordinate} {raw_target} {raw_from} {pathway} {role}")
                            .to_lowercase()
                            .contains(&query))
                {
                    None
                } else {
                    Some(ParamRow {
                        role,
                        role_color,
                        pathway,
                        coordinate,
                        value: param.value,
                    })
                }
            })
            .collect();

        ui.small(format!(
            "{} of {}",
            rows.len(),
            counted(
                character.model.parameters.len() as u64,
                "stored coefficient",
                "stored coefficients"
            )
        ));
        ui.add_space(6.0_f32);
        if rows.is_empty() {
            card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.weak("No stored coefficients match this filter.");
            });
            return;
        }

        let available = ui.available_width();
        let role_width = 116.0_f32;
        let coord_width = (available * 0.20_f32).clamp(118.0_f32, 165.0_f32);
        let value_width = 136.0_f32;
        let pathway_width =
            (available - role_width - coord_width - value_width - 36.0_f32).max(200.0_f32);
        fn left_cell(ui: &mut Ui, width: f32, widget: egui::Label, tip: Option<&str>) {
            let resp = ui
                .allocate_ui_with_layout(
                    egui::vec2(width, 23.0_f32),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_max_width(width);
                        ui.add(widget)
                    },
                )
                .inner;
            if let Some(tip) = tip {
                resp.on_hover_text(tip);
            }
        }

        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(4, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    left_cell(
                        ui,
                        role_width,
                        egui::Label::new(RichText::new("Tensor").strong()),
                        None,
                    );
                    left_cell(
                        ui,
                        pathway_width,
                        egui::Label::new(RichText::new("Named pathway").strong()),
                        None,
                    );
                    left_cell(
                        ui,
                        coord_width,
                        egui::Label::new(RichText::new("Coordinate").strong()),
                        None,
                    );
                    ui.allocate_ui_with_layout(
                        egui::vec2(value_width, 23.0_f32),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            ui.label(RichText::new("Weight").strong());
                        },
                    );
                });
            });
        ui.separator();

        let scale = max_abs.max(1e-6);
        egui::ScrollArea::both()
            .id_salt("parameter-rows")
            .show_rows(ui, 32.0_f32, rows.len(), |ui, range| {
                for i in range {
                    let row = &rows[i];
                    let background = if i % 2 == 0 {
                        p.field
                    } else {
                        Color32::TRANSPARENT
                    };
                    let tint = if row.value >= 0.0 { pos_ink } else { neg_ink };
                    let hover = format!(
                        "{}\n{}\nWeight: {:+.6}",
                        row.pathway, row.coordinate, row.value
                    );
                    egui::Frame::new()
                        .fill(background)
                        .corner_radius(4)
                        .inner_margin(egui::Margin::symmetric(4, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                left_cell(
                                    ui,
                                    role_width,
                                    egui::Label::new(
                                        RichText::new(row.role)
                                            .small()
                                            .strong()
                                            .color(p.ink(row.role_color)),
                                    )
                                    .truncate(),
                                    Some(&hover),
                                );
                                left_cell(
                                    ui,
                                    pathway_width,
                                    egui::Label::new(RichText::new(&row.pathway).size(13.5))
                                        .truncate(),
                                    Some(&hover),
                                );
                                left_cell(
                                    ui,
                                    coord_width,
                                    egui::Label::new(
                                        RichText::new(&row.coordinate)
                                            .monospace()
                                            .size(11.5)
                                            .color(p.muted),
                                    )
                                    .truncate(),
                                    Some(&hover),
                                );
                                ui.allocate_ui_with_layout(
                                    egui::vec2(value_width, 23.0_f32),
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!("{:+.5}", row.value))
                                                .monospace()
                                                .size(12.5)
                                                .strong()
                                                .color(tint),
                                        )
                                        .on_hover_text(&hover);
                                        let (bar_rect, bar_resp) = ui.allocate_exact_size(
                                            egui::vec2(42.0_f32, 7.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        let mid = bar_rect.center().x;
                                        let frac =
                                            (row.value / scale).clamp(-1.0, 1.0) as f32;
                                        let end = mid + frac * (bar_rect.width() * 0.5_f32);
                                        ui.painter().rect_filled(bar_rect, 2, p.header);
                                        ui.painter().rect_filled(
                                            egui::Rect::from_min_max(
                                                egui::pos2(mid.min(end), bar_rect.top()),
                                                egui::pos2(mid.max(end), bar_rect.bottom()),
                                            ),
                                            2,
                                            tint,
                                        );
                                        ui.painter().line_segment(
                                            [
                                                egui::pos2(mid, bar_rect.top() - 1.0_f32),
                                                egui::pos2(mid, bar_rect.bottom() + 1.0_f32),
                                            ],
                                            Stroke::new(1.0_f32, p.muted),
                                        );
                                        bar_resp.on_hover_text(&hover);
                                    },
                                );
                            });
                        });
                }
            });
    }
}
