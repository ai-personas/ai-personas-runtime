use super::*;
use ai_personas::{
    persona_model::{projection, Appraisal, Evaluation},
    store::sha256_bytes,
};
use rusqlite::OptionalExtension;
use std::sync::OnceLock;
mod appraisal;
mod follow_ups;
use appraisal::Basis;

fn fast_contract() -> &'static FeatureContract {
    static CONTRACT: OnceLock<FeatureContract> = OnceLock::new();
    CONTRACT.get_or_init(FeatureContract::standard)
}

const GHOST_BRONZE: Color32 = Color32::from_rgb(196, 152, 108);
const VAD_VALENCE_NEG: Color32 = Color32::from_rgb(122, 134, 214);
const VAD_VALENCE_POS: Color32 = Color32::from_rgb(232, 178, 86);
const VAD_AROUSAL_NEG: Color32 = Color32::from_rgb(92, 192, 186);
const VAD_AROUSAL_POS: Color32 = Color32::from_rgb(236, 124, 114);
const VAD_DOMINANCE_NEG: Color32 = Color32::from_rgb(168, 136, 224);
const VAD_DOMINANCE_POS: Color32 = Color32::from_rgb(102, 168, 236);
const VAD_WARM_ROSE: Color32 = Color32::from_rgb(226, 122, 134);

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

fn cubic_bezier_tangent(ctrl: [egui::Pos2; 4], t: f32) -> egui::Vec2 {
    let u = 1.0_f32 - t;
    let d0 = ctrl[1] - ctrl[0];
    let d1 = ctrl[2] - ctrl[1];
    let d2 = ctrl[3] - ctrl[2];
    d0 * (3.0_f32 * u * u) + d1 * (6.0_f32 * u * t) + d2 * (3.0_f32 * t * t)
}

fn point_to_bezier_dist_sq(pos: egui::Pos2, ctrl: [egui::Pos2; 4]) -> f32 {
    let mut best = f32::INFINITY;
    const SAMPLES: usize = 16;
    let mut prev = ctrl[0];
    for i in 1..=SAMPLES {
        let cur = cubic_bezier_point(ctrl, i as f32 / SAMPLES as f32);
        let seg = cur - prev;
        let len_sq = seg.length_sq();
        let proj = if len_sq > 1e-6_f32 {
            ((pos - prev).dot(seg) / len_sq).clamp(0.0_f32, 1.0_f32)
        } else {
            0.0_f32
        };
        let closest = prev + seg * proj;
        best = best.min(pos.distance_sq(closest));
        prev = cur;
    }
    best
}

fn paint_bezier_arrowhead(
    painter: &egui::Painter,
    ctrl: [egui::Pos2; 4],
    t: f32,
    size: f32,
    color: Color32,
) {
    let tip = cubic_bezier_point(ctrl, t);
    let tang = cubic_bezier_tangent(ctrl, t);
    let len = tang.length();
    if len <= 1e-4_f32 {
        return;
    }
    let dir = tang / len;
    let perp = egui::vec2(-dir.y, dir.x);
    let back = tip - dir * size;
    let wing_l = back + perp * (size * 0.46_f32);
    let wing_r = back - perp * (size * 0.46_f32);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, wing_l, wing_r],
        color,
        Stroke::NONE,
    ));
}

fn bezier_bounds(ctrl: [egui::Pos2; 4]) -> [f32; 4] {
    let mut min_x = ctrl[0].x;
    let mut max_x = ctrl[0].x;
    let mut min_y = ctrl[0].y;
    let mut max_y = ctrl[0].y;
    for pt in &ctrl[1..] {
        min_x = min_x.min(pt.x);
        max_x = max_x.max(pt.x);
        min_y = min_y.min(pt.y);
        max_y = max_y.max(pt.y);
    }
    [min_x, max_x, min_y, max_y]
}

fn sample_bezier_into(ctrl: [egui::Pos2; 4], segments: usize, out: &mut Vec<egui::Pos2>) {
    out.clear();
    let steps = segments.max(6);
    out.reserve(steps + 1);
    for i in 0..=steps {
        out.push(cubic_bezier_point(ctrl, i as f32 / steps as f32));
    }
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
    let dark = p.dark;
    let active_ink = p.ink(hue);
    let ghost_ink = p.ink(GHOST_BRONZE);
    let amber_ink = p.ink(p.amber);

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
        active_val: Option<f64>,
        base_val: Option<f64>,
        e1_val: Option<f64>,
        pt_active: Option<egui::Pos2>,
        pt_base: Option<egui::Pos2>,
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
            .filter(|v| v.is_finite());
        let base_val = baseline
            .outputs
            .get(&axis.id)
            .map(|o| o.value)
            .filter(|v| v.is_finite());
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
            pt_active: active_val.map(|v| center + dir * compass_val_radius(radius, v)),
            pt_base: base_val.map(|v| center + dir * compass_val_radius(radius, v)),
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
                .filter_map(|(idx, s)| s.pt_active.map(|pt| (idx, pt.distance_sq(ptr))))
                .min_by(|(_, a), (_, b)| a.total_cmp(b))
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
    widgets::paint_dashed_circle(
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
        FontId::monospace(10.0_f32),
        p.muted,
    );
    painter.text(
        center + scale_dir * (radius - 8.0_f32),
        egui::Align2::CENTER_CENTER,
        "+1",
        FontId::monospace(10.0_f32),
        p.muted,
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

    // 5. Unknown-input baseline reference outline when viewing contextual state (honest gaps if missing)
    if contextual {
        let valid_base: Vec<usize> = spokes
            .iter()
            .enumerate()
            .filter_map(|(i, sp)| sp.pt_base.map(|_| i))
            .collect();
        if valid_base.len() >= 2 {
            let mut base_mesh = egui::Mesh::default();
            let base_fill = p.muted.gamma_multiply(if dark { 0.04_f32 } else { 0.05_f32 });
            base_mesh.colored_vertex(center, base_fill);
            let mut vmap = vec![0u32; n];
            for &idx in &valid_base {
                if let Some(pt) = spokes[idx].pt_base {
                    vmap[idx] = base_mesh.vertices.len() as u32;
                    base_mesh.colored_vertex(pt, base_fill);
                }
            }
            for i in 0..n {
                let next = (i + 1) % n;
                if spokes[i].pt_base.is_some() && spokes[next].pt_base.is_some() {
                    base_mesh.add_triangle(0, vmap[i], vmap[next]);
                }
            }
            if !base_mesh.indices.is_empty() {
                painter.add(base_mesh);
            }
            let base_stroke = Stroke::new(
                1.15_f32,
                p.muted.gamma_multiply(if dark { 0.56_f32 } else { 0.64_f32 }),
            );
            let base_gap = Stroke::new(0.85_f32, p.muted.gamma_multiply(0.28_f32));
            for k in 0..valid_base.len() {
                let i0 = valid_base[k];
                let i1 = valid_base[(k + 1) % valid_base.len()];
                if let (Some(p0), Some(p1)) = (spokes[i0].pt_base, spokes[i1].pt_base) {
                    if (i0 + 1) % n == i1 {
                        painter.line_segment([p0, p1], base_stroke);
                    } else {
                        painter.extend(egui::Shape::dashed_line(&[p0, p1], base_gap, 2.5_f32, 3.0_f32));
                    }
                }
            }
        }
    }

    // 6. Optional Ghost Epoch 1 dashed bronze overlay + radial drift stems
    if e1_overlay.is_some() && spokes.iter().filter(|sp| sp.pt_e1.is_some()).count() >= 2 {
        let mut e1_mesh = egui::Mesh::default();
        e1_mesh.colored_vertex(center, ghost_ink.gamma_multiply(0.02_f32));
        let e1_rim = ghost_ink.gamma_multiply(if dark { 0.10_f32 } else { 0.08_f32 });
        let mut vmap = vec![0u32; n];
        for (i, sp) in spokes.iter().enumerate() {
            if let Some(pt) = sp.pt_e1 {
                vmap[i] = e1_mesh.vertices.len() as u32;
                e1_mesh.colored_vertex(pt, e1_rim);
            }
        }
        for i in 0..n {
            let next = (i + 1) % n;
            if spokes[i].pt_e1.is_some() && spokes[next].pt_e1.is_some() {
                e1_mesh.add_triangle(0, vmap[i], vmap[next]);
            }
        }
        if !e1_mesh.indices.is_empty() {
            painter.add(e1_mesh);
        }
        let e1_stroke = Stroke::new(1.5_f32, ghost_ink);
        for i in 0..n {
            let next = (i + 1) % n;
            if let (Some(p0), Some(p1)) = (spokes[i].pt_e1, spokes[next].pt_e1) {
                painter.extend(egui::Shape::dashed_line(&[p0, p1], e1_stroke, 5.0_f32, 3.0_f32));
            }
        }

        // Radial drift stems from E1 -> active along each spoke
        for sp in &spokes {
            let (Some(e1_val), Some(pt_e1), Some(act_val), Some(pt_act)) =
                (sp.e1_val, sp.pt_e1, sp.active_val, sp.pt_active)
            else {
                continue;
            };
            let drift = act_val - e1_val;
            if drift.abs() >= 0.03_f64 {
                let reversed = (e1_val * act_val) < 0.0_f64;
                if reversed {
                    painter.line_segment(
                        [pt_e1, pt_act],
                        Stroke::new(
                            4.2_f32,
                            amber_ink.gamma_multiply(if dark { 0.22_f32 } else { 0.14_f32 }),
                        ),
                    );
                    painter.line_segment([pt_e1, pt_act], Stroke::new(1.85_f32, amber_ink));
                    let zero_pt =
                        center + egui::vec2(sp.cos_a, sp.sin_a) * (radius * COMPASS_ZERO_RATIO);
                    painter.circle_filled(zero_pt, 3.1_f32, dial_bg);
                    painter.circle_stroke(zero_pt, 3.1_f32, Stroke::new(1.3_f32, amber_ink));
                } else {
                    let stem_col = ghost_ink
                        .lerp_to_gamma(active_ink, 0.45_f32)
                        .gamma_multiply(if dark { 0.85_f32 } else { 0.80_f32 });
                    painter.line_segment([pt_e1, pt_act], Stroke::new(1.35_f32, stem_col));
                }
            }
            painter.circle_filled(pt_e1, 2.5_f32, dial_bg);
            painter.circle_stroke(pt_e1, 2.5_f32, Stroke::new(1.35_f32, ghost_ink));
        }
    }

    // 7. GPU egui::Mesh radial-gradient active polygon + honest dashed bridges across missing axes
    let valid_active: Vec<usize> = spokes
        .iter()
        .enumerate()
        .filter_map(|(i, sp)| sp.pt_active.map(|_| i))
        .collect();
    if valid_active.len() >= 2 {
        let mut active_mesh = egui::Mesh::default();
        active_mesh.colored_vertex(
            center,
            active_ink.gamma_multiply(if dark { 0.05_f32 } else { 0.04_f32 }),
        );
        let mut vmap = vec![0u32; n];
        for &idx in &valid_active {
            if let (Some(val), Some(pt)) = (spokes[idx].active_val, spokes[idx].pt_active) {
                let mag = val.abs().clamp(0.0_f64, 1.0_f64) as f32;
                let rim_alpha = (if dark { 0.20_f32 } else { 0.14_f32 }) + 0.14_f32 * mag;
                vmap[idx] = active_mesh.vertices.len() as u32;
                active_mesh.colored_vertex(pt, active_ink.gamma_multiply(rim_alpha));
            }
        }
        for i in 0..n {
            let next = (i + 1) % n;
            if spokes[i].pt_active.is_some() && spokes[next].pt_active.is_some() {
                active_mesh.add_triangle(0, vmap[i], vmap[next]);
            }
        }
        if !active_mesh.indices.is_empty() {
            painter.add(active_mesh);
        }
        let aura_stroke = Stroke::new(
            3.8_f32,
            active_ink.gamma_multiply(if dark { 0.16_f32 } else { 0.09_f32 }),
        );
        let rim_stroke = Stroke::new(2.0_f32, active_ink);
        let gap_stroke = Stroke::new(1.0_f32, active_ink.gamma_multiply(0.32_f32));
        for k in 0..valid_active.len() {
            let i0 = valid_active[k];
            let i1 = valid_active[(k + 1) % valid_active.len()];
            if let (Some(p0), Some(p1)) = (spokes[i0].pt_active, spokes[i1].pt_active) {
                if (i0 + 1) % n == i1 {
                    painter.line_segment([p0, p1], aura_stroke);
                    painter.line_segment([p0, p1], rim_stroke);
                } else {
                    painter.extend(egui::Shape::dashed_line(&[p0, p1], gap_stroke, 3.0_f32, 3.2_f32));
                }
            }
        }
    }

    // 8. Glowing magnitude-scaled vertices (strictly finite axes only)
    let pinpoint_col = if dark {
        Color32::from_rgb(252, 249, 242)
    } else {
        p.panel
    };
    for (i, sp) in spokes.iter().enumerate() {
        let (Some(act_val), Some(pt_act)) = (sp.active_val, sp.pt_active) else {
            continue;
        };
        let mag = act_val.abs().clamp(0.0_f64, 1.0_f64) as f32;
        let is_hi = hovered_spoke == Some(i);
        let core_r = 2.3_f32 + 1.8_f32 * mag + if is_hi { 0.9_f32 } else { 0.0_f32 };
        let halo_r = core_r * if is_hi { 2.25_f32 } else { 1.85_f32 };
        painter.circle_filled(
            pt_act,
            halo_r,
            active_ink.gamma_multiply(if is_hi {
                0.34_f32
            } else if dark {
                0.22_f32
            } else {
                0.14_f32
            }),
        );
        painter.circle_filled(pt_act, core_r, active_ink);
        painter.circle_filled(pt_act, (core_r * 0.36_f32).max(0.9_f32), pinpoint_col);
        if is_hi {
            painter.circle_stroke(
                pt_act,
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
        } else if sp.active_val.is_some_and(|v| v >= 0.40_f64) {
            p.text
        } else {
            p.muted
        };
        painter.text(
            pos,
            compass_label_align(sp.cos_a, sp.sin_a),
            widgets::short_axis_label(sp.id),
            FontId::monospace(if is_hi { 10.5_f32 } else { 10.0_f32 }),
            label_col,
        );
    }

    // 10. Interactive spoke hover tooltip
    if let Some(hi) = hovered_spoke {
        if let Some(sp) = spokes.get(hi) {
            let val_hdr = sp
                .active_val
                .map(|v| format!("{v:+.3}"))
                .unwrap_or_else(|| "—".to_owned());
            let mut lines = vec![format!("{}   {val_hdr}", title(sp.id))];
            lines.push(sp.meaning.to_owned());
            if let Some(out) = evaluation.outputs.get(sp.id) {
                lines.push(format!(
                    "Bias {:+.3} · direct {:+.3} · interaction {:+.3}",
                    out.bias, out.direct, out.interaction
                ));
            }
            if contextual {
                if let (Some(act), Some(base)) = (sp.active_val, sp.base_val) {
                    let d_base = act - base;
                    let rev = if (base * act) < 0.0_f64 {
                        " · ↔ sign reversed"
                    } else {
                        ""
                    };
                    lines.push(format!("Baseline: {base:+.3}  (Δ {d_base:+.3}{rev})"));
                }
            }
            if let (Some(act), Some(e1_val), Some((_, same_app))) =
                (sp.active_val, sp.e1_val, e1_overlay)
            {
                let drift = act - e1_val;
                let rev = if (e1_val * act) < 0.0_f64 {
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
                    "Epoch 1 ({mode}): {e1_val:+.3}  (drift {drift:+.3}{rev})"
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

const CHARACTER_HISTORY_CACHE_MAX: usize = 32;

#[derive(Clone)]
struct CharacterHistorySlot {
    keys: Vec<String>,
    pending: Arc<OnceLock<Option<Arc<CharacterHistory>>>>,
    last: Option<Arc<CharacterHistory>>,
    retry_after: Option<Instant>,
}

#[derive(Clone, Default)]
struct CharacterHistoryCache {
    entries: Vec<((PathBuf, String, String), CharacterHistorySlot)>,
}

struct ShiftEntry {
    axis: String,
    from: f64,
    current: f64,
    delta: f64,
    reversed: bool,
    driven_by: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
struct CharacterCountsKey {
    root: PathBuf,
    persona: String,
    work: String,
    events_len: usize,
    first_event_seq: Option<i64>,
    last_event_seq: Option<i64>,
    cursor: i64,
    decisions_len: usize,
    last_decision_order: Option<i64>,
    candidates_len: usize,
    development_len: usize,
    assessments_len: usize,
    epoch: u64,
}

struct CharacterCountsData {
    revision_count: usize,
    dev_questions: usize,
    dev_decisions_task: usize,
    dev_decisions_all: usize,
    comparison_count: usize,
    task_has_evolution: bool,
    any_task_has_evolution: bool,
    latest_stance: Option<LatestStance>,
    latest_char_use_decision: Option<Value>,
    recent_history_refs: Vec<(String, Option<String>, String)>,
    recent_activation_indices: Vec<usize>,
}

#[derive(Clone)]
struct CachedCharacterCounts {
    key: CharacterCountsKey,
    data: Arc<CharacterCountsData>,
}

#[derive(Clone)]
struct CachedCharacterState {
    root: PathBuf,
    persona: String,
    work: String,
    input_view: InputView,
    is_what_if: bool,
    contextual: bool,
    model_digest: String,
    baseline_model_digest: String,
    eval_model_digest: String,
    eval_appraisal: Appraisal,
    provenance_age: Option<u64>,
    events_len: usize,
    first_event_seq: Option<i64>,
    last_event_seq: Option<i64>,
    decisions_len: usize,
    cursor: i64,
    history: Option<Arc<CharacterHistory>>,
    state: Option<Arc<Value>>,
}

fn parse_exact_handle(handle: &str) -> Option<(&str, &str, i64)> {
    let (kind, rest) = handle.split_once(':')?;
    let (id, rev) = rest.rsplit_once('@')?;
    let revision: i64 = rev.parse().ok()?;
    Some((kind, id, revision))
}

fn decode_eval_blob(eval_digest: Option<String>, eval_bytes: Option<Vec<u8>>) -> Option<Evaluation> {
    let (digest, bytes) = (eval_digest?, eval_bytes?);
    if sha256_bytes(&bytes) != digest {
        return None;
    }
    serde_json::from_slice::<Evaluation>(&bytes).ok()
}

fn decode_state_json(state_json: Option<String>) -> Option<Value> {
    state_json
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|v| v.is_object())
}

fn load_decision_eval_and_state(
    db: &rusqlite::Connection,
    character_use: Option<&str>,
    request: &str,
) -> (Option<Evaluation>, Option<Value>) {
    let mut eval = None;
    let mut state = None;
    if let Some((kind, id, revision)) = character_use.and_then(parse_exact_handle) {
        const CHAR_USE_SQL: &str = "WITH rec AS (
                SELECT
                    CASE
                        WHEN json_type(CAST(o.bytes AS TEXT), '$.character_state') = 'object'
                        THEN json_extract(CAST(o.bytes AS TEXT), '$.character_state')
                    END AS state_json,
                    CASE
                        WHEN json_type(CAST(o.bytes AS TEXT), '$.contextual.outputs') = 'object'
                        THEN json_extract(CAST(o.bytes AS TEXT), '$.contextual.reference')
                        ELSE json_extract(CAST(o.bytes AS TEXT), '$.baseline.reference')
                    END AS eval_ref
                FROM versions v
                JOIN objects o ON o.digest = v.digest
                WHERE v.kind = ?1 AND v.id = ?2 AND v.revision = ?3
                  AND json_valid(CAST(o.bytes AS TEXT))
            ),
            resolved AS (
                SELECT
                    state_json,
                    CASE
                        WHEN typeof(eval_ref) = 'text' AND eval_ref GLOB 'object:*'
                        THEN substr(eval_ref, 8)
                    END AS eval_digest
                FROM rec
            )
            SELECT resolved.state_json, oe.digest, oe.bytes
            FROM resolved
            LEFT JOIN objects oe ON oe.digest = resolved.eval_digest";
        if let Ok(mut stmt) = db.prepare_cached(CHAR_USE_SQL) {
            if let Ok(Some((state_json, eval_digest, eval_bytes))) = stmt
                .query_row(rusqlite::params![kind, id, revision], |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<Vec<u8>>>(2)?,
                    ))
                })
                .optional()
            {
                state = decode_state_json(state_json);
                eval = decode_eval_blob(eval_digest, eval_bytes);
            }
        }
    }
    if (eval.is_none() || state.is_none()) && !request.is_empty() {
        if let Some(digest) = request.strip_prefix("object:") {
            const SNAP_FALLBACK_SQL: &str = "WITH snap AS (
                    SELECT
                        CASE
                            WHEN ?2 AND json_type(CAST(s.bytes AS TEXT), '$.data.character_state') = 'object'
                            THEN json_extract(CAST(s.bytes AS TEXT), '$.data.character_state')
                        END AS state_json,
                        CASE
                            WHEN ?3 AND json_type(CAST(s.bytes AS TEXT), '$.data.last_contextual_evaluation.outputs') = 'object'
                            THEN json_extract(CAST(s.bytes AS TEXT), '$.data.last_contextual_evaluation.reference')
                            WHEN ?3
                            THEN json_extract(CAST(s.bytes AS TEXT), '$.data.baseline_character.reference')
                        END AS eval_ref
                    FROM objects s
                    WHERE s.digest = ?1
                      AND json_valid(CAST(s.bytes AS TEXT))
                      AND json_type(CAST(s.bytes AS TEXT), '$.model') IS NOT NULL
                      AND json_type(CAST(s.bytes AS TEXT), '$.model') != 'null'
                ),
                resolved AS (
                    SELECT
                        state_json,
                        CASE
                            WHEN typeof(eval_ref) = 'text' AND eval_ref GLOB 'object:*'
                            THEN substr(eval_ref, 8)
                        END AS eval_digest
                    FROM snap
                )
                SELECT resolved.state_json, oe.digest, oe.bytes
                FROM resolved
                LEFT JOIN objects oe ON oe.digest = resolved.eval_digest";
            if let Ok(mut stmt) = db.prepare_cached(SNAP_FALLBACK_SQL) {
                let need_state = state.is_none();
                let need_eval = eval.is_none();
                if let Ok(Some((state_json, eval_digest, eval_bytes))) = stmt
                    .query_row(rusqlite::params![digest, need_state, need_eval], |r| {
                        Ok((
                            r.get::<_, Option<String>>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<Vec<u8>>>(2)?,
                        ))
                    })
                    .optional()
                {
                    if need_state {
                        state = decode_state_json(state_json);
                    }
                    if need_eval {
                        eval = decode_eval_blob(eval_digest, eval_bytes);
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
            let _ = db.execute_batch(
                "PRAGMA query_only=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16384;",
            );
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
    let p = theme::palette(ui);
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.10_f32);
    let ink = p.ink_on(color, fill);
    let rich = RichText::new(text).size(theme::SMALL_TEXT).color(ink);
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.75_f32, tint.gamma_multiply(0.28_f32)))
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
        tip_badge(
            ui,
            &format!("Reused · {turns}"),
            theme::palette(ui).amber,
            Some(&tip),
        );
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
                    .color(p.ink(p.amber)),
            );
            for (axis, val) in &restrained {
                let tint = if *val <= -0.20 { p.amber } else { p.muted };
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
    let bottom_ink = p.ink(p.amber);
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
    let dark = p.dark;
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
    let header_label = if tile_w < 104.0_f32 {
        match slot.key {
            "valence" => "Val",
            "arousal" => "Aro",
            "dominance" => "Dom",
            _ => slot.label,
        }
    } else {
        slot.label
    };
    painter.text(
        egui::pos2(rect.left() + 8.0_f32, header_y),
        egui::Align2::LEFT_CENTER,
        header_label,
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
            FontId::monospace(10.0_f32),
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
            p.muted,
        );
        painter.text(
            egui::pos2(center.x, rect.bottom() - 13.0_f32),
            egui::Align2::CENTER_CENTER,
            "Unrecorded",
            FontId::proportional(10.0_f32),
            p.muted,
        );
        resp.on_hover_text(format!(
            "{}: no recorded value on this appraisal ({} −1 … +1 {})",
            slot.label, slot.low, slot.high
        ));
    }
}

#[derive(Clone, Default)]
struct WhatIfSynthState {
    values: BTreeMap<String, f64>,
    single_axis_mode: bool,
}

#[derive(Clone)]
struct CachedWhatIfEval {
    numerical: String,
    model_id: String,
    has_previous: bool,
    values: BTreeMap<String, f64>,
    current: Result<Arc<Evaluation>, String>,
    comparison: Arc<Evaluation>,
    cmp_short: &'static str,
    cmp_full: &'static str,
}

fn what_if_values_eq(a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|((k1, v1), (k2, v2))| k1 == k2 && v1.to_bits() == v2.to_bits())
}

fn resolve_what_if_eval(
    ui: &Ui,
    cache_id: egui::Id,
    character: &data::Character,
    contract: &FeatureContract,
    values: &BTreeMap<String, f64>,
) -> CachedWhatIfEval {
    let has_previous = character.previous.is_some();
    if let Some(cached) = ui.data(|d| d.get_temp::<CachedWhatIfEval>(cache_id)) {
        if cached.numerical == character.numerical
            && cached.model_id == character.baseline.model
            && cached.has_previous == has_previous
            && what_if_values_eq(&cached.values, values)
        {
            return cached;
        }
    }
    let appraisal = build_what_if_appraisal(values);
    let current = character
        .model
        .evaluate(contract, &appraisal)
        .map(Arc::new)
        .map_err(|e| e.to_string());
    let (comparison, cmp_short, cmp_full) = match &character.previous {
        Some(prev_model) => match prev_model.evaluate(contract, &appraisal) {
            Ok(v) => (
                Arc::new(v),
                "○ Prior",
                "Prior epoch evaluated on the same live inputs",
            ),
            Err(_) => (
                Arc::new(character.baseline.clone()),
                "○ Base",
                "All-unknown baseline",
            ),
        },
        None => (
            Arc::new(character.baseline.clone()),
            "○ Base",
            "All-unknown baseline",
        ),
    };
    let entry = CachedWhatIfEval {
        numerical: character.numerical.clone(),
        model_id: character.baseline.model.clone(),
        has_previous,
        values: values.clone(),
        current,
        comparison,
        cmp_short,
        cmp_full,
    };
    ui.data_mut(|d| d.insert_temp(cache_id, entry.clone()));
    entry
}

fn build_what_if_appraisal(values: &BTreeMap<String, f64>) -> Appraisal {
    Appraisal {
        features: values
            .iter()
            .filter(|(_, v)| v.is_finite())
            .map(|(axis, v)| {
                (
                    axis.clone(),
                    ai_personas::persona_model::FeatureValue {
                        value: Some((*v).clamp(-1.0_f64, 1.0_f64)),
                        evidence: Vec::new(),
                        interpretation: "Live What-If Synth input".into(),
                    },
                )
            })
            .collect(),
        reconsideration: None,
    }
}

/// Compact 3-dial VAD Tri-Meter for the Persistent Left Mind Stage.
/// Renders bipolar chronometer dials strictly from real finite values (from recorded
/// evaluation / modeled_affect or explicit live What-If VAD inputs) — ZERO fake `0.0` defaults!
fn show_mind_stage_vad_meter(
    ui: &mut Ui,
    evaluation: &Evaluation,
    character_state: Option<&Value>,
    contract: &FeatureContract,
    is_what_if: bool,
    p: theme::Palette,
) {
    const VAD_AXES: [(&str, &str, &str, &str); 3] = [
        ("valence", "Valence", "Unpleasant", "Pleasant"),
        ("arousal", "Arousal", "Low activation", "High activation"),
        ("dominance", "Dominance", "Low control", "High control"),
    ];
    let affect = character_state
        .and_then(|st| st.get("modeled_affect"))
        .and_then(Value::as_object);
    let slots: Vec<VadSlot<'_>> = VAD_AXES
        .iter()
        .map(|&(key, label, low, high)| {
            let entry = affect.and_then(|obj| obj.get(key));
            let eval_val = evaluation
                .appraisal
                .features
                .get(key)
                .and_then(|f| f.value)
                .filter(|v| v.is_finite());
            let state_val = entry
                .and_then(|e| e.get("value"))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite());
            let value = if is_what_if {
                eval_val
            } else {
                state_val.or(eval_val)
            };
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
            let interpretation = if is_what_if {
                None
            } else {
                entry
                    .and_then(|e| e.get("interpretation"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            };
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
        egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "Affect (VAD)");
                    ui.label(
                        RichText::new(if is_what_if {
                            "No What-If VAD channels enabled"
                        } else {
                            "Unrecorded at baseline"
                        })
                        .size(11.5_f32)
                        .color(p.muted),
                    );
                });
            });
        return;
    }

    card(ui)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                eyebrow(
                    ui,
                    if is_what_if {
                        "What-If affect (VAD)"
                    } else {
                        "Recorded affect (VAD)"
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let count = slots.iter().filter(|s| s.value.is_some()).count();
                    ui.label(
                        RichText::new(format!("{count}/3 active"))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    );
                });
            });
            ui.add_space(5.0_f32);
            if ui.available_width() >= 260.0_f32 {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    ui.columns(3, |cols| {
                        for (idx, slot) in slots.iter().enumerate() {
                            paint_vad_dial_tile(&mut cols[idx], slot, p);
                        }
                    });
                });
            } else {
                for slot in &slots {
                    let Some(value) = slot.value else {
                        continue;
                    };
                    let val_ink = p.ink(vad_semantic_hue(slot.key, value));
                    ui.horizontal(|ui| {
                        ui.small(RichText::new(slot.label).strong());
                        ui.label(
                            RichText::new(format!("{value:+.2}"))
                                .monospace()
                                .size(11.5_f32)
                                .strong()
                                .color(val_ink),
                        );
                        ui.small(vad_micro_label(slot.key, value));
                    });
                }
            }
            let coupled: Vec<&str> = slots
                .iter()
                .filter(|s| s.value.is_some())
                .flat_map(|s| s.coupled_outputs.iter().copied())
                .collect();
            if !coupled.is_empty() {
                let mut seen = BTreeSet::new();
                ui.add_space(5.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(4.0_f32, 3.0_f32);
                    ui.label(
                        RichText::new("Couples →")
                            .size(10.5_f32)
                            .color(p.muted),
                    );
                    for out_axis in coupled {
                        if seen.insert(out_axis) {
                            tip_badge(
                                ui,
                                &title(out_axis),
                                PURPLE,
                                output_meaning(contract, out_axis),
                            );
                        }
                    }
                });
            }
        });
}

/// Interactive 4-stage Causal Evolution Arc — the sole crisp selector for Lens 3
/// (`Evolution & Maturation`), displaying active rings + live count badges per stage.
/// Returns an optional sub-tab target (`3`, `4`, `7`, or `10`) when a stage node is clicked.
#[allow(clippy::too_many_arguments)]
fn paint_causal_evolution_arc(
    ui: &mut Ui,
    epoch: u64,
    development_count: usize,
    comparisons: usize,
    revisions: usize,
    active_tab: usize,
    hue: Color32,
    p: theme::Palette,
) -> Option<usize> {
    let dark = p.dark;
    let stages: [(&str, &str, &str, String, Option<usize>, usize, Color32); 4] = [
        (
            "01",
            "Epochs",
            "Epoch Revisions",
            if epoch > 0 {
                format!("E1 → E{epoch} lineage")
            } else {
                "Pending origin".into()
            },
            (revisions > 0).then_some(revisions),
            3,
            p.muted,
        ),
        (
            "02",
            "Development",
            "Development",
            counted(development_count as u64, "choice", "choices"),
            (development_count > 0).then_some(development_count),
            4,
            p.amber,
        ),
        (
            "03",
            "Trials",
            "Matched Trials",
            counted(comparisons as u64, "comparison", "comparisons"),
            (comparisons > 0).then_some(comparisons),
            7,
            PURPLE,
        ),
        (
            "04",
            "Overview",
            "Causal Overview",
            if epoch > 1 {
                format!("Adopted E{epoch} · active")
            } else if epoch == 1 {
                "Epoch 1 active".into()
            } else {
                "Unactivated".into()
            },
            (epoch > 0).then_some(epoch as usize),
            10,
            if epoch > 1 { TEAL } else { hue },
        ),
    ];

    let avail_w = ui.available_width().max(260.0_f32);
    let grid_2x2 = avail_w < 660.0_f32;
    let pad_x = 8.0_f32;
    let pad_y = 7.0_f32;
    let col_gap = if grid_2x2 { 16.0_f32 } else { 18.0_f32 };
    let row_gap = 10.0_f32;
    let node_h = 46.0_f32;
    let height = if grid_2x2 {
        pad_y * 2.0_f32 + node_h * 2.0_f32 + row_gap
    } else {
        pad_y * 2.0_f32 + node_h
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail_w, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        8,
        if dark { p.plinth } else { p.field },
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );

    let node_w = if grid_2x2 {
        ((avail_w - pad_x * 2.0_f32 - col_gap) * 0.5_f32).max(100.0_f32)
    } else {
        ((avail_w - pad_x * 2.0_f32 - col_gap * 3.0_f32) / 4.0_f32).max(60.0_f32)
    };
    let node_rects: [egui::Rect; 4] = std::array::from_fn(|idx| {
        if grid_2x2 {
            let col = idx % 2;
            let row = idx / 2;
            let x0 = rect.left() + pad_x + col as f32 * (node_w + col_gap);
            let y0 = rect.top() + pad_y + row as f32 * (node_h + row_gap);
            egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(node_w, node_h))
        } else {
            let x0 = rect.left() + pad_x + idx as f32 * (node_w + col_gap);
            let y0 = rect.top() + pad_y;
            egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(node_w, node_h))
        }
    });
    let mut clicked_tab = None;
    let wire_col = if epoch > 1 {
        p.ink(TEAL).gamma_multiply(0.55_f32)
    } else {
        p.muted.gamma_multiply(0.55_f32)
    };

    for (idx, (step, title_text, full_title, detail, badge_count, tab_target, accent)) in
        stages.iter().enumerate()
    {
        let node_rect = node_rects[idx];
        let resp = ui
            .interact(
                node_rect,
                ui.id().with(("causal-arc-stage", idx)),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!("{full_title}: {detail}\nClick to view"));
        if resp.clicked() {
            clicked_tab = Some(*tab_target);
        }
        let is_selected = active_tab == *tab_target
            || (*tab_target == 10 && !matches!(active_tab, 3 | 4 | 7));
        let ink = p.ink(*accent);
        let fill = if is_selected {
            p.panel
                .lerp_to_gamma(ink, if dark { 0.16_f32 } else { 0.11_f32 })
        } else if resp.hovered() {
            p.hover
        } else {
            p.panel
        };
        let stroke_col = if is_selected {
            ink
        } else if resp.hovered() {
            ink.gamma_multiply(0.55_f32)
        } else {
            p.border
        };
        if is_selected {
            painter.rect_stroke(
                node_rect.expand(1.5_f32),
                7.5_f32,
                Stroke::new(
                    1.6_f32,
                    ink.gamma_multiply(if dark { 0.34_f32 } else { 0.24_f32 }),
                ),
                egui::StrokeKind::Outside,
            );
        }
        painter.rect(
            node_rect,
            6,
            fill,
            Stroke::new(if is_selected { 1.5_f32 } else { 0.9_f32 }, stroke_col),
            egui::StrokeKind::Inside,
        );
        // Left jewel accent bar
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(node_rect.left() + 1.0_f32, node_rect.top() + 5.0_f32),
                egui::pos2(node_rect.left() + 3.5_f32, node_rect.bottom() - 5.0_f32),
            ),
            2,
            ink,
        );
        let badge_layout = (*badge_count).map(|cnt| {
            let badge_txt = if *tab_target == 10 {
                format!("E{cnt}")
            } else {
                cnt.to_string()
            };
            let bfill = if is_selected {
                p.panel
                    .lerp_to_gamma(ink, if dark { 0.28_f32 } else { 0.18_f32 })
            } else {
                p.field
            };
            let bink = if is_selected {
                p.ink_on(*accent, bfill)
            } else {
                p.muted
            };
            let bg = painter.layout_no_wrap(badge_txt, FontId::monospace(9.5_f32), bink);
            let bw = (bg.size().x + 8.0_f32).max(18.0_f32);
            let bh = (bg.size().y + 3.0_f32).max(14.0_f32);
            (bg, bw, bh, bfill, bink)
        });
        let badge_reserve = badge_layout
            .as_ref()
            .map_or(0.0_f32, |(_, bw, _, _, _)| *bw + 6.0_f32);
        let max_title_w = (node_rect.width() - 14.0_f32 - badge_reserve).max(24.0_f32);
        let max_detail_w = (node_rect.width() - 14.0_f32).max(24.0_f32);
        let title_g = egui::WidgetText::from(
            RichText::new(format!("{step} · {title_text}"))
                .size(11.5_f32)
                .strong(),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_title_w,
            egui::FontSelection::Default,
        );
        let detail_g = egui::WidgetText::from(
            RichText::new(detail.as_str()).monospace().size(10.0_f32),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_detail_w,
            egui::FontSelection::Default,
        );
        let title_col = if is_selected {
            p.ink_on(p.text, fill)
        } else {
            p.ink_on(*accent, fill)
        };
        let detail_col = p.ink_on(p.muted, fill);
        let title_h = title_g.size().y;
        let detail_h = detail_g.size().y;
        painter.galley(
            egui::pos2(
                node_rect.left() + 8.5_f32,
                node_rect.top() + 13.5_f32 - title_h * 0.5_f32,
            ),
            title_g,
            title_col,
        );
        if let Some((bg, bw, bh, bfill, bink)) = badge_layout {
            let brect = egui::Rect::from_center_size(
                egui::pos2(
                    node_rect.right() - 5.5_f32 - bw * 0.5_f32,
                    node_rect.top() + 13.5_f32,
                ),
                egui::vec2(bw, bh),
            );
            painter.rect_filled(brect, 4.0_f32, bfill);
            let bsz = bg.size();
            painter.galley(
                egui::pos2(
                    brect.center().x - bsz.x * 0.5_f32,
                    brect.center().y - bsz.y * 0.5_f32,
                ),
                bg,
                bink,
            );
        }
        painter.galley(
            egui::pos2(
                node_rect.left() + 8.5_f32,
                node_rect.bottom() - 12.5_f32 - detail_h * 0.5_f32,
            ),
            detail_g,
            detail_col,
        );

        // Directional causal connector arrow to next stage in the same row
        let draw_horiz = if grid_2x2 {
            idx == 0 || idx == 2
        } else {
            idx < 3
        };
        if draw_horiz {
            let ax0 = node_rect.right() + 2.5_f32;
            let ax1 = node_rect.right() + col_gap - 3.0_f32;
            let cy = node_rect.center().y;
            painter.line_segment(
                [egui::pos2(ax0, cy), egui::pos2(ax1 - 4.0_f32, cy)],
                Stroke::new(1.3_f32, wire_col),
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(ax1, cy),
                    egui::pos2(ax1 - 5.0_f32, cy - 3.2_f32),
                    egui::pos2(ax1 - 5.0_f32, cy + 3.2_f32),
                ],
                wire_col,
                Stroke::NONE,
            ));
        }
    }
    if grid_2x2 {
        let cx = rect.center().x;
        let y_top = node_rects[0].bottom() + 2.0_f32;
        let y_bot = node_rects[2].top() - 2.0_f32;
        if y_bot > y_top + 2.0_f32 {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(cx, y_bot),
                    egui::pos2(cx - 4.0_f32, y_top),
                    egui::pos2(cx + 4.0_f32, y_top),
                ],
                wire_col,
                Stroke::NONE,
            ));
        }
    }
    clicked_tab
}

/// Interactive Signed Weight Matrix Heatmap (`12 outputs + H hidden` × `Bias + 18 inputs`)
/// painted with `egui::Painter`. Clicking any cell returns a filter string to focus the ledger.
fn paint_parameter_heatmap(
    ui: &mut Ui,
    character: &data::Character,
    contract: &FeatureContract,
    max_abs: f64,
    p: theme::Palette,
) -> Option<String> {
    let dark = p.dark;
    let pos_ink = p.ink(TEAL);
    let neg_ink = p.ink(theme::ACCENT);
    let scale = max_abs.max(1e-6_f64);
    let n_in = contract.inputs.len();
    let n_out = contract.outputs.len();
    let n_hid = character.model.hidden_units;

    // Aggregate signed weights by (row, col) where col 0 = bias, col 1..=n_in = input (strongest val/known)
    let mut direct_grid = vec![vec![0.0_f64; n_in + 1]; n_out];
    let mut hidden_in_grid = vec![vec![0.0_f64; n_in + 1]; n_hid];
    let mut hidden_out_grid = vec![vec![0.0_f64; n_hid]; n_out];
    for param in &character.model.parameters {
        match param.tensor {
            Tensor::Bias if param.row < n_out => direct_grid[param.row][0] = param.value,
            Tensor::Direct if param.row < n_out && param.column / 2 < n_in => {
                let col = 1 + param.column / 2;
                if param.value.abs() > direct_grid[param.row][col].abs() {
                    direct_grid[param.row][col] = param.value;
                }
            }
            Tensor::HiddenBias if param.row < n_hid => hidden_in_grid[param.row][0] = param.value,
            Tensor::Hidden if param.row < n_hid && param.column / 2 < n_in => {
                let col = 1 + param.column / 2;
                if param.value.abs() > hidden_in_grid[param.row][col].abs() {
                    hidden_in_grid[param.row][col] = param.value;
                }
            }
            Tensor::Output if param.row < n_out && param.column < n_hid => {
                hidden_out_grid[param.row][param.column] = param.value;
            }
            _ => {}
        }
    }

    let mut picked_filter: Option<String> = None;
    card(ui).inner_margin(10).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            eyebrow(ui, "Signed weight matrix");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("Click cell to filter")
                        .size(10.0_f32)
                        .color(p.muted),
                );
            });
        });
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("■ Positive").size(10.5_f32).color(pos_ink));
            ui.label(RichText::new("■ Negative").size(10.5_f32).color(neg_ink));
            ui.label(RichText::new("□ Zero").size(10.5_f32).color(p.muted));
        });
        ui.add_space(6.0_f32);

        let cols = n_in + 1 + n_hid;
        let label_w = 46.0_f32;
        let avail_w = ui.available_width().max(220.0_f32);
        let cell = ((avail_w - label_w - 8.0_f32) / cols.max(1) as f32).clamp(10.0_f32, 20.0_f32);
        let header_h = 22.0_f32;
        let section_gap = if n_hid > 0 { 16.0_f32 } else { 0.0_f32 };
        let total_h =
            header_h + (n_out as f32) * cell + section_gap + (n_hid as f32) * cell + 10.0_f32;
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(avail_w, total_h), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect(
            rect,
            7,
            if dark { p.plinth } else { p.field },
            Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );

        let grid_x0 = rect.left() + label_w;
        let grid_y0 = rect.top() + header_h;

        // Column header markers (B, Sit, VAD, Hid)
        painter.text(
            egui::pos2(grid_x0 + cell * 0.5_f32, rect.top() + 11.0_f32),
            egui::Align2::CENTER_CENTER,
            "B",
            FontId::monospace(10.0_f32),
            p.muted,
        );
        painter.text(
            egui::pos2(grid_x0 + cell * 8.0_f32, rect.top() + 11.0_f32),
            egui::Align2::CENTER_CENTER,
            "15 SITUATIONAL",
            FontId::monospace(10.0_f32),
            p.muted,
        );
        if n_in >= 18 {
            painter.text(
                egui::pos2(grid_x0 + cell * 17.5_f32, rect.top() + 11.0_f32),
                egui::Align2::CENTER_CENTER,
                "VAD",
                FontId::monospace(10.0_f32),
                p.ink(VAD_WARM_ROSE),
            );
        }
        if n_hid > 0 {
            let hx = grid_x0 + (n_in + 1) as f32 * cell + (n_hid as f32 * cell) * 0.5_f32;
            painter.text(
                egui::pos2(hx, rect.top() + 11.0_f32),
                egui::Align2::CENTER_CENTER,
                "H",
                FontId::monospace(10.0_f32),
                p.ink(PURPLE),
            );
        }

        let cell_color = |val: f64| -> Color32 {
            if val.abs() < 1e-9_f64 {
                if dark {
                    p.canvas.lerp_to_gamma(p.panel, 0.35_f32)
                } else {
                    p.panel
                }
            } else {
                let frac = (val.abs() / scale).clamp(0.16_f64, 1.0_f64) as f32;
                let base = if val >= 0.0_f64 { pos_ink } else { neg_ink };
                base.gamma_multiply(0.22_f32 + 0.72_f32 * frac)
            }
        };

        // Direct + Bias + Hidden->Output rows (12 outputs)
        for (r, out_axis) in contract.outputs.iter().enumerate() {
            let y = grid_y0 + r as f32 * cell;
            painter.text(
                egui::pos2(grid_x0 - 4.0_f32, y + cell * 0.5_f32),
                egui::Align2::RIGHT_CENTER,
                widgets::short_axis_label(&out_axis.id),
                FontId::monospace(10.0_f32),
                p.muted,
            );
            for c in 0..cols {
                let x = grid_x0 + c as f32 * cell;
                let cr = egui::Rect::from_min_size(
                    egui::pos2(x + 1.0_f32, y + 1.0_f32),
                    egui::vec2((cell - 2.0_f32).max(2.0_f32), (cell - 2.0_f32).max(2.0_f32)),
                );
                let (val, src_name, filter_token) = if c == 0 {
                    (direct_grid[r][0], "Bias".to_owned(), out_axis.id.clone())
                } else if c <= n_in {
                    let inp = &contract.inputs[c - 1];
                    (direct_grid[r][c], title(&inp.id), inp.id.clone())
                } else {
                    let h = c - n_in - 1;
                    (
                        hidden_out_grid[r][h],
                        format!("Hidden h{}", h + 1),
                        format!("h{}", h + 1),
                    )
                };
                painter.rect_filled(cr, 2, cell_color(val));
                if val.abs() >= 1e-9_f64 {
                    let resp = ui
                        .interact(cr, ui.id().with(("hm-out", r, c)), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{src_name} → {}\nWeight: {val:+.5}\nClick to filter table",
                            title(&out_axis.id)
                        ));
                    if resp.hovered() {
                        painter.rect_stroke(
                            cr,
                            2,
                            Stroke::new(1.2_f32, p.text),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if resp.clicked() {
                        picked_filter = Some(filter_token);
                    }
                }
            }
        }

        // Hidden unit rows (Input -> Hidden + HiddenBias)
        if n_hid > 0 {
            let hy0 = grid_y0 + n_out as f32 * cell + section_gap;
            painter.text(
                egui::pos2(grid_x0, hy0 - 7.0_f32),
                egui::Align2::LEFT_CENTER,
                "INPUT → HIDDEN ReLU",
                FontId::monospace(10.0_f32),
                p.ink(PURPLE),
            );
            for h in 0..n_hid {
                let y = hy0 + h as f32 * cell;
                let h_label = format!("h{}", h + 1);
                painter.text(
                    egui::pos2(grid_x0 - 4.0_f32, y + cell * 0.5_f32),
                    egui::Align2::RIGHT_CENTER,
                    &h_label,
                    FontId::monospace(10.0_f32),
                    p.ink(PURPLE),
                );
                for c in 0..=n_in {
                    let x = grid_x0 + c as f32 * cell;
                    let cr = egui::Rect::from_min_size(
                        egui::pos2(x + 1.0_f32, y + 1.0_f32),
                        egui::vec2((cell - 2.0_f32).max(2.0_f32), (cell - 2.0_f32).max(2.0_f32)),
                    );
                    let val = hidden_in_grid[h][c];
                    let src_name = if c == 0 {
                        "Bias".to_owned()
                    } else {
                        title(&contract.inputs[c - 1].id)
                    };
                    painter.rect_filled(cr, 2, cell_color(val));
                    if val.abs() >= 1e-9_f64 {
                        let resp = ui
                            .interact(cr, ui.id().with(("hm-hid", h, c)), egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{src_name} → Hidden {h_label}\nWeight: {val:+.5}\nClick to filter table"
                            ));
                        if resp.hovered() {
                            painter.rect_stroke(
                                cr,
                                2,
                                Stroke::new(1.2_f32, p.text),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if resp.clicked() {
                            picked_filter = Some(h_label.clone());
                        }
                    }
                }
            }
        }
    });
    picked_filter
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
            let draw_row = |ui: &mut Ui, bg_fill: Option<Color32>| {
                let text_col = bg_fill.map_or(p.text, |bg| p.ink_on(p.text, bg));
                let muted_col = bg_fill.map_or(p.muted, |bg| p.ink_on(p.muted, bg));
                ui.horizontal_wrapped(|ui| {
                    let axis_lbl = ui.label(RichText::new(title(&shift.axis)).strong().color(text_col));
                    if let Some(m) = output_meaning(contract, &shift.axis) {
                        axis_lbl.on_hover_text(m);
                    }
                    ui.label(
                        RichText::new(format!("{:+.2} → {:+.2}", shift.from, shift.current))
                            .monospace()
                            .color(text_col),
                    );
                    tip_badge(
                        ui,
                        &format!("{arrow} {:+.2}", shift.delta),
                        delta_tint,
                        Some(&delta_tip),
                    );
                    if shift.reversed {
                        tip_badge(ui, reversed_label, p.amber, Some(reversed_tip));
                    }
                });
                if !formatted_drivers.is_empty() {
                    let tip_str = drivers_tip.as_deref().unwrap_or("");
                    for driver in formatted_drivers.iter().take(2) {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("↳ {driver}"))
                                    .size(12.0_f32)
                                    .color(muted_col),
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
                            .color(muted_col),
                        )
                        .on_hover_text(tip_str);
                    }
                }
            };
            if shift.reversed {
                let callout_fill = p.wash(p.amber);
                let callout_stroke = p.border_for(p.amber);
                egui::Frame::new()
                    .fill(callout_fill)
                    .stroke(Stroke::new(1.0_f32, callout_stroke))
                    .corner_radius(5)
                    .inner_margin(egui::Margin::symmetric(7, 5))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        draw_row(ui, Some(callout_fill));
                    });
            } else {
                draw_row(ui, None);
            }
        }
    });
    true
}

fn disposition_color(kind: &str, p: theme::Palette) -> Color32 {
    match kind {
        "supported" | "confirmed" | "adopted" | "change" | "activate" | "consistent" => TEAL,
        "trial" | "observed" | "practice" | "practice_observed" | "assessed" | "next_time"
        | "revisit" => PURPLE,
        "refuted" | "rejected" | "regressed" | "contrary" | "rollback" | "closed" => theme::ACCENT,
        "defer" | "deferred" | "open" | "undecided" | "investigating" | "awaiting_evidence" => {
            theme::BLUE
        }
        "uncertain" | "inconclusive" => p.amber,
        _ => p.muted,
    }
}

fn format_action_summary(action: &Value) -> String {
    match action["kind"].as_str() {
        Some("reply") => "Reply in this decision".to_owned(),
        Some("operation") => {
            let tool = action["tool"].as_str().filter(|s| !s.is_empty());
            let id = action["id"].as_str().filter(|s| !s.is_empty());
            match (tool, id) {
                (Some(t), Some(i)) => format!("Operation · {t} ({i})"),
                (Some(t), None) => format!("Operation · {t}"),
                (None, Some(i)) => format!("Operation ({i})"),
                (None, None) => "Named operation".to_owned(),
            }
        }
        Some(other) => title(other),
        None => {
            if let Some(obj) = action.as_object() {
                let parts: Vec<String> = obj
                    .iter()
                    .take(4)
                    .map(|(k, v)| match v.as_str() {
                        Some(sv) => format!("{}: {}", title(k), excerpt(sv, 48)),
                        None => format!("{}: {v}", title(k)),
                    })
                    .collect();
                if parts.is_empty() {
                    "Recorded action".to_owned()
                } else {
                    parts.join(" · ")
                }
            } else {
                "Recorded action".to_owned()
            }
        }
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
    basis: String,
    judgment_reason: String,
    response_ref: String,
    has_character_use: bool,
    decision: Value,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum NetworkNode {
    Input(usize),
    Hidden(usize),
    Output(usize),
}

enum StanceAction {
    TracePaths,
    InspectDecision,
    SyncCompass(InputView),
}

enum CausalStripAction {
    FocusAxis(String),
    JumpCathedral,
    TraceDecision,
    InspectDecision(String),
}

#[allow(clippy::too_many_arguments)]
fn paint_stance_causal_strip(
    ui: &mut Ui,
    evaluation: &Evaluation,
    ranked_axes: &[(&str, f64)],
    hidden_units: usize,
    latest_stance: Option<&LatestStance>,
    contextual: bool,
    contract: &FeatureContract,
    hue: Color32,
    p: theme::Palette,
) -> Option<CausalStripAction> {
    let dark = p.dark;
    let width = ui.available_width().max(260.0_f32);
    let grid_2x2 = width < 660.0_f32;
    let pad_x = 5.0_f32;
    let pad_y = 4.0_f32;
    let col_gap = 14.0_f32;
    let row_gap = 6.0_f32;
    let plate_h = 26.0_f32;
    let height = if grid_2x2 {
        pad_y * 2.0_f32 + plate_h * 2.0_f32 + row_gap
    } else {
        pad_y * 2.0_f32 + plate_h
    };
    let (strip_rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());

    // Stage 1: Trait / Active Inclination
    let known_inputs = evaluation
        .appraisal
        .features
        .values()
        .filter(|f| f.value.is_some_and(f64::is_finite))
        .count();
    let (trait_primary, trait_axis_id, trait_tip) = match ranked_axes.first().copied() {
        Some((ax_id, val)) => {
            let meaning = output_meaning(contract, ax_id).unwrap_or("");
            let tip = format!(
                "01 Trait · {} ({val:+.3})\n{}\nActive inputs: {known_inputs}/{} ({})\nClick to focus this axis in Pathway decomposition",
                title(ax_id),
                meaning,
                contract.inputs.len(),
                if contextual { "Contextual" } else { "Baseline" }
            );
            (
                format!("{} {val:+.2}", widgets::short_axis_label(ax_id)),
                Some(ax_id.to_owned()),
                tip,
            )
        }
        None => (
            "Unscored".to_owned(),
            None,
            format!(
                "01 Trait · No finite inclination outputs\nActive inputs: {known_inputs}/{}",
                contract.inputs.len()
            ),
        ),
    };
    let trait_tag = if contextual {
        format!("{known_inputs}/{}", contract.inputs.len())
    } else {
        "Baseline".to_owned()
    };

    // Stage 2: Hidden ReLU Cores
    let firing_units: Vec<(usize, f64)> = (0..hidden_units)
        .filter_map(|i| {
            let v = evaluation.hidden.get(i).copied()?;
            (v.is_finite() && v > 1e-6_f64).then_some((i, v))
        })
        .collect();
    let peak_hidden = firing_units
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let hidden_tag = if hidden_units == 0 {
        "Linear".to_owned()
    } else {
        format!("{}/{hidden_units} ReLU", firing_units.len())
    };
    let hidden_primary = if hidden_units == 0 {
        "Direct linear".to_owned()
    } else if let Some((idx, val)) = peak_hidden {
        format!("h{} {val:.2} peak", idx + 1)
    } else {
        "All dormant".to_owned()
    };
    let hidden_tip = if hidden_units == 0 {
        "02 Hidden · Direct linear model (no hidden ReLU units)\nClick to open Synaptic Cathedral"
            .to_owned()
    } else if firing_units.is_empty() {
        format!(
            "02 Hidden · 0/{hidden_units} ReLU units firing under this appraisal\nClick to inspect pathways in Synaptic Cathedral"
        )
    } else {
        let summary = firing_units
            .iter()
            .take(5)
            .map(|(i, v)| format!("h{}={v:.2}", i + 1))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "02 Hidden · {}/{hidden_units} ReLU units firing ({summary})\nClick to inspect live pathways in Synaptic Cathedral",
            firing_units.len()
        )
    };

    // Stage 3: Behavioral Stance
    let stance_basis_mismatch = latest_stance.is_some_and(|l| {
        (contextual && l.basis == "baseline") || (!contextual && l.basis == "contextual")
    });
    let stance_raw_hue = if stance_basis_mismatch { p.amber } else { TEAL };
    let (stance_tag, stance_primary, stance_tip, stance_clickable) = match latest_stance {
        Some(latest) => {
            let tag = match latest.basis.as_str() {
                "baseline" => "Base turn",
                "contextual" => "Ctx turn",
                _ => "Recorded",
            }
            .to_owned();
            let first_drive = latest
                .stance
                .leading_drives
                .first()
                .map(|r| clean_stance_axis(r))
                .filter(|s| !s.is_empty());
            let first_restraint = latest
                .stance
                .restrained_axes
                .first()
                .map(|r| clean_stance_axis(r))
                .filter(|s| !s.is_empty());
            let primary = if let Some(d) = first_drive {
                format!("↑ {}", title(&d))
            } else if let Some(r) = first_restraint {
                format!("↓ {}", title(&r))
            } else if !latest.stance.discretionary_effect.is_empty() {
                "Voice recorded".to_owned()
            } else {
                "Recorded".to_owned()
            };
            let drives_str = latest
                .stance
                .leading_drives
                .iter()
                .map(|r| title(&clean_stance_axis(r)))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            let rest_str = latest
                .stance
                .restrained_axes
                .iter()
                .map(|r| title(&clean_stance_axis(r)))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            let mut tip = String::from("03 Stance · Latest recorded behavioral stance");
            if !drives_str.is_empty() {
                tip.push_str(&format!("\nDrives: ↑ {drives_str}"));
            }
            if !rest_str.is_empty() {
                tip.push_str(&format!("\nRestraints: ↓ {rest_str}"));
            }
            if !latest.stance.discretionary_effect.is_empty() {
                tip.push_str(&format!(
                    "\n“{}”",
                    excerpt(&latest.stance.discretionary_effect, 140)
                ));
            }
            if latest.has_character_use {
                tip.push_str("\nClick to trace neural paths for this decision");
            }
            (tag, primary, tip, latest.has_character_use)
        }
        None => (
            "Pending".to_owned(),
            "No stance yet".to_owned(),
            "03 Stance · No behavioral stance recorded for this persona and activity yet".to_owned(),
            false,
        ),
    };

    // Stage 4: Recorded Action
    let (action_tag, action_primary, action_tip, action_ref) = match latest_stance {
        Some(latest) => {
            let tag = latest
                .accepted_utc
                .get(11..16)
                .map(|t| format!("{t}Z"))
                .unwrap_or_else(|| "Latest".to_owned());
            let clean_reason = latest
                .judgment_reason
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let primary = if !clean_reason.is_empty() {
                clean_reason.clone()
            } else if !latest.stance.discretionary_effect.is_empty() {
                latest.stance.discretionary_effect.clone()
            } else {
                "Decision recorded".to_owned()
            };
            let mut tip = format!(
                "04 Action · {}",
                latest
                    .accepted_utc
                    .get(5..16)
                    .map(|ts| format!("{ts} UTC"))
                    .unwrap_or_else(|| "Latest decision".to_owned())
            );
            if !clean_reason.is_empty() {
                tip.push_str(&format!("\n{}", excerpt(&clean_reason, 180)));
            }
            let r = (!latest.response_ref.is_empty()).then(|| latest.response_ref.clone());
            if r.is_some() {
                tip.push_str("\nClick to inspect the complete retained decision record");
            }
            (tag, primary, tip, r)
        }
        None => (
            "—".to_owned(),
            "No action yet".to_owned(),
            "04 Action · No accepted decision recorded yet".to_owned(),
            None,
        ),
    };

    struct StageSpec<'a> {
        eyebrow: &'a str,
        tag: String,
        primary: String,
        raw_hue: Color32,
        accent: Color32,
        tip: String,
        clickable: bool,
    }
    let stages = [
        StageSpec {
            eyebrow: "TRAIT",
            tag: trait_tag,
            primary: trait_primary,
            raw_hue: hue,
            accent: p.ink(hue),
            tip: trait_tip,
            clickable: trait_axis_id.is_some(),
        },
        StageSpec {
            eyebrow: "HIDDEN",
            tag: hidden_tag,
            primary: hidden_primary,
            raw_hue: PURPLE,
            accent: p.ink(PURPLE),
            tip: hidden_tip,
            clickable: true,
        },
        StageSpec {
            eyebrow: "STANCE",
            tag: stance_tag,
            primary: stance_primary,
            raw_hue: stance_raw_hue,
            accent: p.ink(stance_raw_hue),
            tip: stance_tip,
            clickable: stance_clickable,
        },
        StageSpec {
            eyebrow: "ACTION",
            tag: action_tag,
            primary: action_primary,
            raw_hue: p.amber,
            accent: p.ink(p.amber),
            tip: action_tip,
            clickable: action_ref.is_some(),
        },
    ];

    let plate_w = if grid_2x2 {
        ((strip_rect.width() - pad_x * 2.0_f32 - col_gap) * 0.5_f32).max(96.0_f32)
    } else {
        ((strip_rect.width() - pad_x * 2.0_f32 - col_gap * 3.0_f32) / 4.0_f32).max(54.0_f32)
    };
    let plate_rects: [egui::Rect; 4] = std::array::from_fn(|i| {
        if grid_2x2 {
            let col = i % 2;
            let row = i / 2;
            let x0 = strip_rect.left() + pad_x + col as f32 * (plate_w + col_gap);
            let y0 = strip_rect.top() + pad_y + row as f32 * (plate_h + row_gap);
            egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(plate_w, plate_h))
        } else {
            let x0 = strip_rect.left() + pad_x + i as f32 * (plate_w + col_gap);
            egui::Rect::from_min_size(
                egui::pos2(x0, strip_rect.top() + pad_y),
                egui::vec2(plate_w, plate_h),
            )
        }
    });

    // Interactions before painting so hover highlight renders on the same frame
    let mut hovered = [false; 4];
    let mut clicked_stage: Option<usize> = None;
    for (i, stage) in stages.iter().enumerate() {
        let sense = if stage.clickable {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let mut resp = ui
            .interact(plate_rects[i], ui.id().with(("stance-causal-stage", i)), sense)
            .on_hover_text(&stage.tip);
        if stage.clickable {
            resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        hovered[i] = resp.hovered();
        if stage.clickable && resp.clicked() {
            clicked_stage = Some(i);
        }
    }

    // Paint recessed instrumentarium rail + specular hairline
    let painter = ui.painter_at(strip_rect);
    let well_fill = if dark { p.plinth } else { p.field };
    painter.rect(
        strip_rect,
        7,
        well_fill,
        Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            egui::pos2(strip_rect.left() + 8.0_f32, strip_rect.top() + 1.0_f32),
            egui::pos2(strip_rect.right() - 8.0_f32, strip_rect.top() + 1.0_f32),
        ],
        Stroke::new(1.0_f32, p.specular),
    );

    // Paint the 4 stage plates (1x4 wide, 2x2 below 660px) with galley-truncated labels
    let show_tag = plate_w >= 196.0_f32;
    for (i, stage) in stages.iter().enumerate() {
        let pr = plate_rects[i];
        let is_hov = hovered[i] && stage.clickable;
        let plate_fill = if is_hov {
            p.panel
                .lerp_to_gamma(stage.accent, if dark { 0.14_f32 } else { 0.09_f32 })
        } else {
            p.panel
        };
        let plate_stroke = if is_hov {
            Stroke::new(1.0_f32, stage.accent.gamma_multiply(0.68_f32))
        } else {
            Stroke::new(0.85_f32, p.border)
        };
        painter.rect(pr, 5, plate_fill, plate_stroke, egui::StrokeKind::Inside);

        // Left vertical jewel bar
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(pr.left() + 1.0_f32, pr.top() + 3.0_f32),
                egui::pos2(pr.left() + 3.5_f32, pr.bottom() - 3.0_f32),
            ),
            2,
            stage
                .accent
                .gamma_multiply(if is_hov { 1.0_f32 } else { 0.80_f32 }),
        );

        let cy = pr.center().y;
        let badge_x = pr.left() + 8.0_f32;
        let accent_on_plate = p.ink_on(stage.raw_hue, plate_fill);
        let eyebrow_g = egui::WidgetText::from(
            RichText::new(stage.eyebrow).monospace().size(10.0_f32),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        );
        let eyebrow_sz = eyebrow_g.size();
        painter.galley(
            egui::pos2(badge_x, cy - eyebrow_sz.y * 0.5_f32),
            eyebrow_g,
            accent_on_plate,
        );
        let text_x = badge_x + eyebrow_sz.x + 6.0_f32;
        let tag_g = show_tag.then(|| {
            egui::WidgetText::from(RichText::new(&stage.tag).monospace().size(10.0_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    72.0_f32,
                    egui::FontSelection::Default,
                )
        });
        let right_reserve = tag_g.as_ref().map_or(7.0_f32, |g| g.size().x + 12.0_f32);
        let primary_w = (pr.right() - right_reserve - text_x).max(20.0_f32);
        let primary_col = if is_hov {
            accent_on_plate
        } else if !stage.clickable && i >= 2 && latest_stance.is_none() {
            p.ink_on(p.muted, plate_fill)
        } else {
            p.ink_on(p.text, plate_fill)
        };
        let primary_g = egui::WidgetText::from(RichText::new(&stage.primary).size(11.0_f32))
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                primary_w,
                egui::FontSelection::Default,
            );
        let primary_h = primary_g.size().y;
        painter.galley(
            egui::pos2(text_x, cy - primary_h * 0.5_f32),
            primary_g,
            primary_col,
        );
        if let Some(tg) = tag_g {
            let tg_sz = tg.size();
            painter.galley(
                egui::pos2(pr.right() - 6.0_f32 - tg_sz.x, cy - tg_sz.y * 0.5_f32),
                tg,
                p.ink_on(p.muted, plate_fill),
            );
        }

        // Vector chevron bridge between horizontal neighbors
        let draw_horiz = if grid_2x2 {
            i == 0 || i == 2
        } else {
            i + 1 < 4
        };
        if draw_horiz {
            let x_l = pr.right() + 2.0_f32;
            let x_r = plate_rects[i + 1].left() - 2.0_f32;
            let arrow_col = stage
                .accent
                .gamma_multiply(if dark { 0.65_f32 } else { 0.72_f32 });
            painter.line_segment(
                [egui::pos2(x_l, cy), egui::pos2(x_r - 4.0_f32, cy)],
                Stroke::new(1.1_f32, arrow_col),
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(x_r, cy),
                    egui::pos2(x_r - 4.8_f32, cy - 3.0_f32),
                    egui::pos2(x_r - 4.8_f32, cy + 3.0_f32),
                ],
                arrow_col,
                Stroke::NONE,
            ));
        }
    }
    if grid_2x2 {
        let cx = strip_rect.center().x;
        let y_top = plate_rects[0].bottom() + 1.0_f32;
        let y_bot = plate_rects[2].top() - 1.0_f32;
        if y_bot > y_top + 1.5_f32 {
            let down_col = stages[1]
                .accent
                .gamma_multiply(if dark { 0.65_f32 } else { 0.72_f32 });
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(cx, y_bot),
                    egui::pos2(cx - 3.5_f32, y_top),
                    egui::pos2(cx + 3.5_f32, y_top),
                ],
                down_col,
                Stroke::NONE,
            ));
        }
    }

    match clicked_stage {
        Some(0) => trait_axis_id.map(CausalStripAction::FocusAxis),
        Some(1) => Some(CausalStripAction::JumpCathedral),
        Some(2) => Some(CausalStripAction::TraceDecision),
        Some(3) => action_ref.map(CausalStripAction::InspectDecision),
        _ => None,
    }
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

#[allow(clippy::too_many_arguments)]
fn show_latest_stance_card(
    ui: &mut Ui,
    latest: &LatestStance,
    contextual_selected: bool,
    contextual_sync_view: Option<InputView>,
    contract: &FeatureContract,
    hue: Color32,
    p: theme::Palette,
) -> Option<StanceAction> {
    let stance = &latest.stance;
    let dark = p.dark;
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
            top: 7,
            bottom: 7,
        })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                ui.strong("Latest behavioral stance");
                ui.label(
                    RichText::new(&subtitle)
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
                if contextual_selected && latest.basis == "baseline" {
                    tip_badge(
                        ui,
                        "Baseline turn",
                        p.amber,
                        Some("The latest decision turn ran at unknown-input baseline; the compass and pathway focus below reflect the selected Recorded contextual appraisal."),
                    );
                    if ui
                        .small_button("Sync compass to stance turn")
                        .on_hover_text(
                            "Switch the left 12-Axis Compass and Pathway decomposition to Baseline so they match this stance turn",
                        )
                        .clicked()
                    {
                        action = Some(StanceAction::SyncCompass(InputView::Baseline));
                    }
                } else if !contextual_selected && latest.basis == "contextual" {
                    tip_badge(
                        ui,
                        "Contextual turn",
                        TEAL,
                        Some("The latest decision turn ran on a contextual appraisal; the compass above reflects the currently selected Baseline view."),
                    );
                    if let Some(ctx_view) = contextual_sync_view {
                        if ui
                            .small_button("Sync compass to stance turn")
                            .on_hover_text(
                                "Switch the left 12-Axis Compass and Pathway decomposition to the recorded contextual appraisal matching this stance turn",
                            )
                            .clicked()
                        {
                            action = Some(StanceAction::SyncCompass(ctx_view));
                        }
                    }
                }
            });
            ui.add_space(4.0_f32);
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
                        tip_badge(ui, &format!("↓ {}", title(&clean)), p.amber, Some(&tip));
                    }
                });
                has_drives = true;
                has_body = true;
            }
            if !stance.discretionary_effect.is_empty() {
                if has_drives {
                    let (conn_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 15.0_f32),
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
                    ui.add_space(5.0_f32);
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
                        top: 7,
                        bottom: 7,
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
        for (view, label, tip) in [
            (
                InputView::Next,
                "Next",
                "Evaluate using the next scheduled decision input for this activity",
            ),
            (
                InputView::Recorded,
                "Recorded",
                "Evaluate using the latest saved contextual appraisal for this activity",
            ),
            (
                InputView::Baseline,
                "Baseline",
                "Evaluate the active model with all appraisal inputs unknown",
            ),
        ] {
            let resp = ui
                .selectable_value(&mut self.character_input, view, label)
                .on_hover_text(tip);
            if resp.clicked() || resp.changed() {
                manual_click = true;
            }
        }
        if manual_click {
            ui.data_mut(|data| data.insert_temp(manual_id, self.character_input));
        }
    }

    fn character_counts(&self, ui: &Ui, epoch: u64) -> Arc<CharacterCountsData> {
        let key = CharacterCountsKey {
            root: self.root.clone(),
            persona: self.persona.clone(),
            work: self.work.clone(),
            events_len: self.events.len(),
            first_event_seq: self.events.first().and_then(|e| e["event"].as_i64()),
            last_event_seq: self.events.last().and_then(|e| e["event"].as_i64()),
            cursor: self.cursor,
            decisions_len: self.character_decisions.len(),
            last_decision_order: self
                .character_decisions
                .last()
                .and_then(|d| d["order"].as_i64()),
            candidates_len: self.snapshot.candidates.len(),
            development_len: self.records("development").len(),
            assessments_len: self.snapshot.assessments.len(),
            epoch,
        };
        let cache_id = egui::Id::new((
            "character-lab-counts",
            self.persona.as_str(),
            self.work.as_str(),
        ));
        if let Some(cached) = ui
            .ctx()
            .data(|d| d.get_temp::<CachedCharacterCounts>(cache_id))
        {
            if cached.key == key {
                return Arc::clone(&cached.data);
            }
        }

        let mut revision_activations = 0usize;
        let mut recent_activation_indices = Vec::with_capacity(3);
        for (idx, e) in self.events.iter().enumerate().rev() {
            if e["kind"] == "model_changed" && e["actor"] == self.persona {
                revision_activations += 1;
                if recent_activation_indices.len() < 3 {
                    recent_activation_indices.push(idx);
                }
            }
        }
        let revision_count = if revision_activations > 0 {
            revision_activations
        } else {
            self.snapshot
                .candidates
                .iter()
                .filter(|c| c["body"]["owner"] == self.persona)
                .count()
        };
        let dev_questions = self
            .records("development")
            .iter()
            .filter(|q| q["body"]["owner"] == self.persona)
            .count();
        let comparison_count = self
            .snapshot
            .assessments
            .iter()
            .filter(|r| r["owner"] == self.persona)
            .count();

        let mut dev_decisions_task = 0usize;
        let mut dev_decisions_all = 0usize;
        let mut task_has_evolution = false;
        let mut any_task_has_evolution = epoch > 1;
        let mut latest_stance: Option<LatestStance> = None;
        let mut latest_char_use_decision: Option<Value> = None;
        let mut recent_history_refs: Vec<(String, Option<String>, String)> = Vec::with_capacity(3);

        for d in self.character_decisions.iter().rev() {
            if d["actor"] != self.persona {
                continue;
            }
            dev_decisions_all += 1;
            let same_work = d["work"] == self.work;
            if same_work {
                dev_decisions_task += 1;
                if latest_stance.is_none() {
                    if let Some(stance) =
                        d.get("character_stance").and_then(parse_behavioral_stance)
                    {
                        latest_stance = Some(LatestStance {
                            stance,
                            accepted_utc: s(d, "accepted_utc").to_owned(),
                            basis: s(d, "basis").to_owned(),
                            judgment_reason: s(&d["judgment"], "reason").trim().to_owned(),
                            response_ref: s(d, "response").to_owned(),
                            has_character_use: d["character_use"].is_string(),
                            decision: d.clone(),
                        });
                    }
                }
                if latest_char_use_decision.is_none() && d["character_use"].is_string() {
                    latest_char_use_decision = Some(d.clone());
                }
                if recent_history_refs.len() < 3
                    && (d["character_use"].is_string() || !s(d, "request").is_empty())
                {
                    recent_history_refs.push((
                        s(d, "invocation").to_owned(),
                        d["character_use"].as_str().map(str::to_owned),
                        s(d, "request").to_owned(),
                    ));
                }
            }
            if !task_has_evolution || !any_task_has_evolution {
                let has_evo = matches!(
                    d["next_model"]["kind"].as_str(),
                    Some("activate" | "rollback")
                ) || d["maintenance"]["kind"] == "trial"
                    || d["operations"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op["tool"] == "persona.patch"));
                if has_evo {
                    any_task_has_evolution = true;
                    if same_work {
                        task_has_evolution = true;
                    }
                }
            }
        }

        let data = Arc::new(CharacterCountsData {
            revision_count,
            dev_questions,
            dev_decisions_task,
            dev_decisions_all,
            comparison_count,
            task_has_evolution,
            any_task_has_evolution,
            latest_stance,
            latest_char_use_decision,
            recent_history_refs,
            recent_activation_indices,
        });
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                cache_id,
                CachedCharacterCounts {
                    key,
                    data: Arc::clone(&data),
                },
            );
        });
        data
    }

    #[allow(clippy::too_many_arguments)]
    fn cached_character_state(
        &self,
        ui: &Ui,
        character: &data::Character,
        contract: &FeatureContract,
        eval_pair: Option<&(Evaluation, bool)>,
        is_what_if: bool,
        history: Option<&Arc<CharacterHistory>>,
        provenance_age: Option<u64>,
    ) -> Option<Arc<Value>> {
        let (evaluation, contextual) = eval_pair?;
        let view = self.character_input;
        let events_len = self.events.len();
        let first_event_seq = self.events.first().and_then(|e| e["event"].as_i64());
        let last_event_seq = self.events.last().and_then(|e| e["event"].as_i64());
        let decisions_len = self.character_decisions.len();
        let cursor = self.cursor;
        let cache_id = egui::Id::new((
            "character-lab-state",
            self.persona.as_str(),
            self.work.as_str(),
        ));

        if let Some(cached) = ui
            .ctx()
            .data(|d| d.get_temp::<CachedCharacterState>(cache_id))
        {
            let history_same = match (&cached.history, history) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            };
            if history_same
                && cached.root == self.root
                && cached.persona == self.persona
                && cached.work == self.work
                && cached.input_view == view
                && cached.is_what_if == is_what_if
                && cached.contextual == *contextual
                && cached.model_digest == character.numerical
                && cached.baseline_model_digest == character.baseline.model
                && cached.eval_model_digest == evaluation.model
                && cached.provenance_age == provenance_age
                && cached.events_len == events_len
                && cached.first_event_seq == first_event_seq
                && cached.last_event_seq == last_event_seq
                && cached.decisions_len == decisions_len
                && cached.cursor == cursor
                && cached.eval_appraisal == evaluation.appraisal
            {
                return cached.state.clone();
            }
        }

        let same_model = evaluation.model == character.baseline.model;
        let previous_eval = if is_what_if || view == InputView::Baseline {
            None
        } else if let Some(hist) = history {
            if hist.latest_eval.as_ref() == Some(evaluation) {
                hist.prior_eval.as_ref()
            } else {
                hist.latest_eval.as_ref()
            }
        } else {
            None
        };
        let mut computed: Option<Value> = if same_model {
            projection::character_state_with_history(
                &character.model,
                contract,
                evaluation,
                &character.baseline,
                *contextual,
                previous_eval,
                if is_what_if || view == InputView::Baseline {
                    None
                } else {
                    provenance_age
                },
            )
            .ok()
        } else {
            history.and_then(|h| {
                (h.latest_eval.as_ref() == Some(evaluation))
                    .then(|| h.latest_state.clone())
                    .flatten()
            })
        };
        if !is_what_if {
            if let (Some(state), Some(hist)) = (&mut computed, history) {
                if view != InputView::Baseline
                    && state.get("recent_shifts").is_none()
                    && hist.latest_eval.as_ref() == Some(evaluation)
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
        }
        let state = computed.map(Arc::new);
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                cache_id,
                CachedCharacterState {
                    root: self.root.clone(),
                    persona: self.persona.clone(),
                    work: self.work.clone(),
                    input_view: view,
                    is_what_if,
                    contextual: *contextual,
                    model_digest: character.numerical.clone(),
                    baseline_model_digest: character.baseline.model.clone(),
                    eval_model_digest: evaluation.model.clone(),
                    eval_appraisal: evaluation.appraisal.clone(),
                    provenance_age,
                    events_len,
                    first_event_seq,
                    last_event_seq,
                    decisions_len,
                    cursor,
                    history: history.cloned(),
                    state: state.clone(),
                },
            );
        });
        state
    }

    fn character_history_from_refs(
        &self,
        ui: &Ui,
        recent_refs: &[(String, Option<String>, String)],
    ) -> Option<Arc<CharacterHistory>> {
        if recent_refs.is_empty() {
            return None;
        }
        let cache_id = egui::Id::new("character-lab-history-cache");
        let slot_key = (self.root.clone(), self.persona.clone(), self.work.clone());
        let owned_refs = || -> (Vec<String>, Vec<(Option<String>, String)>) {
            let keys = recent_refs.iter().map(|(inv, _, _)| inv.clone()).collect();
            let refs = recent_refs
                .iter()
                .map(|(_, char_use, req)| (char_use.clone(), req.clone()))
                .collect();
            (keys, refs)
        };
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let mut repaint_after = None;
        let result = ui.data_mut(|data| {
            let cache = data.get_temp_mut_or_insert_with(cache_id, CharacterHistoryCache::default);
            let idx = if let Some(pos) = cache.entries.iter().position(|(k, _)| *k == slot_key) {
                let last_idx = cache.entries.len() - 1;
                if pos != last_idx {
                    let item = cache.entries.remove(pos);
                    cache.entries.push(item);
                }
                cache.entries.len() - 1
            } else {
                if cache.entries.len() >= CHARACTER_HISTORY_CACHE_MAX {
                    cache.entries.remove(0);
                }
                let (keys, refs) = owned_refs();
                cache.entries.push((
                    slot_key,
                    CharacterHistorySlot {
                        keys,
                        pending: spawn_character_history_load(
                            self.root.clone(),
                            refs,
                            ctx.clone(),
                        ),
                        last: None,
                        retry_after: None,
                    },
                ));
                cache.entries.len() - 1
            };
            let holder = &mut cache.entries[idx].1;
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
            let keys_match = holder.keys.len() == recent_refs.len()
                && holder
                    .keys
                    .iter()
                    .zip(recent_refs.iter())
                    .all(|(k, (inv, _, _))| k == inv);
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

    pub(super) fn character(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let dark = p.dark;
        let work_filter_owned = (!self.work.is_empty()).then(|| self.work.clone());

        // --- ROW 1: Compact 40px Blender Studio Mind Control Ribbon ---
        let mut toggle_appraisal_drawer = false;
        let appraisal_drawer_id = egui::Id::new((
            "mind-studio-appraisal-drawer",
            &self.root,
            &self.persona,
            &self.work,
        ));
        let drawer_open = ui
            .data(|d| d.get_temp::<bool>(appraisal_drawer_id))
            .unwrap_or(false);

        let key = (self.work.clone(), self.persona.clone());
        let part = self.participation(&self.persona);
        let provenance = self.snapshot.appraisal_provenance.get(&key);
        let observed_basis = Basis::observed(&part, provenance);
        let reconsider_due = provenance.is_some_and(|v| v["reconsideration"]["due"] == true);

        egui::Frame::new()
            .fill(p.panel)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    // Persona switcher: compact popup when > 4 personas, inline pills when <= 4 (zero JSON clones!)
                    let personas = self.records("personas");
                    let mut picked_persona: Option<String> = None;
                    if personas.len() > 4 {
                        let sel_rec = personas.iter().find(|r| s(&r["body"], "id") == self.persona);
                        let sel_label = sel_rec
                            .map(|r| s(&r["body"], "label"))
                            .filter(|l| !l.is_empty())
                            .unwrap_or_else(|| self.label(&self.persona))
                            .to_owned();
                        let sel_ep = sel_rec
                            .and_then(|r| r["body"]["epoch"].as_u64())
                            .unwrap_or(0);
                        let raw_hue = self.color(&self.persona);
                        let btn_fill = p.selection;
                        let btn_stroke = Stroke::new(
                            1.1_f32,
                            p.ink_on(raw_hue, btn_fill).gamma_multiply(0.75_f32),
                        );
                        let btn_resp = egui::Frame::new()
                            .fill(btn_fill)
                            .stroke(btn_stroke)
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(7, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    let (s_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(18.0_f32, 18.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    self.paint_persona_sigil(
                                        ui,
                                        s_rect,
                                        &self.persona,
                                        work_filter_owned.as_deref(),
                                    );
                                    ui.label(
                                        RichText::new(&sel_label)
                                            .size(12.5_f32)
                                            .strong()
                                            .color(p.ink_on(p.text, btn_fill)),
                                    );
                                    if sel_ep > 0 {
                                        ui.label(
                                            RichText::new(format!("E{sel_ep}"))
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(if sel_ep > 1 {
                                                    p.ink_on(TEAL, btn_fill)
                                                } else {
                                                    p.ink_on(p.muted, btn_fill)
                                                }),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format!("· {} ▾", personas.len()))
                                            .size(11.0_f32)
                                            .color(p.ink_on(p.muted, btn_fill)),
                                    );
                                });
                            })
                            .response;
                        let toggle = ui
                            .interact(
                                btn_resp.rect,
                                ui.id().with("mind-persona-switcher"),
                                egui::Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "Switch persona ({} in workspace)",
                                personas.len()
                            ));
                        toggle.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::ComboBox,
                                true,
                                format!("Persona switcher: {sel_label}"),
                            )
                        });
                        egui::Popup::from_toggle_button_response(&toggle)
                            .id(ui.id().with("mind-persona-switcher-popup"))
                            .gap(4.0_f32)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                ui.set_min_width(210.0_f32);
                                egui::ScrollArea::vertical()
                                    .id_salt("mind-persona-switcher-scroll")
                                    .max_height(320.0_f32)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 3.0_f32;
                                        for person_rec in personas {
                                            let b = &person_rec["body"];
                                            let id = s(b, "id");
                                            let ep = b["epoch"].as_u64().unwrap_or(0);
                                            let is_sel = self.persona == id;
                                            let row_hue = self.color(id);
                                            let row_fill = if is_sel {
                                                p.selection
                                            } else {
                                                p.field
                                            };
                                            let row_stroke = if is_sel {
                                                Stroke::new(
                                                    1.0_f32,
                                                    p.ink_on(row_hue, row_fill)
                                                        .gamma_multiply(0.75_f32),
                                                )
                                            } else {
                                                Stroke::new(0.75_f32, p.hairline)
                                            };
                                            let row_resp = egui::Frame::new()
                                                .fill(row_fill)
                                                .stroke(row_stroke)
                                                .corner_radius(5)
                                                .inner_margin(egui::Margin::symmetric(7, 4))
                                                .show(ui, |ui| {
                                                    ui.set_min_width(ui.available_width());
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                        let (s_rect, _) = ui.allocate_exact_size(
                                                            egui::vec2(18.0_f32, 18.0_f32),
                                                            egui::Sense::hover(),
                                                        );
                                                        self.paint_persona_sigil(
                                                            ui,
                                                            s_rect,
                                                            id,
                                                            work_filter_owned.as_deref(),
                                                        );
                                                        ui.label(
                                                            RichText::new(s(b, "label"))
                                                                .size(12.5_f32)
                                                                .strong()
                                                                .color(if is_sel {
                                                                    p.ink_on(p.text, row_fill)
                                                                } else {
                                                                    p.ink_on(row_hue, row_fill)
                                                                }),
                                                        );
                                                        if ep > 0 {
                                                            ui.with_layout(
                                                                egui::Layout::right_to_left(
                                                                    egui::Align::Center,
                                                                ),
                                                                |ui| {
                                                                    ui.label(
                                                                        RichText::new(format!(
                                                                            "E{ep}"
                                                                        ))
                                                                        .monospace()
                                                                        .size(10.5_f32)
                                                                        .color(if ep > 1 {
                                                                            p.ink_on(TEAL, row_fill)
                                                                        } else {
                                                                            p.ink_on(
                                                                                p.muted,
                                                                                row_fill,
                                                                            )
                                                                        }),
                                                                    );
                                                                },
                                                            );
                                                        }
                                                    });
                                                })
                                                .response;
                                            let click = ui
                                                .interact(
                                                    row_resp.rect,
                                                    ui.id().with(("mind-persona-popup-item", id)),
                                                    egui::Sense::click(),
                                                )
                                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                                            if click.clicked() {
                                                picked_persona = Some(id.to_owned());
                                                ui.close();
                                            }
                                        }
                                    });
                            });
                    } else {
                        for person_rec in personas {
                            let b = &person_rec["body"];
                            let id = s(b, "id");
                            let ep = b["epoch"].as_u64().unwrap_or(0);
                            let is_sel = self.persona == id;
                            let raw_hue = self.color(id);
                            let chip_fill = if is_sel { p.selection } else { p.field };
                            let chip_hue_ink = p.ink_on(raw_hue, chip_fill);
                            let chip_stroke = if is_sel {
                                Stroke::new(1.1_f32, chip_hue_ink.gamma_multiply(0.75_f32))
                            } else {
                                Stroke::new(0.85_f32, p.border)
                            };
                            let resp = egui::Frame::new()
                                .fill(chip_fill)
                                .stroke(chip_stroke)
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(6, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                                        let (s_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(18.0_f32, 18.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        self.paint_persona_sigil(
                                            ui,
                                            s_rect,
                                            id,
                                            work_filter_owned.as_deref(),
                                        );
                                        ui.label(
                                            RichText::new(s(b, "label"))
                                                .size(12.5_f32)
                                                .strong()
                                                .color(if is_sel {
                                                    p.ink_on(p.text, chip_fill)
                                                } else {
                                                    chip_hue_ink
                                                }),
                                        );
                                        if ep > 0 {
                                            ui.label(
                                                RichText::new(format!("E{ep}"))
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .color(if ep > 1 {
                                                        p.ink_on(TEAL, chip_fill)
                                                    } else {
                                                        p.ink_on(p.muted, chip_fill)
                                                    }),
                                            );
                                        }
                                    });
                                })
                                .response;
                            let click = ui
                                .interact(
                                    resp.rect,
                                    ui.id().with(("mind-persona-pill", id)),
                                    egui::Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if click.clicked() {
                                picked_persona = Some(id.to_owned());
                            }
                        }
                    }
                    if let Some(pid) = picked_persona {
                        self.persona = pid;
                    }

                    if self.home_index.activities.len() > 1 {
                        ui.separator();
                        let cur_title = widgets::short_text(self.task_title(), 32);
                        let mut picked_work = None;
                        egui::ComboBox::from_id_salt("character-lab-activity")
                            .selected_text(cur_title)
                            .width(205.0_f32)
                            .show_ui(ui, |ui| {
                                for act in &self.home_index.activities {
                                    if ui
                                        .selectable_label(
                                            act.id == self.work,
                                            widgets::short_text(&act.title, 48),
                                        )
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

                    ui.separator();
                    self.character_view_options(ui);

                    // Collapsible Appraisal Provenance Drawer Chip (replaces the 175px dead wall!)
                    let (basis_tag, basis_col) = match observed_basis {
                        Basis::Contextual => ("Contextual", TEAL),
                        Basis::Baseline => ("Baseline", theme::ACCENT),
                        Basis::Pending => ("Pending", p.muted),
                        Basis::NoParticipation => ("Inactive", p.muted),
                        Basis::Unknown => ("Appraisal", p.muted),
                    };
                    let chevron = if drawer_open { "▴" } else { "▾" };
                    let chip_text = if reconsider_due {
                        format!("● {basis_tag} · Due {chevron}")
                    } else {
                        format!("Appraisal · {basis_tag} {chevron}")
                    };
                    let raw_chip_hue = if reconsider_due {
                        theme::ACCENT
                    } else {
                        basis_col
                    };
                    let chip_tint = p.ink(raw_chip_hue);
                    let chip_fill = if drawer_open {
                        p.selection
                    } else {
                        chip_tint.gamma_multiply(if dark { 0.11_f32 } else { 0.09_f32 })
                    };
                    let chip_text_col = if drawer_open {
                        p.ink_on(p.text, chip_fill)
                    } else {
                        p.ink_on(raw_chip_hue, chip_fill)
                    };
                    let drawer_btn = egui::Button::new(
                        RichText::new(chip_text)
                            .size(11.5_f32)
                            .color(chip_text_col),
                    )
                    .small()
                    .fill(chip_fill)
                    .stroke(Stroke::new(
                        0.85_f32,
                        chip_tint.gamma_multiply(if drawer_open { 0.65_f32 } else { 0.35_f32 }),
                    ));
                    if ui
                        .add(drawer_btn)
                        .on_hover_text("Toggle next decision appraisal inputs, conditions, and provenance history")
                        .clicked()
                    {
                        toggle_appraisal_drawer = true;
                    }
                });
            });

        if toggle_appraisal_drawer {
            ui.data_mut(|d| d.insert_temp(appraisal_drawer_id, !drawer_open));
        }

        let person = self.selected_person();
        let Some(character) = self.snapshot.characters.get(&self.persona).cloned() else {
            ui.add_space(12.0_f32);
            design::state_card(
                ui,
                design::StateKind::Empty,
                "No active character model yet",
                "The selected persona has not activated a numerical character model yet.",
                |_| {},
            );
            return;
        };

        let epoch = person["epoch"].as_u64().unwrap_or(0);
        let counts = self.character_counts(ui, epoch);
        let revision_count = counts.revision_count;
        let dev_questions = counts.dev_questions;

        // Smart default: if evolved persona has 0 switches/proposals on selected task while
        // workspace-wide history has switches/proposals, default Development to Across all tasks.
        self.sync_development_scope(
            ui,
            counts.task_has_evolution,
            counts.any_task_has_evolution,
        );

        let dev_decisions = if self.development_all_work {
            counts.dev_decisions_all
        } else {
            counts.dev_decisions_task
        };
        let development_count = if dev_decisions > 0 {
            dev_decisions
        } else {
            dev_questions
        };
        let comparison_count = counts.comparison_count;

        // Optional expandable Appraisal Provenance Drawer (0px tall when collapsed!)
        if drawer_open {
            ui.add_space(6.0_f32);
            self.appraisal_origin(ui, true);
        }

        ui.add_space(6.0_f32);

        // --- ROW 2: 5 Unified Sculptural Inspection Lenses (Studio segmented_tabs) ---
        let active_lens: usize = match self.character_tab {
            0 => 0,
            1 | 2 | 9 => 1,
            3 | 4 | 7 | 10 => 2,
            5 => 3,
            6 | 8 => 4,
            _ => 0,
        };
        let evolution_badge_count = comparison_count + revision_count;
        let evolution_label = if epoch > 1 {
            format!("Evolution · E1→E{epoch}")
        } else {
            "Evolution & Maturation".to_owned()
        };
        let mut selected_lens = active_lens;
        let lens_items: [(usize, &str, Option<usize>); 5] = [
            (0, "Stance & Voice", None),
            (
                1,
                "Synaptic Cathedral",
                Some(character.model.parameters.len()),
            ),
            (
                2,
                evolution_label.as_str(),
                (evolution_badge_count > 0).then_some(evolution_badge_count),
            ),
            (3, "What-If Synth", None),
            (4, "Life & Bonds", None),
        ];
        if design::segmented_tabs(
            ui,
            ("character-lab-lenses", &self.persona),
            &mut selected_lens,
            &lens_items,
            Some(self.color(&self.persona)),
        ) {
            self.character_tab = match selected_lens {
                0 => 0,
                1 => 1,
                2 => {
                    if comparison_count > 0 || epoch > 1 {
                        10
                    } else {
                        4
                    }
                }
                3 => 5,
                4 => 6,
                _ => 0,
            };
        }
        ui.add_space(4.0_f32);

        // Lens 2 (Synaptic Cathedral) gets 100% full width so all 18 inputs + VAD + H + 12 outputs
        // and the 2-pane Parameter Matrix + Heatmap shine unclipped above the fold!
        if matches!(self.character_tab, 1 | 2 | 9) {
            self.character_cathedral_lens(
                ui,
                &person,
                &character,
                epoch,
                counts.latest_char_use_decision.as_ref(),
            );
            return;
        }

        // Compute canonical evaluation + memoized live What-If override for the Persistent Left Mind Stage
        let contract = fast_contract();
        let synth_id = egui::Id::new(("what-if-synth-state", &self.root, &self.persona));
        let synth_state = ui
            .data(|d| d.get_temp::<WhatIfSynthState>(synth_id))
            .unwrap_or_default();
        let live_what_if = self.character_tab == 5;
        let what_if_cache_id = egui::Id::new(("what-if-eval-cache", &self.root, &self.persona));
        let what_if_eval: Option<(Evaluation, bool)> = if live_what_if {
            let cached = resolve_what_if_eval(
                ui,
                what_if_cache_id,
                &character,
                contract,
                &synth_state.values,
            );
            let is_ctx = !synth_state.values.is_empty();
            cached.current.ok().map(|ev| ((*ev).clone(), is_ctx))
        } else {
            None
        };

        let base_eval_pair = self.evaluation(self.character_input);
        let stage_eval_pair = what_if_eval.as_ref().or(base_eval_pair.as_ref());
        let stage_provenance_age = if !live_what_if
            && stage_eval_pair.is_some_and(|(_, contextual)| *contextual)
        {
            let prov_key = (self.work.clone(), self.persona.clone());
            self.snapshot
                .appraisal_provenance
                .get(&prov_key)
                .and_then(|v| v["accepted_decisions_since"].as_u64())
        } else {
            None
        };
        let history = if live_what_if {
            None
        } else {
            self.character_history_from_refs(ui, &counts.recent_history_refs)
        };
        let stage_character_state = self.cached_character_state(
            ui,
            &character,
            contract,
            stage_eval_pair,
            live_what_if,
            history.as_ref(),
            stage_provenance_age,
        );

        // --- PERSISTENT SPLIT-STAGE LIVING MIND STUDIO ---
        let avail_w = ui.available_width();
        let avail_h = ui.available_height().max(420.0_f32);
        let split = avail_w >= 920.0_f32;

        if split {
            let left_w = (avail_w * 0.30_f32).clamp(300.0_f32, 344.0_f32);
            let right_w = (avail_w - left_w - 18.0_f32).max(360.0_f32);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0_f32;
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(left_w);
                        egui::ScrollArea::vertical()
                            .id_salt(("mind-stage-left", &self.persona))
                            .max_height(avail_h)
                            .show(ui, |ui| {
                                self.paint_left_mind_stage(
                                    ui,
                                    &person,
                                    &character,
                                    contract,
                                    epoch,
                                    stage_eval_pair,
                                    stage_character_state.as_deref(),
                                    stage_provenance_age,
                                    live_what_if,
                                    synth_state.values.len(),
                                );
                            });
                    },
                );
                ui.separator();
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(right_w);
                        self.character_right_lens(
                            ui,
                            &person,
                            &character,
                            contract,
                            epoch,
                            revision_count,
                            dev_questions,
                            development_count,
                            comparison_count,
                            base_eval_pair.as_ref(),
                            stage_character_state.as_deref(),
                            counts.latest_stance.as_ref(),
                            &counts.recent_activation_indices,
                            synth_id,
                            avail_h,
                        );
                    },
                );
            });
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("mind-stage-stacked", &self.persona, self.character_tab))
                .show(ui, |ui| {
                    self.paint_left_mind_stage(
                        ui,
                        &person,
                        &character,
                        contract,
                        epoch,
                        stage_eval_pair,
                        stage_character_state.as_deref(),
                        stage_provenance_age,
                        live_what_if,
                        synth_state.values.len(),
                    );
                    ui.add_space(10.0_f32);
                    ui.separator();
                    ui.add_space(6.0_f32);
                    self.character_right_lens(
                        ui,
                        &person,
                        &character,
                        contract,
                        epoch,
                        revision_count,
                        dev_questions,
                        development_count,
                        comparison_count,
                        base_eval_pair.as_ref(),
                        stage_character_state.as_deref(),
                        counts.latest_stance.as_ref(),
                        &counts.recent_activation_indices,
                        synth_id,
                        avail_h,
                    );
                });
        }
    }

    fn sync_development_scope(
        &mut self,
        ui: &Ui,
        task_has_evolution: bool,
        any_task_has_evolution: bool,
    ) {
        let manual_id = egui::Id::new((
            "dev-scope-manual",
            &self.root,
            &self.persona,
            &self.work,
        ));
        if ui
            .data(|d| d.get_temp::<bool>(manual_id))
            .unwrap_or(false)
        {
            return;
        }
        if !task_has_evolution && any_task_has_evolution {
            self.development_all_work = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_left_mind_stage(
        &mut self,
        ui: &mut Ui,
        person: &Value,
        character: &data::Character,
        contract: &FeatureContract,
        epoch: u64,
        eval_pair: Option<&(Evaluation, bool)>,
        character_state: Option<&Value>,
        provenance_age: Option<u64>,
        is_what_if: bool,
        what_if_known_count: usize,
    ) {
        let p = theme::palette(ui);
        let dark = p.dark;
        let person_label = s(person, "label");
        let display_name = if person_label.is_empty() {
            self.label(&self.persona).to_owned()
        } else {
            person_label.to_owned()
        };
        let hue = self.color(&self.persona);
        let hue_ink = p.ink(hue);
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());

        // 1. Hero Sculptural Identity Plate
        card(ui)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (av_rect, av_resp) = ui.allocate_exact_size(
                        egui::vec2(50.0_f32, 50.0_f32),
                        egui::Sense::hover(),
                    );
                    if is_what_if {
                        if let Some((ev, ctx_active)) = eval_pair {
                            let mut spec = design::PersonaSigilSpec::seeded(&self.persona);
                            spec.epoch = epoch;
                            spec.contextual = *ctx_active;
                            let mut inc = [0.0_f32; 12];
                            let mut base = [0.0_f32; 12];
                            for (i, ax) in contract.outputs.iter().take(12).enumerate() {
                                inc[i] = ev
                                    .outputs
                                    .get(&ax.id)
                                    .map(|o| o.value as f32)
                                    .unwrap_or(0.0_f32);
                                base[i] = character
                                    .baseline
                                    .outputs
                                    .get(&ax.id)
                                    .map(|o| o.value as f32)
                                    .unwrap_or(0.0_f32);
                            }
                            spec.inclinations = Some(inc);
                            spec.baseline = Some(base);
                            let read_vad = |k: &str| {
                                ev.appraisal
                                    .features
                                    .get(k)
                                    .and_then(|f| f.value)
                                    .filter(|v| v.is_finite())
                                    .map(|v| (v as f32).clamp(-1.0_f32, 1.0_f32))
                            };
                            if let (Some(v), Some(a), Some(d)) =
                                (read_vad("valence"), read_vad("arousal"), read_vad("dominance"))
                            {
                                spec.vad = Some([v, a, d]);
                            }
                            design::persona_sigil(ui, av_rect, &display_name, hue, &spec);
                        } else {
                            self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter);
                        }
                    } else {
                        self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter);
                    }
                    av_resp.on_hover_text(format!("{display_name} · live Optical Astrolabe sigil"));
                    ui.add_space(6.0_f32);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            // Pure persona name only inside design::display (never arrows!)
                            ui.label(design::display(&display_name, 22.0_f32).color(hue_ink));
                            if epoch > 0 {
                                theme::badge(ui, &format!("Epoch {epoch}"), hue);
                            } else {
                                theme::badge(ui, "Unactivated", p.muted);
                            }
                        });
                        ui.label(
                            RichText::new(format!(
                                "{} in · {} hid · {} out · {} coeff",
                                contract.inputs.len(),
                                character.model.hidden_units,
                                contract.outputs.len(),
                                character.model.parameters.len(),
                            ))
                            .monospace()
                            .size(10.5_f32)
                            .color(p.muted),
                        );
                    });
                });
            });

        ui.add_space(7.0_f32);

        let Some((evaluation, contextual)) = eval_pair else {
            design::state_card(
                ui,
                design::StateKind::Empty,
                "Evaluation unavailable",
                "No numerical evaluation is available for the selected basis.",
                |_| {},
            );
            return;
        };

        let view = self.character_input;
        let same_model = evaluation.model == character.baseline.model;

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
            .and_then(|st| st.get("summary"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());

        // 2. Unclipped 12-Axis Character Compass Card
        card(ui)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let mut show_e1_ghost = e1_available
                    && ui.data(|d| {
                        d.get_temp::<bool>(ghost_toggle_id)
                            .unwrap_or(is_what_if && e1_available)
                    });
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "12-axis compass");
                    if is_what_if {
                        theme::badge(
                            ui,
                            &format!("Synth · {what_if_known_count}/18"),
                            PURPLE,
                        );
                    }
                    if e1_available {
                        let ghost_tint = p.ink(GHOST_BRONZE);
                        let chip_fill = if show_e1_ghost {
                            ghost_tint.gamma_multiply(if dark { 0.18_f32 } else { 0.13_f32 })
                        } else {
                            p.field
                        };
                        let chip_text_col = if show_e1_ghost {
                            p.ink_on(GHOST_BRONZE, chip_fill)
                        } else {
                            p.ink_on(p.muted, chip_fill)
                        };
                        let chip = egui::Button::new(
                            RichText::new("┄ E1 ghost")
                                .size(11.0_f32)
                                .strong()
                                .color(chip_text_col),
                        )
                        .small()
                        .fill(chip_fill)
                        .stroke(Stroke::new(
                            if show_e1_ghost { 1.0_f32 } else { 0.85_f32 },
                            if show_e1_ghost {
                                ghost_tint.gamma_multiply(0.65_f32)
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
                            ui.data_mut(|d| d.insert_temp(ghost_toggle_id, show_e1_ghost));
                        }
                    }
                });
                let e1_resolved = if show_e1_ghost {
                    resolve_hero_e1_eval(
                        ui,
                        e1_cache_id,
                        character,
                        contract,
                        evaluation,
                        *contextual,
                    )
                } else {
                    None
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    ui.label(
                        RichText::new(if is_what_if {
                            if *contextual {
                                "● What-If live"
                            } else {
                                "● Baseline preview"
                            }
                        } else if *contextual {
                            "● Live contextual"
                        } else {
                            "● Active baseline"
                        })
                        .size(10.5_f32)
                        .color(hue_ink),
                    );
                    if *contextual {
                        ui.label(RichText::new("○ Baseline").size(10.5_f32).color(p.muted));
                    }
                    if let Some((_, same_app)) = &e1_resolved {
                        ui.label(
                            RichText::new(if *same_app { "┄ E1 (same)" } else { "┄ E1 (base)" })
                                .size(10.5_f32)
                                .color(p.ink(GHOST_BRONZE)),
                        );
                    }
                });
                ui.add_space(4.0_f32);
                paint_hero_compass(
                    ui,
                    contract,
                    evaluation,
                    &character.baseline,
                    *contextual,
                    e1_resolved.as_ref().map(|(ev, same)| (ev, *same)),
                    state_summary,
                    hue,
                    p,
                );
                if let Some(state) = character_state {
                    show_poles_strip(ui, state, contract, hue, p);
                }
            });

        ui.add_space(7.0_f32);

        // 3. Recorded / Live-What-If VAD 3-Dial Tri-Meter (real finite data ONLY!)
        show_mind_stage_vad_meter(
            ui,
            evaluation,
            character_state,
            contract,
            is_what_if,
            p,
        );

        // 4. Compact Freshness Footer
        if !is_what_if {
            let freshness_age = if view == InputView::Baseline {
                None
            } else {
                character_state
                    .and_then(|st| st.get("appraisal_age_decisions"))
                    .and_then(Value::as_u64)
                    .or(provenance_age)
            };
            if freshness_age.is_some() || view == InputView::Baseline || view == InputView::Recorded {
                ui.add_space(6.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if let Some(age) = freshness_age {
                        freshness_pill(ui, age);
                    }
                    let note = if view == InputView::Recorded {
                        if same_model {
                            "Saved numerical evaluation"
                        } else {
                            "Saved evaluation (earlier model)"
                        }
                    } else if view == InputView::Baseline {
                        "All appraisal inputs unknown"
                    } else {
                        "Next decision input"
                    };
                    ui.label(RichText::new(note).size(11.0_f32).color(p.muted));
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn character_right_lens(
        &mut self,
        ui: &mut Ui,
        person: &Value,
        character: &data::Character,
        contract: &FeatureContract,
        epoch: u64,
        revision_count: usize,
        dev_questions: usize,
        development_count: usize,
        comparison_count: usize,
        base_eval_pair: Option<&(Evaluation, bool)>,
        character_state: Option<&Value>,
        latest_stance: Option<&LatestStance>,
        recent_activation_indices: &[usize],
        synth_id: egui::Id,
        avail_h: f32,
    ) {
        match self.character_tab {
            0 => self.character_stance_lens(
                ui,
                person,
                character,
                contract,
                base_eval_pair,
                character_state,
                latest_stance,
                avail_h,
            ),
            3 | 4 | 7 | 10 => self.character_evolution_lens(
                ui,
                character,
                epoch,
                revision_count,
                dev_questions,
                development_count,
                comparison_count,
                recent_activation_indices,
                avail_h,
            ),
            5 => self.character_what_if_lens(ui, character, contract, synth_id, avail_h),
            6 | 8 => self.character_life_bonds_lens(ui),
            _ => self.character_stance_lens(
                ui,
                person,
                character,
                contract,
                base_eval_pair,
                character_state,
                latest_stance,
                avail_h,
            ),
        }
    }

    /// Lens 1: `Stance & Voice` — Causal Voice Ribbon + inline auto-selected decision path
    /// decomposition + live situational & recent shifts + tensions + compact 2-col inclinations.
    #[allow(clippy::too_many_arguments)]
    fn character_stance_lens(
        &mut self,
        ui: &mut Ui,
        person: &Value,
        character: &data::Character,
        contract: &FeatureContract,
        base_eval_pair: Option<&(Evaluation, bool)>,
        character_state: Option<&Value>,
        latest_stance: Option<&LatestStance>,
        avail_h: f32,
    ) {
        egui::ScrollArea::vertical()
            .id_salt(("mind-lens-stance", &self.persona, &self.work))
            .max_height((avail_h - 4.0_f32).max(200.0_f32))
            .show(ui, |ui| {
                let Some((evaluation, contextual)) = base_eval_pair else {
                    let detail = if self.character_input == InputView::Recorded {
                        "A recorded evaluation is unavailable for this persona in this activity."
                    } else {
                        "The next numerical input is unavailable for this activity."
                    };
                    let mut switch_baseline = false;
                    design::state_card(
                        ui,
                        design::StateKind::Empty,
                        "Evaluation unavailable",
                        detail,
                        |ui| {
                            if self.character_input != InputView::Baseline
                                && ui.small_button("View Baseline").clicked()
                            {
                                switch_baseline = true;
                            }
                        },
                    );
                    if switch_baseline {
                        self.character_input = InputView::Baseline;
                        let manual_id = egui::Id::new((
                            "character-input-manual",
                            &self.root,
                            &self.persona,
                            &self.work,
                        ));
                        ui.data_mut(|d| d.insert_temp(manual_id, InputView::Baseline));
                    }
                    return;
                };
                let contextual = *contextual;
                let p = theme::palette(ui);
                let hue = self.color(&self.persona);
                let same_model = evaluation.model == character.baseline.model;

                let recent_shifts: Vec<ShiftEntry> = character_state
                    .map(|st| parse_shifts(st, "recent_shifts", "previous", "reversed_from_previous"))
                    .unwrap_or_default();
                let situational_shifts: Vec<ShiftEntry> = if let Some(st) = character_state {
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
                            (delta.abs() >= 0.01_f64).then(|| ShiftEntry {
                                axis: axis.id.clone(),
                                from: base,
                                current: cur,
                                delta,
                                reversed: (base * cur) < 0.0_f64,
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

                // Rank active inclination axes first so the top Causal Strip and inline Pathway focus stay synchronized
                let mut ranked_axes: Vec<(&str, f64)> = contract
                    .outputs
                    .iter()
                    .filter_map(|ax| {
                        let v = evaluation.outputs.get(&ax.id)?.value;
                        v.is_finite().then_some((ax.id.as_str(), v))
                    })
                    .collect();
                ranked_axes.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
                let focus_id = egui::Id::new((
                    "stance-inline-path-axis",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));

                // 0. Compact Painted `Trait → Hidden → Stance → Action` Causal Chain Ribbon (~32px)
                let mut causal_action = paint_stance_causal_strip(
                    ui,
                    evaluation,
                    &ranked_axes,
                    character.model.hidden_units,
                    latest_stance,
                    contextual,
                    contract,
                    hue,
                    p,
                );
                if let Some(CausalStripAction::FocusAxis(ax_id)) = &causal_action {
                    ui.data_mut(|d| d.insert_temp(focus_id, ax_id.clone()));
                    causal_action = None;
                }
                ui.add_space(5.0_f32);

                // 1. Causal Voice Ribbon (Latest behavioral stance pull-quote)
                let contextual_sync_view = if !contextual {
                    if self
                        .evaluation(InputView::Recorded)
                        .is_some_and(|(_, is_ctx)| is_ctx)
                    {
                        Some(InputView::Recorded)
                    } else if self
                        .evaluation(InputView::Next)
                        .is_some_and(|(_, is_ctx)| is_ctx)
                    {
                        Some(InputView::Next)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let mut stance_action = None;
                if let Some(latest) = latest_stance {
                    stance_action = show_latest_stance_card(
                        ui,
                        latest,
                        contextual,
                        contextual_sync_view,
                        contract,
                        hue,
                        p,
                    );
                    ui.add_space(5.0_f32);
                }

                // 2. Inline Auto-Selected Pathway Decomposition (via character_paths.rs!)
                // Sync cleanly with any axis pinned in `Synaptic Cathedral`.
                let cathedral_pin_id = egui::Id::new((
                    "synaptic-cathedral-pin",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));
                let cathedral_pinned_axis: Option<&str> = ui
                    .data(|d| d.get_temp::<Option<NetworkNode>>(cathedral_pin_id).flatten())
                    .and_then(|node| match node {
                        NetworkNode::Output(idx) => contract.outputs.get(idx).map(|o| o.id.as_str()),
                        _ => None,
                    });
                let default_axis = ranked_axes.first().map(|(id, _)| (*id).to_owned());
                let mut selected_axis = ui
                    .data(|d| d.get_temp::<String>(focus_id))
                    .filter(|id| contract.outputs.iter().any(|o| o.id == *id))
                    .or_else(|| cathedral_pinned_axis.map(str::to_owned))
                    .or(default_axis);

                if same_model {
                    if let Some(active_axis) = selected_axis.clone() {
                        let mut chip_axes: Vec<(&str, f64)> =
                            ranked_axes.iter().copied().take(6).collect();
                        if !chip_axes.iter().any(|(id, _)| *id == active_axis.as_str()) {
                            if let Some(&(ax_id, val)) =
                                ranked_axes.iter().find(|(id, _)| *id == active_axis.as_str())
                            {
                                if chip_axes.len() >= 6 {
                                    chip_axes.pop();
                                }
                                chip_axes.insert(0, (ax_id, val));
                            }
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 3.0_f32);
                            ui.label(
                                RichText::new("Pathway focus:")
                                    .size(11.0_f32)
                                    .color(p.muted),
                            );
                            for &(ax_id, val) in &chip_axes {
                                let sel = active_axis == ax_id;
                                let from_cathedral = cathedral_pinned_axis == Some(ax_id);
                                let ax_col = if val >= 0.0_f64 {
                                    p.ink(TEAL)
                                } else {
                                    p.ink(theme::ACCENT)
                                };
                                let label = if from_cathedral {
                                    format!("● {} {val:+.2}", widgets::short_axis_label(ax_id))
                                } else {
                                    format!("{} {val:+.2}", widgets::short_axis_label(ax_id))
                                };
                                let mut resp = ui.selectable_label(
                                    sel,
                                    RichText::new(label)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(if sel { p.text } else { ax_col }),
                                );
                                if from_cathedral {
                                    resp = resp.on_hover_text(
                                        "Carried from pinned Synaptic Cathedral focus · click another axis to switch",
                                    );
                                }
                                if resp.clicked() {
                                    selected_axis = Some(ax_id.to_owned());
                                    ui.data_mut(|d| {
                                        d.insert_temp(focus_id, ax_id.to_owned());
                                        if cathedral_pinned_axis.is_some() {
                                            if let Some(out_idx) =
                                                contract.outputs.iter().position(|o| o.id == ax_id)
                                            {
                                                d.insert_temp(
                                                    cathedral_pin_id,
                                                    Some(NetworkNode::Output(out_idx)),
                                                );
                                            }
                                        }
                                    });
                                }
                            }
                        });
                        ui.add_space(3.0_f32);
                        if let Some(axis_now) = selected_axis.as_deref() {
                            character_paths::inline_axis_decomposition(
                                ui,
                                &character.model,
                                contract,
                                &evaluation.appraisal,
                                axis_now,
                                hue,
                            );
                        }
                        ui.add_space(7.0_f32);
                    }
                }

                // 3. Shifts & Profile Tensions
                if show_shifts_card(
                    ui,
                    "Live situational shifts",
                    "Baseline → Current",
                    &situational_shifts,
                    "↔ Reversed from baseline",
                    "Sign flipped relative to the unknown-input baseline (reversed_from_baseline)",
                    contract,
                    p,
                ) {
                    ui.add_space(10.0_f32);
                }
                if show_shifts_card(
                    ui,
                    "Recent shifts",
                    "Prior eval → Current",
                    &recent_shifts,
                    "↔ Reversed",
                    "Sign flipped compared to the prior evaluation (reversed_from_previous)",
                    contract,
                    p,
                ) {
                    ui.add_space(10.0_f32);
                }
                if let Some(state) = character_state {
                    if show_profile_tensions_card(ui, state, contract, hue, p) {
                        ui.add_space(10.0_f32);
                    }
                }

                // 4. Compact 2-Column 12-Axis Forward Inclinations
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section(ui, "Forward inclinations", "−1 … +1");
                    self.output_bars_grid(ui, evaluation, contract);
                });
                ui.add_space(10.0_f32);

                // 5. Authored Intent & Starting Profile + Collapsible 18 Appraisal Inputs
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    section(ui, "Authored intent", "Active model");
                    ui.add(egui::Label::new(&character.model.intent).wrap());
                    ui.add_space(8.0_f32);
                    ui.collapsing("Starting profile & attribution", |ui| {
                        ui.small(format!("From {}", s(person, "seed_author")));
                        ui.label(s(person, "seed"));
                    });
                    ui.add_space(4.0_f32);
                    let mut known_axes = Vec::new();
                    let mut unknown_axes = Vec::new();
                    for axis in &contract.inputs {
                        let feature = evaluation.appraisal.features.get(&axis.id);
                        if feature.and_then(|f| f.value).is_some_and(f64::is_finite) {
                            known_axes.push((axis, feature));
                        } else {
                            unknown_axes.push((axis, feature));
                        }
                    }
                    ui.collapsing(
                        format!(
                            "Appraisal inputs ({}/{} known)",
                            known_axes.len(),
                            contract.inputs.len()
                        ),
                        |ui| {
                            if known_axes.is_empty() {
                                ui.weak("All appraisal inputs are unknown on this view.");
                            } else {
                                for (axis, feature) in &known_axes {
                                    let value = feature
                                        .and_then(|f| f.value)
                                        .filter(|v| v.is_finite())
                                        .map_or_else(|| "unknown".into(), |v| format!("{v:+.3}"));
                                    ui.collapsing(format!("{}   {value}", title(&axis.id)), |ui| {
                                        ui.weak(&axis.meaning);
                                        if let Some(feature) = feature {
                                            if !feature.interpretation.trim().is_empty() {
                                                ui.add(
                                                    egui::Label::new(&feature.interpretation)
                                                        .wrap(),
                                                );
                                            }
                                            for reference in &feature.evidence {
                                                if ui
                                                    .small_button(excerpt(reference, 55))
                                                    .on_hover_text(reference)
                                                    .clicked()
                                                {
                                                    self.open_resource(ui.ctx(), reference.clone());
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                            if !unknown_axes.is_empty() {
                                ui.add_space(4.0_f32);
                                let unk_label = format!(
                                    "{} unknown {}",
                                    unknown_axes.len(),
                                    if unknown_axes.len() == 1 {
                                        "input"
                                    } else {
                                        "inputs"
                                    }
                                );
                                ui.collapsing(unk_label, |ui| {
                                    for (axis, feature) in &unknown_axes {
                                        ui.collapsing(
                                            format!("{}   unknown", title(&axis.id)),
                                            |ui| {
                                                ui.weak(&axis.meaning);
                                                if let Some(feature) = feature {
                                                    if !feature.interpretation.trim().is_empty() {
                                                        ui.add(
                                                            egui::Label::new(
                                                                &feature.interpretation,
                                                            )
                                                            .wrap(),
                                                        );
                                                    }
                                                    for reference in &feature.evidence {
                                                        if ui
                                                            .small_button(excerpt(reference, 55))
                                                            .on_hover_text(reference)
                                                            .clicked()
                                                        {
                                                            self.open_resource(
                                                                ui.ctx(),
                                                                reference.clone(),
                                                            );
                                                        }
                                                    }
                                                }
                                            },
                                        );
                                    }
                                });
                            }
                        },
                    );
                });

                if let (Some(action), Some(latest)) = (stance_action, latest_stance) {
                    match action {
                        StanceAction::TracePaths => {
                            self.character_paths
                                .open(ui.ctx(), &self.root, &latest.decision);
                        }
                        StanceAction::InspectDecision => {
                            self.open_resource(ui.ctx(), latest.response_ref.clone());
                        }
                        StanceAction::SyncCompass(target_view) => {
                            self.character_input = target_view;
                            let manual_id = egui::Id::new((
                                "character-input-manual",
                                &self.root,
                                &self.persona,
                                &self.work,
                            ));
                            ui.data_mut(|d| d.insert_temp(manual_id, target_view));
                            ui.ctx().request_repaint();
                        }
                    }
                }
                if let Some(action) = causal_action {
                    match action {
                        CausalStripAction::JumpCathedral => {
                            self.character_tab = 1;
                        }
                        CausalStripAction::TraceDecision => {
                            if let Some(latest) = latest_stance {
                                self.character_paths
                                    .open(ui.ctx(), &self.root, &latest.decision);
                            }
                        }
                        CausalStripAction::InspectDecision(r) => {
                            if !r.is_empty() {
                                self.open_resource(ui.ctx(), r);
                            }
                        }
                        CausalStripAction::FocusAxis(_) => {}
                    }
                }
                ui.add_space(14.0_f32);
            });
    }

    /// Lens 2: Full-Stage `Synaptic Cathedral` (Live Graph | Split Graph + Weights | Parameter Matrix)
    fn character_cathedral_lens(
        &mut self,
        ui: &mut Ui,
        person: &Value,
        character: &data::Character,
        epoch: u64,
        latest_char_use_decision: Option<&Value>,
    ) {
        let p = theme::palette(ui);
        let hue = self.color(&self.persona);
        let work_filter_owned = (!self.work.is_empty()).then(|| self.work.clone());
        let person_label = s(person, "label");
        let display_name = if person_label.is_empty() {
            self.label(&self.persona).to_owned()
        } else {
            person_label.to_owned()
        };

        let eval_pair = self.evaluation(self.character_input);
        let (cathedral_basis_label, cathedral_basis_tone) = match (&eval_pair, self.character_input)
        {
            (Some((_, false)), _) => ("Baseline", theme::ACCENT),
            (Some((_, true)), InputView::Recorded) => ("Contextual (Recorded)", TEAL),
            (Some((_, true)), InputView::Next) => ("Contextual (Next)", TEAL),
            (Some((_, true)), InputView::Baseline) => ("Baseline", theme::ACCENT),
            (None, InputView::Recorded) => ("Recorded unavailable", p.muted),
            (None, InputView::Next) => ("Next unavailable", p.muted),
            (None, InputView::Baseline) => ("Baseline", theme::ACCENT),
        };

        // Single-row Cathedral header with right-aligned compact mode toggle chips (zero 3rd tab bar!)
        let toggle_chip = |ui: &mut Ui, label: &str, active: bool| -> bool {
            let fill = if active { p.wash(hue) } else { p.field };
            let ink = if active { p.ink_on(hue, fill) } else { p.muted };
            let border = if active { p.border_for(hue) } else { p.hairline };
            let rt = if active {
                RichText::new(label).size(11.5_f32).strong().color(ink)
            } else {
                RichText::new(label).size(11.5_f32).color(ink)
            };
            ui.add(
                egui::Button::new(rt)
                    .fill(fill)
                    .stroke(Stroke::new(1.0_f32, border))
                    .corner_radius(5)
                    .small(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0_f32;
            let (av_rect, _) =
                ui.allocate_exact_size(egui::vec2(22.0_f32, 22.0_f32), egui::Sense::hover());
            self.paint_persona_sigil(ui, av_rect, &self.persona, work_filter_owned.as_deref());
            ui.label(
                RichText::new(&display_name)
                    .size(14.0_f32)
                    .strong()
                    .color(p.ink(hue)),
            );
            if epoch > 0 {
                theme::badge(ui, &format!("Epoch {epoch}"), hue);
            }
            design::pill_tag(ui, cathedral_basis_label, cathedral_basis_tone, false, true);
            let contract = fast_contract();
            ui.label(
                RichText::new(format!(
                    "{} → {} ReLU → {} · {} coeff",
                    contract.inputs.len(),
                    character.model.hidden_units,
                    contract.outputs.len(),
                    character.model.parameters.len(),
                ))
                .monospace()
                .size(11.0_f32)
                .color(p.muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                if let Some(decision) = latest_char_use_decision {
                    if theme::ghost_btn(ui, "Trace decision…")
                        .on_hover_text(
                            "Open the 2-pane Decision Paths modal for the latest accepted choice",
                        )
                        .clicked()
                    {
                        self.character_paths.open(ui.ctx(), &self.root, decision);
                    }
                }
                if toggle_chip(ui, "Matrix", self.character_tab == 2) {
                    self.character_tab = 2;
                }
                if toggle_chip(ui, "Split", self.character_tab == 9) {
                    self.character_tab = 9;
                }
                if toggle_chip(ui, "Graph", self.character_tab == 1) {
                    self.character_tab = 1;
                }
            });
        });
        ui.add_space(6.0_f32);

        if self.character_tab == 2 {
            self.parameter_table(ui, character);
            return;
        }

        let Some((evaluation, _)) = eval_pair else {
            let mut switch_baseline = false;
            design::state_card(
                ui,
                design::StateKind::Empty,
                "Numerical input unavailable",
                "The selected numerical input is unavailable for this activity.",
                |ui| {
                    if self.character_input != InputView::Baseline
                        && ui.small_button("View Baseline").clicked()
                    {
                        switch_baseline = true;
                    }
                },
            );
            if switch_baseline {
                self.character_input = InputView::Baseline;
                let manual_id = egui::Id::new((
                    "character-input-manual",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));
                ui.data_mut(|d| d.insert_temp(manual_id, InputView::Baseline));
            }
            return;
        };
        if evaluation.model != character.baseline.model {
            if ui
                .link("Open the earlier model used by this appraisal")
                .clicked()
            {
                self.open_resource(ui.ctx(), format!("object:{}", evaluation.model));
            }
            return;
        }

        if self.character_tab == 9 && ui.available_width() >= 960.0_f32 {
            let avail_w = ui.available_width();
            let avail_h = ui.available_height().max(420.0_f32);
            let left_w = (avail_w * 0.61_f32).max(580.0_f32);
            let right_w = (avail_w - left_w - 14.0_f32).max(320.0_f32);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0_f32;
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(left_w);
                        egui::ScrollArea::both()
                            .id_salt("character-network-split")
                            .max_height(avail_h)
                            .show(ui, |ui| self.network(ui, character, &evaluation));
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(right_w);
                        self.parameter_table_compact(ui, character);
                    },
                );
            });
        } else {
            if self.character_tab == 9 {
                let mut open_matrix = false;
                egui::Frame::new()
                    .fill(p.field)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(
                                    "Side-by-side weights require ≥ 960 px width; showing Live Graph.",
                                )
                                .size(12.0_f32)
                                .color(p.muted),
                            );
                            if ui.small_button("Open Parameter Matrix →").clicked() {
                                open_matrix = true;
                            }
                        });
                    });
                if open_matrix {
                    self.character_tab = 2;
                    return;
                }
                ui.add_space(6.0_f32);
            }
            egui::ScrollArea::both()
                .id_salt("character-network")
                .show(ui, |ui| self.network(ui, character, &evaluation));
        }
    }

    /// Lens 3: `Evolution & Maturation` — Unified causal arc (Origin Seed -> Investigation
    /// Questions -> Matched Behavioral Comparisons -> Adopted Epoch) + Revisions & Development.
    #[allow(clippy::too_many_arguments)]
    fn character_evolution_lens(
        &mut self,
        ui: &mut Ui,
        character: &data::Character,
        epoch: u64,
        revision_count: usize,
        dev_questions: usize,
        development_count: usize,
        comparison_count: usize,
        recent_activation_indices: &[usize],
        avail_h: f32,
    ) {
        let p = theme::palette(ui);
        let hue = self.color(&self.persona);

        let _ = dev_questions;
        if let Some(target) = paint_causal_evolution_arc(
            ui,
            epoch,
            development_count,
            comparison_count,
            revision_count,
            self.character_tab,
            hue,
            p,
        ) {
            self.character_tab = target;
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
        ui.add_space(6.0_f32);

        match self.character_tab {
            7 => self.comparisons(ui),
            3 => self.character_revisions(ui, character),
            4 => self.character_development(ui),
            _ => {
                // Unified Causal Overview
                let mut open_ref: Option<String> = None;
                let mut jump_tab: Option<usize> = None;
                let mut open_gen_ref: Option<String> = None;
                egui::ScrollArea::vertical()
                    .id_salt(("mind-evolution-overview", &self.persona))
                    .max_height((avail_h - 102.0_f32).max(200.0_f32))
                    .show(ui, |ui| {
                        // 1. Active Development Question Highlight
                        let questions: Vec<Value> = self
                            .records("development")
                            .iter()
                            .filter(|q| q["body"]["owner"] == self.persona)
                            .cloned()
                            .collect();
                        if let Some(q) = questions.first() {
                            let body = &q["body"];
                            let detail = &body["interpretation"];
                            let q_text = s(detail, "question");
                            let disp = detail["disposition"].as_str().unwrap_or("investigating");
                            let disp_hue = disposition_color(disp, p);
                            let q_id = s(&q["reference"], "id");
                            let q_ref = format!("development:{q_id}@{}", q["reference"]["revision"]);
                            card(ui)
                                .inner_margin(egui::Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                                        eyebrow(ui, "Active investigation question");
                                        theme::badge(ui, &title(disp), disp_hue);
                                        if questions.len() > 1 {
                                            ui.small(format!("+{} more", questions.len() - 1));
                                        }
                                        if ui.small_button("Question history…").clicked() {
                                            self.question_history.open(
                                                ui.ctx(),
                                                &self.root,
                                                q_ref,
                                                q_text.to_owned(),
                                            );
                                        }
                                        if ui.small_button("All choices →").clicked() {
                                            jump_tab = Some(4);
                                        }
                                    });
                                    ui.add_space(3.0_f32);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(q_text).strong().size(13.0_f32),
                                        )
                                        .wrap(),
                                    );
                                });
                            ui.add_space(6.0_f32);
                        }

                        // 2. Featured Matched Behavioral Comparison (Comparison Compass + Reversal Beams!)
                        ui.horizontal(|ui| {
                            eyebrow(ui, "Latest matched behavioral proof");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if comparison_count > 1
                                        && ui
                                            .link(format!("All {comparison_count} comparisons →"))
                                            .clicked()
                                    {
                                        jump_tab = Some(7);
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0_f32);
                        self.comparisons_featured(ui, 1);
                        ui.add_space(8.0_f32);

                        // 3. Epoch Activation Trail Summary
                        if !recent_activation_indices.is_empty() {
                            ui.horizontal(|ui| {
                                eyebrow(ui, "Epoch activation trail");
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.link("Full revision history →").clicked() {
                                            jump_tab = Some(3);
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0_f32);
                            for &ev_idx in recent_activation_indices {
                                let Some(ev) = self.events.get(ev_idx) else {
                                    continue;
                                };
                                let b = &ev["body"];
                                let reference = format!("experience:event-{}@1", ev["event"]);
                                let kind_lbl = if b["choice"]["kind"] == "rollback" {
                                    "Rollback"
                                } else if b["epoch"] == 1 {
                                    "Initial activation"
                                } else {
                                    "Adopted activation"
                                };
                                card(ui)
                                    .inner_margin(egui::Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            theme::badge(
                                                ui,
                                                &format!("Epoch {}", b["epoch"]),
                                                if kind_lbl == "Rollback" { PURPLE } else { TEAL },
                                            );
                                            ui.strong(kind_lbl);
                                            ui.small(time_label(
                                                ev["created"].as_i64().unwrap_or(0),
                                            ));
                                        });
                                        if let Some(reason) = b["choice"]["reason"].as_str() {
                                            ui.add(egui::Label::new(reason).wrap());
                                        }
                                        ui.add_space(3.0_f32);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.small_button("Inspect later decisions").clicked()
                                            {
                                                open_gen_ref = Some(reference.clone());
                                            }
                                            if ui.small_button("Open event ↗").clicked() {
                                                open_ref = Some(reference);
                                            }
                                        });
                                    });
                                ui.add_space(5.0_f32);
                            }
                        }
                    });
                if let Some(reference) = open_gen_ref {
                    self.open_generation(ui.ctx(), self.persona.clone(), reference, None);
                } else if let Some(reference) = open_ref {
                    self.open_resource(ui.ctx(), reference);
                } else if let Some(tab) = jump_tab {
                    self.character_tab = tab;
                }
            }
        }
    }

    /// Lens 4: `What-If Synth` — Interactive 18-channel compact slider console live-driving
    /// the Persistent Left 12-Axis Compass & E1-vs-E2 delta readout, with zero bottom clipping.
    fn character_what_if_lens(
        &mut self,
        ui: &mut Ui,
        character: &data::Character,
        contract: &FeatureContract,
        synth_id: egui::Id,
        avail_h: f32,
    ) {
        let p = theme::palette(ui);
        let hue = self.color(&self.persona);
        let mut synth = ui
            .data(|d| d.get_temp::<WhatIfSynthState>(synth_id))
            .unwrap_or_default();
        let mut dirty = false;

        // Single-row compact Preset & Mode Ribbon (keeps "High ambiguity" selector intact!)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
            if ui
                .selectable_label(!synth.single_axis_mode, "18-Channel")
                .on_hover_text("Interactive 18-channel situational & VAD synth board")
                .clicked()
            {
                synth.single_axis_mode = false;
                dirty = true;
            }
            if ui
                .selectable_label(synth.single_axis_mode, "Single-Axis")
                .on_hover_text("Focused single-axis explorer with full feature meaning")
                .clicked()
            {
                synth.single_axis_mode = true;
                dirty = true;
            }
            design::pill_tag(ui, "Local preview · not recorded", PURPLE, false, true);
            if !synth.single_axis_mode {
                ui.separator();
                if ui
                    .small_button("High ambiguity")
                    .on_hover_text("High ambiguity + uncertainty + consequence + low reversibility")
                    .clicked()
                {
                    synth.values.clear();
                    synth.values.insert("ambiguity".into(), 0.85_f64);
                    synth.values.insert("uncertainty".into(), 0.80_f64);
                    synth.values.insert("consequence".into(), 0.90_f64);
                    synth.values.insert("reversibility".into(), -0.75_f64);
                    dirty = true;
                }
                if ui
                    .small_button("Conflict")
                    .on_hover_text("Evidence conflict + criticism + uncertainty + elevated arousal")
                    .clicked()
                {
                    synth.values.clear();
                    synth.values.insert("evidence_conflict".into(), 0.85_f64);
                    synth.values.insert("criticism".into(), 0.75_f64);
                    synth.values.insert("uncertainty".into(), 0.60_f64);
                    synth.values.insert("arousal".into(), 0.55_f64);
                    dirty = true;
                }
                if ui
                    .small_button("Peer collab")
                    .on_hover_text("Peer relevance + social opportunity + integration gap + positive valence")
                    .clicked()
                {
                    synth.values.clear();
                    synth.values.insert("peer_relevance".into(), 0.85_f64);
                    synth.values.insert("social_opportunity".into(), 0.75_f64);
                    synth.values.insert("integration_gap".into(), 0.65_f64);
                    synth.values.insert("valence".into(), 0.50_f64);
                    dirty = true;
                }
                if let Some((rec_eval, true)) = self.evaluation(InputView::Recorded) {
                    if ui
                        .small_button("Load recorded")
                        .on_hover_text("Copy the persona's latest recorded appraisal values into the synth")
                        .clicked()
                    {
                        synth.values.clear();
                        for (k, feat) in &rec_eval.appraisal.features {
                            if let Some(v) = feat.value.filter(|v| v.is_finite()) {
                                synth.values.insert(k.clone(), v);
                            }
                        }
                        dirty = true;
                    }
                }
                if ui
                    .add_enabled(!synth.values.is_empty(), egui::Button::new("Reset").small())
                    .clicked()
                {
                    synth.values.clear();
                    dirty = true;
                }
            }
        });
        ui.add_space(4.0_f32);

        if synth.single_axis_mode {
            self.explorer.sync_from(&character.model.persona, &synth.values);
            egui::ScrollArea::vertical()
                .id_salt("character-explorer")
                .max_height((avail_h - 34.0_f32).max(200.0_f32))
                .show(ui, |ui| {
                    self.explorer.show(ui, character);
                });
            if synth.values != *self.explorer.values() {
                synth.values = self.explorer.values().clone();
                dirty = true;
            }
            if dirty {
                ui.data_mut(|d| d.insert_temp(synth_id, synth));
                ui.ctx().request_repaint();
            }
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt(("mind-what-if-synth", &self.persona))
            .max_height((avail_h - 34.0_f32).max(200.0_f32))
            .show(ui, |ui| {
                // Partition 18 inputs cleanly from contract: 6 Epistemic/Risk, 9 Work/Social, 3 VAD
                let mut epistemic = Vec::new();
                let mut work_social = Vec::new();
                let mut vad_axes = Vec::new();
                for axis in &contract.inputs {
                    if matches!(axis.id.as_str(), "valence" | "arousal" | "dominance") {
                        vad_axes.push(axis);
                    } else if matches!(
                        axis.id.as_str(),
                        "uncertainty"
                            | "ambiguity"
                            | "novelty"
                            | "evidence_conflict"
                            | "consequence"
                            | "reversibility"
                    ) {
                        epistemic.push(axis);
                    } else {
                        work_social.push(axis);
                    }
                }

                let render_rack = |ui: &mut Ui,
                                   rack_title: &str,
                                   rack_accent: Color32,
                                   axes: &[&ai_personas::persona_model::Axis],
                                   values: &mut BTreeMap<String, f64>,
                                   changed_flag: &mut bool| {
                    card(ui)
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            let active_cnt = axes
                                .iter()
                                .filter(|a| values.contains_key(&a.id))
                                .count();
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(rack_title.to_uppercase())
                                        .monospace()
                                        .size(10.0_f32)
                                        .strong()
                                        .color(p.ink(rack_accent)),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!("{active_cnt}/{}", axes.len()))
                                                .monospace()
                                                .size(10.0_f32)
                                                .color(p.muted),
                                        );
                                    },
                                );
                            });
                            ui.add_space(4.0_f32);
                            for axis in axes {
                                let mut opt_val: Option<f32> = values
                                    .get(&axis.id)
                                    .copied()
                                    .filter(|v| v.is_finite())
                                    .map(|v| v as f32);
                                let fader_tone = match opt_val {
                                    Some(v)
                                        if matches!(
                                            axis.id.as_str(),
                                            "valence" | "arousal" | "dominance"
                                        ) =>
                                    {
                                        vad_semantic_hue(&axis.id, f64::from(v))
                                    }
                                    Some(v) if v < 0.0_f32 => theme::ACCENT,
                                    _ => rack_accent,
                                };
                                let axis_title = title(&axis.id);
                                if design::bipolar_fader(
                                    ui,
                                    ("what-if-fader", &axis.id),
                                    &mut opt_val,
                                    &axis_title,
                                    fader_tone,
                                ) {
                                    match opt_val {
                                        Some(v) => {
                                            values.insert(axis.id.clone(), f64::from(v));
                                        }
                                        None => {
                                            values.remove(&axis.id);
                                        }
                                    }
                                    *changed_flag = true;
                                }
                                ui.add_space(2.0_f32);
                            }
                        });
                };

                // Two-column balanced rack layout when wide enough (>= 720px) for full fader tracks:
                // Left column: Epistemic & Risk (6) + Affective VAD (3) = 9 rows
                // Right column: Work & Social (9) = 9 rows!
                if ui.available_width() >= 720.0_f32 {
                    ui.columns(2, |cols| {
                        render_rack(
                            &mut cols[0],
                            "Epistemic & Risk",
                            TEAL,
                            &epistemic,
                            &mut synth.values,
                            &mut dirty,
                        );
                        cols[0].add_space(6.0_f32);
                        render_rack(
                            &mut cols[0],
                            "Affective (VAD)",
                            VAD_WARM_ROSE,
                            &vad_axes,
                            &mut synth.values,
                            &mut dirty,
                        );
                        render_rack(
                            &mut cols[1],
                            "Work & Social",
                            PURPLE,
                            &work_social,
                            &mut synth.values,
                            &mut dirty,
                        );
                    });
                } else {
                    render_rack(
                        ui,
                        "Epistemic & Risk",
                        TEAL,
                        &epistemic,
                        &mut synth.values,
                        &mut dirty,
                    );
                    ui.add_space(6.0_f32);
                    render_rack(
                        ui,
                        "Work & Social",
                        PURPLE,
                        &work_social,
                        &mut synth.values,
                        &mut dirty,
                    );
                    ui.add_space(6.0_f32);
                    render_rack(
                        ui,
                        "Affective (VAD)",
                        VAD_WARM_ROSE,
                        &vad_axes,
                        &mut synth.values,
                        &mut dirty,
                    );
                }

                ui.add_space(6.0_f32);

                // Live 12-Axis Forward Response (memoized when synth values & model are unchanged!)
                let what_if_cache_id =
                    egui::Id::new(("what-if-eval-cache", &self.root, &self.persona));
                let cached_eval = resolve_what_if_eval(
                    ui,
                    what_if_cache_id,
                    character,
                    contract,
                    &synth.values,
                );
                let current = match &cached_eval.current {
                    Ok(v) => v,
                    Err(e) => {
                        ui.colored_label(p.ink(theme::ACCENT), e);
                        return;
                    }
                };
                let comparison_eval = &cached_eval.comparison;
                let (cmp_short, cmp_full) = (cached_eval.cmp_short, cached_eval.cmp_full);
                struct WhatIfShift<'a> {
                    axis: &'a ai_personas::persona_model::Axis,
                    old: f64,
                    val: f64,
                    delta: f64,
                    reversed: bool,
                }
                let mut all_shifts: Vec<WhatIfShift<'_>> = contract
                    .outputs
                    .iter()
                    .filter_map(|ax| {
                        let val = current.outputs.get(&ax.id)?.value;
                        let old = comparison_eval.outputs.get(&ax.id)?.value;
                        if !val.is_finite() || !old.is_finite() {
                            return None;
                        }
                        let delta = val - old;
                        let reversed = val * old < 0.0_f64 && delta.abs() > 1e-4_f64;
                        (delta.abs() >= 0.01_f64 || reversed).then_some(WhatIfShift {
                            axis: ax,
                            old,
                            val,
                            delta,
                            reversed,
                        })
                    })
                    .collect();
                let reversals = all_shifts.iter().filter(|sh| sh.reversed).count();
                all_shifts.sort_by(|a, b| {
                    b.reversed
                        .cmp(&a.reversed)
                        .then_with(|| b.delta.abs().total_cmp(&a.delta.abs()))
                        .then_with(|| a.axis.id.cmp(&b.axis.id))
                });
                all_shifts.truncate(3);

                card(ui)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0_f32;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                            eyebrow(ui, "Forward inclination response");
                            ui.label(
                                RichText::new("● Active")
                                    .size(10.8_f32)
                                    .color(p.ink(hue)),
                            )
                            .on_hover_text("Active model evaluated on the live fader channels");
                            ui.label(
                                RichText::new(cmp_short)
                                    .size(10.8_f32)
                                    .color(p.ink(PURPLE)),
                            )
                            .on_hover_text(cmp_full);
                            if reversals > 0 {
                                let rev_tip = format!(
                                    "{} across zero between active and comparison",
                                    counted(
                                        reversals as u64,
                                        "polarity reversal",
                                        "polarity reversals"
                                    )
                                );
                                tip_badge(
                                    ui,
                                    &format!("↔ {reversals} rev"),
                                    theme::ACCENT,
                                    Some(&rev_tip),
                                );
                            }
                            if all_shifts.is_empty() {
                                ui.label(
                                    RichText::new("Move faders to preview top-3 shifts")
                                        .size(10.2_f32)
                                        .color(p.muted),
                                );
                            } else {
                                ui.label(
                                    RichText::new("TOP SHIFTS")
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(p.muted),
                                );
                                for (idx, sh) in all_shifts.iter().enumerate() {
                                    let rank = idx + 1;
                                    let col = if sh.reversed {
                                        theme::ACCENT
                                    } else if sh.delta >= 0.0_f64 {
                                        TEAL
                                    } else {
                                        p.amber
                                    };
                                    let pill = if sh.reversed {
                                        format!(
                                            "#{rank} ↔ {} {:+.2}",
                                            widgets::short_axis_label(&sh.axis.id),
                                            sh.delta
                                        )
                                    } else {
                                        format!(
                                            "#{rank} {} {:+.2}",
                                            widgets::short_axis_label(&sh.axis.id),
                                            sh.delta
                                        )
                                    };
                                    let tip = format!(
                                        "Top behavioral shift #{rank} · {}\n{}\nComparison: {:+.4} → Active: {:+.4} (Δ {:+.4}){}",
                                        title(&sh.axis.id),
                                        sh.axis.meaning,
                                        sh.old,
                                        sh.val,
                                        sh.delta,
                                        if sh.reversed {
                                            "\n↔ Polarity reversal across zero"
                                        } else {
                                            ""
                                        }
                                    );
                                    tip_badge(ui, &pill, col, Some(&tip));
                                }
                            }
                        });
                        ui.add_space(4.0_f32);

                        let paint_row =
                            |ui: &mut Ui, axis: &ai_personas::persona_model::Axis| {
                                let val = current
                                    .outputs
                                    .get(&axis.id)
                                    .map(|o| o.value)
                                    .unwrap_or(0.0_f64);
                                let old = comparison_eval
                                    .outputs
                                    .get(&axis.id)
                                    .map(|o| o.value)
                                    .unwrap_or(0.0_f64);
                                let delta = val - old;
                                let reversed = val * old < 0.0_f64 && delta.abs() > 1e-4_f64;
                                let active_col = p.ink(if val >= 0.0_f64 { hue } else { theme::ACCENT });
                                let cmp_col = p.ink(PURPLE);

                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    ui.add_sized(
                                        [88.0_f32, 18.0_f32],
                                        egui::Label::new(
                                            RichText::new(title(&axis.id))
                                                .size(11.5_f32)
                                                .strong()
                                                .color(if reversed {
                                                    p.ink(theme::ACCENT)
                                                } else {
                                                    p.text
                                                }),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&axis.meaning);
                                    let bar_w = (ui.available_width() - 96.0_f32).max(60.0_f32);
                                    let (rect, resp) = ui.allocate_exact_size(
                                        egui::vec2(bar_w, 16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let y = rect.center().y;
                                    let x = |v: f64| {
                                        egui::lerp(
                                            (rect.left() + 4.0_f32)..=(rect.right() - 4.0_f32),
                                            0.5_f32 + (v.clamp(-1.0_f64, 1.0_f64) as f32) * 0.5_f32,
                                        )
                                    };
                                    let painter = ui.painter();
                                    painter.line_segment(
                                        [egui::pos2(x(-1.0_f64), y), egui::pos2(x(1.0_f64), y)],
                                        Stroke::new(1.0_f32, p.border),
                                    );
                                    painter.line_segment(
                                        [
                                            egui::pos2(x(0.0_f64), y - 4.0_f32),
                                            egui::pos2(x(0.0_f64), y + 4.0_f32),
                                        ],
                                        Stroke::new(1.0_f32, p.muted),
                                    );
                                    painter.line_segment(
                                        [egui::pos2(x(old), y), egui::pos2(x(val), y)],
                                        Stroke::new(
                                            2.0_f32,
                                            if reversed {
                                                p.ink(theme::ACCENT)
                                            } else {
                                                active_col
                                            },
                                        ),
                                    );
                                    painter.circle_stroke(
                                        egui::pos2(x(old), y),
                                        4.2_f32,
                                        Stroke::new(1.4_f32, cmp_col),
                                    );
                                    painter.circle_filled(egui::pos2(x(val), y), 3.0_f32, active_col);
                                    resp.on_hover_text(format!(
                                        "{}\nActive: {val:+.4}\nComparison: {old:+.4} (Δ {delta:+.4}){}",
                                        title(&axis.id),
                                        if reversed { "\n↔ Polarity reversal" } else { "" }
                                    ));
                                    ui.label(
                                        RichText::new(format!("{val:+.3}"))
                                            .monospace()
                                            .size(11.5_f32)
                                            .strong()
                                            .color(active_col),
                                    );
                                    if delta.abs() >= 0.01_f64 {
                                        let tag = if reversed {
                                            format!("↔{delta:+.2}")
                                        } else {
                                            format!("{delta:+.2}")
                                        };
                                        ui.label(
                                            RichText::new(tag)
                                                .monospace()
                                                .size(10.0_f32)
                                                .color(if reversed {
                                                    p.ink(theme::ACCENT)
                                                } else {
                                                    p.muted
                                                }),
                                        );
                                    }
                                });
                            };

                        let mid = contract.outputs.len().div_ceil(2);
                        if ui.available_width() >= 640.0_f32 {
                            ui.columns(2, |cols| {
                                for axis in &contract.outputs[..mid] {
                                    paint_row(&mut cols[0], axis);
                                }
                                for axis in &contract.outputs[mid..] {
                                    paint_row(&mut cols[1], axis);
                                }
                            });
                        } else {
                            for axis in &contract.outputs {
                                paint_row(ui, axis);
                            }
                        }
                    });
                ui.add_space(10.0_f32);
            });

        if dirty {
            ui.data_mut(|d| d.insert_temp(synth_id, synth));
            // Single immediate frame update so the Left Mind Stage compass reflects the drag
            ui.ctx().request_repaint();
        }
    }

    /// Lens 5: `Life & Bonds` — Unified Life Chronicle + Peer Relationships with compact
    /// right-aligned header toggle chips (zero 3rd stacked tab row!).
    fn character_life_bonds_lens(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let hue = self.color(&self.persona);
        let on_bonds = self.character_tab == 8;
        let toggle_chip = |ui: &mut Ui, label: &str, active: bool| -> bool {
            let fill = if active { p.wash(hue) } else { p.field };
            let ink = if active { p.ink_on(hue, fill) } else { p.muted };
            let border = if active { p.border_for(hue) } else { p.hairline };
            let rt = if active {
                RichText::new(label).size(11.5_f32).strong().color(ink)
            } else {
                RichText::new(label).size(11.5_f32).color(ink)
            };
            ui.add(
                egui::Button::new(rt)
                    .fill(fill)
                    .stroke(Stroke::new(1.0_f32, border))
                    .corner_radius(5)
                    .small(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        };
        ui.horizontal(|ui| {
            eyebrow(
                ui,
                if on_bonds {
                    "Peer Relationships"
                } else {
                    "Life Chronicle"
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                if toggle_chip(ui, "Peer Relationships", on_bonds) {
                    self.character_tab = 8;
                }
                if toggle_chip(ui, "Life Chronicle", !on_bonds) {
                    self.character_tab = 6;
                }
            });
        });
        ui.add_space(4.0_f32);
        design::divider_h(ui);
        ui.add_space(4.0_f32);
        match self.character_tab {
            8 => self.show_relationships(ui),
            _ => self.life_history(ui),
        }
    }

    fn output_bars_grid(&self, ui: &mut Ui, evaluation: &Evaluation, contract: &FeatureContract) {
        let p = theme::palette(ui);
        let color = p.ink(self.color(&self.persona));
        let neg_color = p.ink(theme::ACCENT);
        let paint_one = |ui: &mut Ui, axis: &ai_personas::persona_model::Axis| {
            let Some(output) = evaluation.outputs.get(&axis.id) else {
                return;
            };
            let ink = if output.value >= 0.0_f64 {
                color
            } else {
                neg_color
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(title(&axis.id)).size(12.5_f32));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{:+.3}", output.value))
                            .monospace()
                            .size(11.5_f32)
                            .strong()
                            .color(ink),
                    );
                });
            });
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 6.0_f32),
                egui::Sense::hover(),
            );
            let midpoint = rect.center().x;
            let end = midpoint + (output.value as f32) * (rect.width() * 0.5_f32);
            ui.painter().rect_filled(rect, 2, p.field);
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(midpoint.min(end), rect.top()),
                    egui::pos2(midpoint.max(end), rect.bottom()),
                ),
                2,
                ink,
            );
            ui.painter().line_segment(
                [
                    egui::pos2(midpoint, rect.top() - 1.0_f32),
                    egui::pos2(midpoint, rect.bottom() + 1.0_f32),
                ],
                Stroke::new(1.0_f32, p.muted),
            );
            response.on_hover_text(format!(
                "{}\nOutput = tanh(bias + direct + interaction)\nBias {:+.4} · direct {:+.4} · interaction {:+.4}",
                axis.meaning, output.bias, output.direct, output.interaction
            ));
            ui.add_space(5.0_f32);
        };
        let mid = contract.outputs.len().div_ceil(2);
        if ui.available_width() >= 480.0_f32 {
            ui.columns(2, |cols| {
                for axis in &contract.outputs[..mid] {
                    paint_one(&mut cols[0], axis);
                }
                for axis in &contract.outputs[mid..] {
                    paint_one(&mut cols[1], axis);
                }
            });
        } else {
            for axis in &contract.outputs {
                paint_one(ui, axis);
            }
        }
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
                            theme::badge(ui, status, disp_hue);
                        }
                        if closed && disposition.as_deref() != Some("Closed") {
                            theme::badge(ui, "Closed", theme::ACCENT);
                        }
                        if follow_ups > 0 {
                            theme::badge(
                                ui,
                                &counted(follow_ups as u64, "follow-up", "follow-ups"),
                                PURPLE,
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
                                theme::ACCENT,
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
                                    theme::badge(ui, status, disp_hue);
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
                                                    TEAL,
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
                                                    disposition_color(finding, p),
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
                let manual_id = egui::Id::new((
                    "dev-scope-manual",
                    &self.root,
                    &self.persona,
                    &self.work,
                ));
                ui.data_mut(|d| d.insert_temp(manual_id, true));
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
                    self.color(&self.persona),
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
                    PURPLE,
                ),
                (
                    format!(
                        "{bindings} model {}",
                        if bindings == 1 { "switch" } else { "switches" }
                    ),
                    TEAL,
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
                            theme::badge(ui, &label, disp_hue);
                            match next {
                                "activate" => theme::badge(ui, "Model switch · Activate", TEAL),
                                "rollback" => {
                                    theme::badge(ui, "Model switch · Rollback", theme::ACCENT)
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
                                    if basis == "contextual" { TEAL } else { p.muted },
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
                            theme::badge(ui, scope_label, disposition_color(scope, p));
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
                                    let summary = format_action_summary(&behavior["action"]);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("Action tried: {summary}"))
                                                .size(13.0_f32)
                                                .color(p.text),
                                        )
                                        .wrap(),
                                    );
                                    ui.collapsing("Raw action JSON", |ui| {
                                        let pretty = serde_json::to_string_pretty(&behavior["action"])
                                            .unwrap_or_else(|_| behavior["action"].to_string());
                                        design::code_block(ui, Some("Action JSON"), &pretty, true);
                                    });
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
    fn network(&self, ui: &mut Ui, character: &data::Character, evaluation: &Evaluation) {
        #[derive(Clone, Copy)]
        struct SynapseEdge {
            tensor: Tensor,
            src: NetworkNode,
            dst: NetworkNode,
            channel_known: bool,
            weight: f64,
            signal: f64,
            ctrl: [egui::Pos2; 4],
            bounds: [f32; 4],
            midpoint: egui::Pos2,
        }

        let contract = fast_contract();
        let palette = theme::palette(ui);
        let dark = palette.dark;
        let sw_gl = design::is_software_gl();
        let pos_ink = palette.ink(TEAL);
        let neg_ink = palette.ink(theme::ACCENT);
        let hidden_ink = palette.ink(PURPLE);
        let person_ink = palette.ink(self.color(&self.persona));
        let vad_rose_ink = palette.ink(VAD_WARM_ROSE);
        let amber_ink = palette.ink(palette.amber);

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
        let width = ui.available_width().max(540.0_f32);

        let (rect, bg_resp) =
            ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
        let left_inset = (width * 0.24_f32).clamp(148.0_f32, 206.0_f32);
        let right_inset = (width * 0.25_f32).clamp(162.0_f32, 220.0_f32);
        let left = rect.left() + left_inset;
        let right = rect.right() - right_inset;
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
                        bounds: bezier_bounds(ctrl),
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
                        bounds: bezier_bounds(ctrl),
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
                        bounds: bezier_bounds(ctrl),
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
            let carried_axis_id: Option<String> = pinned.and_then(|pin_node| {
                let out_idx = match pin_node {
                    NetworkNode::Output(o) => Some(o),
                    NetworkNode::Hidden(h) => edges
                        .iter()
                        .filter_map(|e| match (e.src, e.dst) {
                            (NetworkNode::Hidden(src_h), NetworkNode::Output(o)) if src_h == h => {
                                Some((o, e.signal.abs(), e.weight.abs()))
                            }
                            _ => None,
                        })
                        .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
                        .map(|(o, _, _)| o),
                    NetworkNode::Input(in_idx) => {
                        let direct_best = edges
                            .iter()
                            .filter_map(|e| match (e.src, e.dst) {
                                (NetworkNode::Input(src_i), NetworkNode::Output(o))
                                    if src_i == in_idx =>
                                {
                                    Some((o, e.signal.abs(), e.weight.abs()))
                                }
                                _ => None,
                            })
                            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
                        let linked_hidden: Vec<usize> = edges
                            .iter()
                            .filter_map(|e| match (e.src, e.dst) {
                                (NetworkNode::Input(src_i), NetworkNode::Hidden(h))
                                    if src_i == in_idx =>
                                {
                                    Some(h)
                                }
                                _ => None,
                            })
                            .collect();
                        let hidden_best = edges
                            .iter()
                            .filter_map(|e| match (e.src, e.dst) {
                                (NetworkNode::Hidden(h), NetworkNode::Output(o))
                                    if linked_hidden.contains(&h) =>
                                {
                                    Some((o, e.signal.abs(), e.weight.abs()))
                                }
                                _ => None,
                            })
                            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
                        direct_best
                            .into_iter()
                            .chain(hidden_best)
                            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)))
                            .map(|(o, _, _)| o)
                    }
                }?;
                contract.outputs.get(out_idx).map(|ax| ax.id.clone())
            });
            let stance_focus_id = egui::Id::new((
                "stance-inline-path-axis",
                &self.root,
                &self.persona,
                &self.work,
            ));
            ui.data_mut(|d| {
                d.insert_temp(pin_id, pinned);
                if let Some(axis_id) = carried_axis_id {
                    d.insert_temp(stance_focus_id, axis_id);
                }
            });
        } else if bg_resp.clicked() && pinned.is_some() {
            pinned = None;
            ui.data_mut(|d| d.insert_temp(pin_id, pinned));
        }

        let active_focus = hovered_node.or(pinned);

        let node_name = |node: NetworkNode| -> String {
            match node {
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
            }
        };

        // Direct synaptic wire hover detection in the open Bezier corridor
        let mut hovered_edge: Option<usize> = None;
        if hovered_node.is_none()
            && unpin_rect.is_none_or(|(_, h)| !h)
            && bg_resp.hovered()
        {
            if let Some(ptr) = ui.input(|i| i.pointer.hover_pos()) {
                if ptr.x > left + 6.0_f32
                    && ptr.x < right - 6.0_f32
                    && ptr.y > rect.top() + 34.0_f32
                    && ptr.y < rect.bottom() - 6.0_f32
                {
                    let mut best_score = f32::INFINITY;
                    const HIT_PAD: f32 = 10.0_f32;
                    for (idx, e) in edges.iter().enumerate() {
                        // O(1) AABB pre-culling before cubic Bezier distance sampling
                        if ptr.x < e.bounds[0] - HIT_PAD
                            || ptr.x > e.bounds[1] + HIT_PAD
                            || ptr.y < e.bounds[2] - HIT_PAD
                            || ptr.y > e.bounds[3] + HIT_PAD
                        {
                            continue;
                        }
                        let d2 = point_to_bezier_dist_sq(ptr, e.ctrl);
                        if d2 <= 81.0_f32 {
                            let live_bonus =
                                if e.signal.abs() >= 1e-4_f64 { 0.72_f32 } else { 1.0_f32 };
                            let score = d2 * live_bonus;
                            if score < best_score {
                                best_score = score;
                                hovered_edge = Some(idx);
                            }
                        }
                    }
                }
            }
        }
        if let Some(edge_idx) = hovered_edge {
            let e = &edges[edge_idx];
            let tensor_name = match e.tensor {
                Tensor::Hidden => {
                    if e.channel_known {
                        "Input (known mask) → Hidden ReLU"
                    } else {
                        "Input (value) → Hidden ReLU"
                    }
                }
                Tensor::Output => "Hidden ReLU → Inclination output",
                Tensor::Direct => {
                    if e.channel_known {
                        "Direct bypass (known mask) → Inclination"
                    } else {
                        "Direct bypass (value) → Inclination"
                    }
                }
                Tensor::Bias => "Output bias",
                Tensor::HiddenBias => "Hidden bias",
            };
            let sig_note = if e.signal.abs() >= 1e-4_f64 {
                format!("Live signal contribution: {:+.4}", e.signal)
            } else {
                "Dormant on current appraisal (signal 0.0000)".to_owned()
            };
            let edge_tip = format!(
                "{} → {}\n{tensor_name}\nSigned weight: {:+.4}\n{sig_note}",
                node_name(e.src),
                node_name(e.dst),
                e.weight
            );
            let _ = bg_resp
                .on_hover_cursor(egui::CursorIcon::Crosshair)
                .on_hover_text(edge_tip);
        }

        let has_spotlight = active_focus.is_some() || hovered_edge.is_some();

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

        let edge_direct_hit = |idx: usize, e: &SynapseEdge| -> bool {
            if let Some(h_idx) = hovered_edge {
                return idx == h_idx;
            }
            match active_focus {
                Some(node) => e.src == node || e.dst == node,
                None => false,
            }
        };
        let edge_in_spotlight = |idx: usize, e: &SynapseEdge| -> bool {
            if let Some(h_idx) = hovered_edge {
                return idx == h_idx;
            }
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
        // Precompute spotlighted node set ONCE per frame (O(E) total instead of O(N×E) scans).
        let mut spotlight_nodes: std::collections::HashSet<NetworkNode> =
            std::collections::HashSet::new();
        if let Some(h_idx) = hovered_edge {
            let e = &edges[h_idx];
            spotlight_nodes.insert(e.src);
            spotlight_nodes.insert(e.dst);
        } else if let Some(focus) = active_focus {
            spotlight_nodes.insert(focus);
            for (idx, e) in edges.iter().enumerate() {
                if edge_in_spotlight(idx, e) {
                    spotlight_nodes.insert(e.src);
                    spotlight_nodes.insert(e.dst);
                }
            }
        }
        let node_in_spotlight = |node: NetworkNode| -> bool {
            !has_spotlight || spotlight_nodes.contains(&node)
        };

        // Build live Causal Focus HUD telemetry for the Cathedral toolbar (raw hue for ink_on)
        let focus_hud: Option<(String, Color32)> = if let Some(edge_idx) = hovered_edge {
            let e = &edges[edge_idx];
            let col = if e.weight >= 0.0_f64 { TEAL } else { theme::ACCENT };
            let sig_part = if e.signal.abs() >= 0.005_f64 {
                format!(" → sig {:+.2}", e.signal)
            } else {
                " · dormant".to_owned()
            };
            Some((
                format!(
                    "SYNAPSE: {} → {} · w{:+.2}{}{sig_part}",
                    excerpt(&node_name(e.src), 16),
                    excerpt(&node_name(e.dst), 16),
                    e.weight,
                    if e.channel_known { "k" } else { "" },
                ),
                col,
            ))
        } else {
            match active_focus {
                Some(NetworkNode::Input(i)) => {
                    let out_cnt = edges
                        .iter()
                        .filter(|e| e.src == NetworkNode::Input(i))
                        .count();
                    let peak_sig = edges
                        .iter()
                        .filter(|e| e.src == NetworkNode::Input(i))
                        .map(|e| e.signal)
                        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
                        .unwrap_or(0.0_f64);
                    let val_txt = input_values
                        .get(i)
                        .copied()
                        .flatten()
                        .map_or_else(|| "unknown".to_owned(), |v| format!("{v:+.2}"));
                    let peak_txt = if peak_sig.abs() >= 0.01_f64 {
                        format!(" · peak {:+.2}", peak_sig)
                    } else {
                        String::new()
                    };
                    let col = if contract
                        .inputs
                        .get(i)
                        .is_some_and(|a| is_vad_axis(&a.id))
                    {
                        VAD_WARM_ROSE
                    } else {
                        TEAL
                    };
                    Some((
                        format!(
                            "FOCUS: {} ({val_txt}) · {out_cnt} out{peak_txt}",
                            excerpt(&node_name(NetworkNode::Input(i)), 18)
                        ),
                        col,
                    ))
                }
                Some(NetworkNode::Hidden(h)) => {
                    let act = evaluation.hidden.get(h).copied().unwrap_or(0.0_f64);
                    let bias = hidden_biases.get(h).copied().unwrap_or(0.0_f64);
                    let in_cnt = edges
                        .iter()
                        .filter(|e| e.dst == NetworkNode::Hidden(h))
                        .count();
                    let out_cnt = edges
                        .iter()
                        .filter(|e| e.src == NetworkNode::Hidden(h))
                        .count();
                    Some((
                        format!(
                            "FOCUS: h{} (ReLU {act:.2} · bias {bias:+.2}) · {in_cnt} in → {out_cnt} out",
                            h + 1
                        ),
                        PURPLE,
                    ))
                }
                Some(NetworkNode::Output(o)) => {
                    let out_opt = contract
                        .outputs
                        .get(o)
                        .and_then(|ax| evaluation.outputs.get(&ax.id));
                    match out_opt {
                        Some(out) => {
                            let col = if out.value >= 0.0_f64 {
                                self.color(&self.persona)
                            } else {
                                theme::ACCENT
                            };
                            Some((
                                format!(
                                    "FOCUS: {} ({:+.2}) · bias {:+.2} · dir {:+.2} · hid {:+.2}",
                                    excerpt(&node_name(NetworkNode::Output(o)), 16),
                                    out.value,
                                    out.bias,
                                    out.direct,
                                    out.interaction
                                ),
                                col,
                            ))
                        }
                        None => None,
                    }
                }
                None => None,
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
        let hud_right = if pinned.is_some() {
            rect.right() - 218.0_f32
        } else {
            rect.right() - 14.0_f32
        };
        let hud_avail = hud_right - (rect.left() + 180.0_f32);
        if let Some((hud_text, hud_raw_hue)) = &focus_hud {
            if hud_avail >= 100.0_f32 {
                let hud_tint = palette.ink(*hud_raw_hue);
                let hud_fill = hud_tint.gamma_multiply(if dark { 0.14_f32 } else { 0.09_f32 });
                let hud_text_col = palette.ink_on(*hud_raw_hue, hud_fill);
                let hud_g = egui::WidgetText::from(
                    RichText::new(hud_text.as_str()).monospace().size(10.0_f32),
                )
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    (hud_avail - 16.0_f32).max(40.0_f32),
                    egui::FontSelection::Default,
                );
                let hud_sz = hud_g.size();
                let hud_w = (hud_sz.x + 16.0_f32).min(hud_avail);
                let hud_rect = egui::Rect::from_min_max(
                    egui::pos2(hud_right - hud_w, rect.top() + 6.5_f32),
                    egui::pos2(hud_right, rect.top() + 26.5_f32),
                );
                p.rect(
                    hud_rect,
                    5,
                    hud_fill,
                    Stroke::new(0.85_f32, hud_tint.gamma_multiply(0.50_f32)),
                    egui::StrokeKind::Inside,
                );
                p.galley(
                    egui::pos2(
                        hud_rect.center().x - hud_sz.x * 0.5_f32,
                        hud_rect.center().y - hud_sz.y * 0.5_f32,
                    ),
                    hud_g,
                    hud_text_col,
                );
            }
        } else if pinned.is_none() && hud_avail >= 60.0_f32 {
            let hint_g = egui::WidgetText::from(
                RichText::new(
                    "Hover any node or wire to spotlight causal pathways · click node to pin",
                )
                .size(10.5_f32),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                hud_avail,
                egui::FontSelection::Default,
            );
            let hint_sz = hint_g.size();
            p.galley(
                egui::pos2(
                    rect.right() - 14.0_f32 - hint_sz.x,
                    toolbar_y - hint_sz.y * 0.5_f32,
                ),
                hint_g,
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

        // Column headers (galley-truncated to stay inside responsive column insets)
        let active_hidden_count = (0..hidden_count)
            .filter(|&i| evaluation.hidden.get(i).copied().unwrap_or(0.0_f64) > 1e-6_f64)
            .count();
        let left_hdr_w = (left_inset - 18.0_f32).max(60.0_f32);
        let left_hdr_g = egui::WidgetText::from(
            RichText::new("APPRAISAL INPUTS").monospace().size(10.5_f32),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            left_hdr_w,
            egui::FontSelection::Default,
        );
        let lh_sz = left_hdr_g.size();
        p.galley(
            egui::pos2(left - 8.0_f32 - lh_sz.x, rect.top() + 46.0_f32 - lh_sz.y * 0.5_f32),
            left_hdr_g,
            palette.muted,
        );
        p.text(
            egui::pos2(left - 8.0_f32, rect.top() + 61.0_f32),
            egui::Align2::RIGHT_CENTER,
            "● value   ○ known",
            FontId::proportional(10.0_f32),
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
            FontId::monospace(10.0_f32),
            if active_hidden_count > 0 {
                hidden_ink
            } else {
                palette.muted
            },
        );
        let right_hdr_w = (right_inset - 22.0_f32).max(60.0_f32);
        let right_hdr_g = egui::WidgetText::from(
            RichText::new("INCLINATIONS · tanh")
                .monospace()
                .size(10.5_f32),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            right_hdr_w,
            egui::FontSelection::Default,
        );
        let rh_sz = right_hdr_g.size();
        p.galley(
            egui::pos2(right + 12.0_f32, rect.top() + 46.0_f32 - rh_sz.y * 0.5_f32),
            right_hdr_g,
            palette.muted,
        );
        p.text(
            egui::pos2(right + 12.0_f32, rect.top() + 61.0_f32),
            egui::Align2::LEFT_CENTER,
            "−1 … +1 output",
            FontId::proportional(10.0_f32),
            palette.muted,
        );

        // Situational vs AFFECT · VAD grouping headers and left bracket
        if !sit_indices.is_empty() {
            p.text(
                egui::pos2(rect.left() + 14.0_f32, input_y0 - 15.0_f32),
                egui::Align2::LEFT_CENTER,
                "SITUATIONAL",
                FontId::monospace(10.0_f32),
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
                FontId::monospace(10.0_f32),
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
        // Single reusable scratch buffer so each edge samples Bezier geometry once.
        let mut bezier_scratch: Vec<egui::Pos2> = Vec::with_capacity(28);
        let mut paint_synapse = |idx: usize, e: &SynapseEdge, spotlight: bool| {
            let base_col = if e.weight >= 0.0_f64 { pos_ink } else { neg_ink };
            let sig_mag = e.signal.abs();
            let is_live = sig_mag >= 1e-4_f64;
            let base_w = 0.85_f32 + (e.weight.abs() as f32 * 1.25_f32).min(2.1_f32);
            let direct_hit = edge_direct_hit(idx, e);

            if has_spotlight && !spotlight {
                let dim_alpha = if e.tensor == Tensor::Direct {
                    if dark { 0.032_f32 } else { 0.048_f32 }
                } else if dark {
                    0.048_f32
                } else {
                    0.068_f32
                };
                sample_bezier_into(e.ctrl, if sw_gl { 14 } else { 20 }, &mut bezier_scratch);
                p.add(egui::Shape::line(
                    bezier_scratch.clone(),
                    Stroke::new(0.75_f32, base_col.gamma_multiply(dim_alpha)),
                ));
                return;
            }

            let energy = if is_live {
                (sig_mag as f32 / 0.55_f32).clamp(0.22_f32, 1.0_f32)
            } else {
                0.0_f32
            };

            let alpha = if has_spotlight {
                if direct_hit {
                    if is_live {
                        0.76_f32 + 0.24_f32 * energy
                    } else if dark {
                        0.56_f32
                    } else {
                        0.62_f32
                    }
                } else if is_live {
                    0.52_f32 + 0.30_f32 * energy
                } else if dark {
                    0.30_f32
                } else {
                    0.38_f32
                }
            } else if is_live {
                let floor = if e.tensor == Tensor::Direct {
                    0.34_f32
                } else {
                    0.46_f32
                };
                floor + (0.94_f32 - floor) * energy
            } else if e.tensor == Tensor::Direct {
                if dark { 0.13_f32 } else { 0.24_f32 }
            } else if dark {
                0.24_f32
            } else {
                0.36_f32
            };

            let stroke_w = if direct_hit {
                base_w + 0.75_f32
            } else if is_live {
                base_w + 0.35_f32 * energy
            } else {
                base_w * 0.85_f32
            };

            let curve_steps = if sw_gl && !(has_spotlight && direct_hit) {
                16
            } else {
                26
            };
            sample_bezier_into(e.ctrl, curve_steps, &mut bezier_scratch);

            // Skip glow pass on non-spotlight edges when running under software GL
            let allow_glow = !sw_gl || (has_spotlight && (spotlight || direct_hit));
            if allow_glow && (is_live || direct_hit) {
                let glow_alpha = if direct_hit {
                    if dark { 0.24_f32 } else { 0.15_f32 }
                } else {
                    (if dark { 0.17_f32 } else { 0.10_f32 }) * energy
                };
                p.add(egui::Shape::line(
                    bezier_scratch.clone(),
                    Stroke::new(stroke_w + 3.2_f32, base_col.gamma_multiply(glow_alpha)),
                ));
            }
            p.add(egui::Shape::line(
                bezier_scratch.clone(),
                Stroke::new(stroke_w, base_col.gamma_multiply(alpha)),
            ));

            // Directional signal arrowhead & port anchor rings on directly spotlighted causal fibers
            if has_spotlight && direct_hit {
                paint_bezier_arrowhead(
                    &p,
                    e.ctrl,
                    0.67_f32,
                    if is_live { 6.4_f32 } else { 5.2_f32 },
                    base_col.gamma_multiply(alpha),
                );
                let anchor_col = base_col.gamma_multiply(if is_live { 0.88_f32 } else { 0.55_f32 });
                p.circle_stroke(e.ctrl[0], 2.5_f32, Stroke::new(1.0_f32, anchor_col));
                p.circle_stroke(e.ctrl[3], 2.5_f32, Stroke::new(1.0_f32, anchor_col));
            }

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
        for (idx, e) in edges.iter().enumerate() {
            let in_spot = edge_in_spotlight(idx, e);
            if has_spotlight {
                if !in_spot {
                    paint_synapse(idx, e, false);
                }
            } else if e.tensor == Tensor::Direct {
                paint_synapse(idx, e, true);
            }
        }
        // Pass 2: Spotlight edges (or Hidden/Output curves on top when unfocused)
        for (idx, e) in edges.iter().enumerate() {
            let in_spot = edge_in_spotlight(idx, e);
            if has_spotlight {
                if in_spot && !edge_direct_hit(idx, e) {
                    paint_synapse(idx, e, true);
                }
            } else if e.tensor != Tensor::Direct {
                paint_synapse(idx, e, true);
            }
        }
        // Pass 3: Directly incident spotlight edges on top
        if has_spotlight {
            for (idx, e) in edges.iter().enumerate() {
                if edge_direct_hit(idx, e) {
                    paint_synapse(idx, e, true);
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
            let port_col_eff = if has_spotlight && !focused {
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
            } else if has_spotlight && !focused {
                palette.muted.gamma_multiply(0.45_f32)
            } else if val.is_some() {
                palette.text
            } else {
                palette.muted
            };
            let name_right = if let Some(v) = val {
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
            let min_label_x = rect.left() + 16.0_f32;
            let max_in_label_w = (name_right - min_label_x).max(32.0_f32);
            let in_galley = egui::WidgetText::from(RichText::new(title(&axis.id)).size(11.5_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    max_in_label_w,
                    egui::FontSelection::Default,
                );
            let in_sz = in_galley.size();
            p.galley(
                egui::pos2(name_right - in_sz.x, pos.y - in_sz.y * 0.5_f32),
                in_galley,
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
            let dimmed = has_spotlight && !focused;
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
                    FontId::monospace(10.0_f32),
                    arc_col,
                );
            } else {
                // Dormant ReLU unit: quiet recessed disc + dashed ring
                let dormant_fill = palette.field.lerp_to_gamma(palette.panel, 0.45_f32);
                p.circle_filled(pos, medallion_r, dormant_fill);
                widgets::paint_dashed_circle(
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
                    FontId::monospace(10.0_f32),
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
            let dimmed = has_spotlight && !focused;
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

            // Galley-truncated output label + monospace readout + responsive bipolar micro-bar
            let bar_right = rect.right() - 14.0_f32;
            let bar_w = if right_inset >= 190.0_f32 {
                42.0_f32
            } else {
                30.0_f32
            };
            let bar_left = bar_right - bar_w;
            let val_galley = egui::WidgetText::from(
                RichText::new(format!("{value:+.2}"))
                    .monospace()
                    .size(10.2_f32),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::FontSelection::Default,
            );
            let val_sz = val_galley.size();
            let val_x = bar_left - 6.0_f32 - val_sz.x;
            p.galley(
                egui::pos2(val_x, pos.y - val_sz.y * 0.5_f32),
                val_galley,
                orb_ink,
            );

            let out_label_x = pos.x + 12.0_f32;
            let max_out_label_w = (val_x - 6.0_f32 - out_label_x).max(32.0_f32);
            let out_label_col = if dimmed {
                palette.muted.gamma_multiply(0.45_f32)
            } else if is_primary {
                base_orb
            } else {
                palette.text
            };
            let out_galley = egui::WidgetText::from(RichText::new(title(&axis.id)).size(11.5_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    max_out_label_w,
                    egui::FontSelection::Default,
                );
            let out_sz = out_galley.size();
            p.galley(
                egui::pos2(out_label_x, pos.y - out_sz.y * 0.5_f32),
                out_galley,
                out_label_col,
            );

            let bar_rect = egui::Rect::from_min_max(
                egui::pos2(bar_left, pos.y - 3.2_f32),
                egui::pos2(bar_right, pos.y + 3.2_f32),
            );
            let bar_mid = bar_rect.center().x;
            let bar_end = bar_mid + (value.clamp(-1.0_f64, 1.0_f64) as f32) * (bar_w * 0.5_f32);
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
                Stroke::new(
                    1.0_f32,
                    palette.muted.gamma_multiply(if dimmed { 0.35_f32 } else { 0.80_f32 }),
                ),
            );
        }

        // --- PAINTING LAYER 5: Spotlight Midpoint Weight + Signal Pills (topmost, collision-nudged) ---
        if has_spotlight {
            let mut pill_edges: Vec<&SynapseEdge> = if let Some(edge_idx) = hovered_edge {
                vec![&edges[edge_idx]]
            } else {
                let mut list: Vec<&SynapseEdge> = edges
                    .iter()
                    .enumerate()
                    .filter(|(idx, e)| edge_direct_hit(*idx, e))
                    .map(|(_, e)| e)
                    .collect();
                if list.len() < 4 {
                    for (idx, e) in edges.iter().enumerate() {
                        if edge_in_spotlight(idx, e) && !edge_direct_hit(idx, e) {
                            list.push(e);
                        }
                    }
                }
                list
            };
            pill_edges.sort_by(|a, b| {
                (b.signal.abs() >= 1e-4_f64)
                    .cmp(&(a.signal.abs() >= 1e-4_f64))
                    .then_with(|| b.signal.abs().total_cmp(&a.signal.abs()))
                    .then_with(|| b.weight.abs().total_cmp(&a.weight.abs()))
            });
            pill_edges.truncate(10);

            let pill_bg = Color32::from_rgba_unmultiplied(
                palette.panel.r(),
                palette.panel.g(),
                palette.panel.b(),
                238,
            );
            let mut placed: Vec<(egui::Pos2, f32)> = Vec::with_capacity(pill_edges.len());
            for e in pill_edges {
                let raw_col = if e.weight >= 0.0_f64 { TEAL } else { theme::ACCENT };
                let col_border = if e.weight >= 0.0_f64 { pos_ink } else { neg_ink };
                let col_text = palette.ink_on(raw_col, pill_bg);
                let is_live = e.signal.abs() >= 0.01_f64;
                let k_suf = if e.channel_known { "k" } else { "" };
                let text = if is_live {
                    format!("w{:+.2}{k_suf} · {:+.2}", e.weight, e.signal)
                } else {
                    format!("w{:+.2}{k_suf}", e.weight)
                };
                let pill_w = (text.chars().count() as f32 * 6.1_f32 + 12.0_f32).max(46.0_f32);
                let x_min = left + pill_w * 0.5_f32 + 8.0_f32;
                let x_max = (right - pill_w * 0.5_f32 - 8.0_f32).max(x_min);
                let mut pos = egui::pos2(e.midpoint.x.clamp(x_min, x_max), e.midpoint.y);
                for _ in 0..5 {
                    let mut bumped = false;
                    for &(prev_pos, prev_w) in &placed {
                        let min_dx = (pill_w + prev_w) * 0.5_f32 + 4.0_f32;
                        if (pos.x - prev_pos.x).abs() < min_dx
                            && (pos.y - prev_pos.y).abs() < 17.5_f32
                        {
                            pos.y += if pos.y >= prev_pos.y {
                                18.0_f32
                            } else {
                                -18.0_f32
                            };
                            pos.y = pos.y.clamp(rect.top() + 74.0_f32, rect.bottom() - 14.0_f32);
                            bumped = true;
                        }
                    }
                    if !bumped {
                        break;
                    }
                }
                placed.push((pos, pill_w));

                let pill_rect = egui::Rect::from_center_size(pos, egui::vec2(pill_w, 17.0_f32));
                p.rect(
                    pill_rect,
                    4,
                    pill_bg,
                    Stroke::new(
                        if is_live { 1.15_f32 } else { 0.85_f32 },
                        col_border.gamma_multiply(if is_live { 0.90_f32 } else { 0.55_f32 }),
                    ),
                    egui::StrokeKind::Inside,
                );
                p.text(
                    pill_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    FontId::monospace(10.0_f32),
                    col_text,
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
            let chip_fill = amber_ink.gamma_multiply(if chip_hovered { 0.22_f32 } else { 0.14_f32 });
            let chip_text_col = palette.ink_on(palette.amber, chip_fill);
            let chip_g = egui::WidgetText::from(
                RichText::new(format!("× Pinned: {pin_label}"))
                    .monospace()
                    .size(10.0_f32),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                (chip_rect.width() - 12.0_f32).max(40.0_f32),
                egui::FontSelection::Default,
            );
            let chip_sz = chip_g.size();
            p.rect(
                chip_rect,
                6,
                chip_fill,
                Stroke::new(0.95_f32, amber_ink.gamma_multiply(0.65_f32)),
                egui::StrokeKind::Inside,
            );
            p.galley(
                egui::pos2(
                    chip_rect.center().x - chip_sz.x * 0.5_f32,
                    chip_rect.center().y - chip_sz.y * 0.5_f32,
                ),
                chip_g,
                chip_text_col,
            );
        }
    }
    fn parameter_table_compact(&mut self, ui: &mut Ui, character: &data::Character) {
        self.parameter_table_inner(ui, character, false);
    }

    fn parameter_table(&mut self, ui: &mut Ui, character: &data::Character) {
        self.parameter_table_inner(ui, character, true);
    }

    fn parameter_table_inner(
        &mut self,
        ui: &mut Ui,
        character: &data::Character,
        show_heatmap: bool,
    ) {
        let p = theme::palette(ui);
        let contract = fast_contract();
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
            if param.value >= 0.0_f64 {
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

        // Compact single-row Summary + Filter Bar (wide 320px input — zero "coordina" clipping!)
        card(ui)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "Stored coefficients");
                    theme::badge(ui, &format!("Bias · {bias_total}"), p.muted);
                    theme::badge(ui, &format!("Direct · {direct_count}"), TEAL);
                    theme::badge(ui, &format!("Hidden · {hidden_total}"), PURPLE);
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
                    ui.separator();
                    let search_w = if show_heatmap {
                        320.0_f32.min(ui.available_width().max(180.0_f32))
                    } else {
                        200.0_f32.min(ui.available_width().max(140.0_f32))
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.parameter_filter)
                            .hint_text("Filter axis, hidden unit, or coordinate…")
                            .desired_width(search_w),
                    );
                    egui::ComboBox::from_id_salt((
                        "tensor-filter",
                        if show_heatmap { "full" } else { "compact" },
                    ))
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
                    if (!self.parameter_filter.is_empty() || !self.tensor_filter.is_empty())
                        && ui.small_button("Clear").clicked()
                    {
                        self.parameter_filter.clear();
                        self.tensor_filter.clear();
                    }
                });
            });
        ui.add_space(7.0_f32);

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

        fn left_cell(ui: &mut Ui, width: f32, widget: egui::Label, tip: Option<&str>) {
            let resp = ui
                .allocate_ui_with_layout(
                    egui::vec2(width, 22.0_f32),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(width);
                        ui.set_max_width(width);
                        ui.add(widget)
                    },
                )
                .inner;
            if let Some(tip) = tip {
                resp.on_hover_text(tip);
            }
        }

        let total_params = character.model.parameters.len();
        let scale = max_abs.max(1e-6_f64);
        let render_ledger = |ui: &mut Ui, scroll_h: f32| {
            ui.horizontal(|ui| {
                ui.small(format!(
                    "{} of {}",
                    rows.len(),
                    counted(
                        total_params as u64,
                        "stored coefficient",
                        "stored coefficients"
                    )
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("Unspecified coordinates are 0")
                            .size(10.5_f32)
                            .color(p.muted),
                    );
                });
            });
            ui.add_space(4.0_f32);
            if rows.is_empty() {
                card(ui).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.weak("No stored coefficients match this filter.");
                });
                return;
            }
            let available = ui.available_width().max(320.0_f32);
            let show_coord = available >= 480.0_f32;
            let role_width = if show_coord { 104.0_f32 } else { 86.0_f32 };
            let coord_width = if show_coord {
                (available * 0.21_f32).clamp(108.0_f32, 148.0_f32)
            } else {
                0.0_f32
            };
            let value_width = if show_coord { 126.0_f32 } else { 104.0_f32 };
            let spacing_budget = if show_coord { 36.0_f32 } else { 26.0_f32 };
            let pathway_width =
                (available - role_width - coord_width - value_width - spacing_budget).max(110.0_f32);

            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(4, 0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        left_cell(
                            ui,
                            role_width,
                            egui::Label::new(RichText::new("Tensor").size(12.0_f32).strong()),
                            None,
                        );
                        left_cell(
                            ui,
                            pathway_width,
                            egui::Label::new(
                                RichText::new("Named pathway").size(12.0_f32).strong(),
                            ),
                            None,
                        );
                        if show_coord {
                            left_cell(
                                ui,
                                coord_width,
                                egui::Label::new(
                                    RichText::new("Coordinate").size(12.0_f32).strong(),
                                ),
                                None,
                            );
                        }
                        ui.allocate_ui_with_layout(
                            egui::vec2(value_width, 22.0_f32),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(value_width);
                                ui.set_max_width(value_width);
                                ui.label(RichText::new("Weight").size(12.0_f32).strong());
                            },
                        );
                    });
                });
            ui.separator();

            egui::ScrollArea::vertical()
                .id_salt((
                    "parameter-rows",
                    if show_heatmap { "full" } else { "compact" },
                ))
                .max_height((scroll_h - 46.0_f32).max(180.0_f32))
                .show_rows(ui, 28.0_f32, rows.len(), |ui, range| {
                    for i in range {
                        let row = &rows[i];
                        let background = if i % 2 == 0 {
                            p.field
                        } else {
                            Color32::TRANSPARENT
                        };
                        let tint = if row.value >= 0.0_f64 { pos_ink } else { neg_ink };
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
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    left_cell(
                                        ui,
                                        role_width,
                                        egui::Label::new(
                                            RichText::new(row.role)
                                                .size(11.5_f32)
                                                .strong()
                                                .color(p.ink(row.role_color)),
                                        )
                                        .truncate(),
                                        Some(&hover),
                                    );
                                    left_cell(
                                        ui,
                                        pathway_width,
                                        egui::Label::new(RichText::new(&row.pathway).size(12.5_f32))
                                            .truncate(),
                                        Some(&hover),
                                    );
                                    if show_coord {
                                        left_cell(
                                            ui,
                                            coord_width,
                                            egui::Label::new(
                                                RichText::new(&row.coordinate)
                                                    .monospace()
                                                    .size(11.0_f32)
                                                    .color(p.muted),
                                            )
                                            .truncate(),
                                            Some(&hover),
                                        );
                                    }
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(value_width, 22.0_f32),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.set_min_width(value_width);
                                            ui.set_max_width(value_width);
                                            ui.label(
                                                RichText::new(format!("{:+.4}", row.value))
                                                    .monospace()
                                                    .size(12.0_f32)
                                                    .strong()
                                                    .color(tint),
                                            )
                                            .on_hover_text(&hover);
                                            let bar_w = if show_coord { 42.0_f32 } else { 28.0_f32 };
                                            let (bar_rect, bar_resp) = ui.allocate_exact_size(
                                                egui::vec2(bar_w, 7.0_f32),
                                                egui::Sense::hover(),
                                            );
                                            let mid = bar_rect.center().x;
                                            let frac = (row.value / scale).clamp(-1.0_f64, 1.0_f64)
                                                as f32;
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
        };

        let avail_w = ui.available_width();
        let avail_h = ui.available_height().max(320.0_f32);
        let mut heatmap_filter: Option<String> = None;

        if show_heatmap && avail_w >= 880.0_f32 {
            let left_w = (avail_w * 0.57_f32).max(500.0_f32);
            let right_w = (avail_w - left_w - 14.0_f32).max(320.0_f32);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0_f32;
                ui.allocate_ui_with_layout(
                    egui::vec2(left_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(left_w);
                        render_ledger(ui, avail_h);
                    },
                );
                ui.allocate_ui_with_layout(
                    egui::vec2(right_w, avail_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_width(right_w);
                        egui::ScrollArea::vertical()
                            .id_salt("parameter-heatmap-scroll")
                            .max_height(avail_h)
                            .show(ui, |ui| {
                                heatmap_filter =
                                    paint_parameter_heatmap(ui, character, &contract, max_abs, p);
                            });
                    },
                );
            });
        } else {
            render_ledger(ui, avail_h);
        }

        if let Some(tok) = heatmap_filter {
            self.parameter_filter = tok;
        }
    }
}
