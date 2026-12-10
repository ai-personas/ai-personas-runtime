//! Shared cubic Bezier, circular arc, and dashed ring geometry helpers
//! for neural observatory visualizations.
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use std::sync::OnceLock;

/// Evaluate a cubic Bezier curve defined by `ctrl = [p0, c1, c2, p3]` at `t` in `[0.0, 1.0]`.
pub(super) fn cubic_bezier_point(ctrl: [Pos2; 4], t: f32) -> Pos2 {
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

/// Evaluate the first derivative (tangent vector) of a cubic Bezier curve at `t`.
pub(super) fn cubic_bezier_tangent(ctrl: [Pos2; 4], t: f32) -> Vec2 {
    let u = 1.0_f32 - t;
    let d0 = ctrl[1] - ctrl[0];
    let d1 = ctrl[2] - ctrl[1];
    let d2 = ctrl[3] - ctrl[2];
    d0 * (3.0_f32 * u * u) + d1 * (6.0_f32 * u * t) + d2 * (3.0_f32 * t * t)
}

/// Squared minimum distance from `pos` to a 16-segment polyline approximation of a cubic Bezier.
pub(super) fn point_to_bezier_dist_sq(pos: Pos2, ctrl: [Pos2; 4]) -> f32 {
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

/// Sample a cubic Bezier into a reusable scratch buffer with at least 6 subdivisions.
pub(super) fn sample_bezier_into(ctrl: [Pos2; 4], segments: usize, out: &mut Vec<Pos2>) {
    out.clear();
    let steps = segments.max(6);
    out.reserve(steps + 1);
    for i in 0..=steps {
        out.push(cubic_bezier_point(ctrl, i as f32 / steps as f32));
    }
}

/// Paint a filled triangular arrowhead aligned with the curve tangent at `t`.
pub(super) fn paint_bezier_arrowhead(
    painter: &egui::Painter,
    ctrl: [Pos2; 4],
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

/// Paint a sampled cubic Bezier curve with `segments` subdivisions.
/// Pass `Some((dash_len, gap_len))` for a dashed stroke, or `None` for solid.
pub(super) fn paint_bezier_curve(
    painter: &egui::Painter,
    ctrl: [Pos2; 4],
    stroke: Stroke,
    segments: usize,
    dashed: Option<(f32, f32)>,
) {
    let mut pts = Vec::with_capacity(segments.max(6) + 1);
    sample_bezier_into(ctrl, segments, &mut pts);
    if let Some((dash_len, gap_len)) = dashed {
        painter.extend(egui::Shape::dashed_line(&pts, stroke, dash_len, gap_len));
    } else {
        painter.add(egui::Shape::line(pts, stroke));
    }
}

/// Stroke a circular arc centered at `center` from `start_rad` to `end_rad`.
pub(super) fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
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

fn build_unit_dashes<const N: usize>() -> [(Vec2, Vec2); N] {
    let step = std::f32::consts::TAU / N as f32;
    let half_span = step * 0.275_f32;
    let (hs_sin, hs_cos) = half_span.sin_cos();
    std::array::from_fn(|i| {
        let mid = std::f32::consts::TAU * i as f32 / N as f32 - std::f32::consts::FRAC_PI_2;
        let (sin_m, cos_m) = mid.sin_cos();
        let d0 = egui::vec2(
            cos_m * hs_cos + sin_m * hs_sin,
            sin_m * hs_cos - cos_m * hs_sin,
        );
        let d1 = egui::vec2(
            cos_m * hs_cos - sin_m * hs_sin,
            sin_m * hs_cos + cos_m * hs_sin,
        );
        (d0, d1)
    })
}

fn cached_unit_dashes(dashes: usize) -> Option<&'static [(Vec2, Vec2)]> {
    static D8: OnceLock<[(Vec2, Vec2); 8]> = OnceLock::new();
    static D12: OnceLock<[(Vec2, Vec2); 12]> = OnceLock::new();
    static D14: OnceLock<[(Vec2, Vec2); 14]> = OnceLock::new();
    static D24: OnceLock<[(Vec2, Vec2); 24]> = OnceLock::new();
    static D28: OnceLock<[(Vec2, Vec2); 28]> = OnceLock::new();
    static D36: OnceLock<[(Vec2, Vec2); 36]> = OnceLock::new();
    static D48: OnceLock<[(Vec2, Vec2); 48]> = OnceLock::new();
    match dashes {
        8 => Some(D8.get_or_init(build_unit_dashes::<8>).as_slice()),
        12 => Some(D12.get_or_init(build_unit_dashes::<12>).as_slice()),
        14 => Some(D14.get_or_init(build_unit_dashes::<14>).as_slice()),
        24 => Some(D24.get_or_init(build_unit_dashes::<24>).as_slice()),
        28 => Some(D28.get_or_init(build_unit_dashes::<28>).as_slice()),
        36 => Some(D36.get_or_init(build_unit_dashes::<36>).as_slice()),
        48 => Some(D48.get_or_init(build_unit_dashes::<48>).as_slice()),
        _ => None,
    }
}

/// Stroke a symmetric dashed reference circle aligned with radial spokes so the
/// neutral `0.0` boundary separates positive (`> 0`) from restrained (`< 0`) poles.
pub(super) fn paint_dashed_circle(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    stroke: Stroke,
    dashes: usize,
) {
    let dashes = dashes.max(8);
    if let Some(lut) = cached_unit_dashes(dashes) {
        painter.extend(lut.iter().map(|&(d0, d1)| {
            egui::Shape::line_segment([center + d0 * radius, center + d1 * radius], stroke)
        }));
        return;
    }
    let step = std::f32::consts::TAU / dashes as f32;
    let half_span = step * 0.275_f32;
    let (hs_sin, hs_cos) = half_span.sin_cos();
    painter.extend((0..dashes).map(|i| {
        let mid = std::f32::consts::TAU * i as f32 / dashes as f32 - std::f32::consts::FRAC_PI_2;
        let (sin_m, cos_m) = mid.sin_cos();
        let cos_0 = cos_m * hs_cos + sin_m * hs_sin;
        let sin_0 = sin_m * hs_cos - cos_m * hs_sin;
        let cos_1 = cos_m * hs_cos - sin_m * hs_sin;
        let sin_1 = sin_m * hs_cos + cos_m * hs_sin;
        let p0 = center + egui::vec2(cos_0 * radius, sin_0 * radius);
        let p1 = center + egui::vec2(cos_1 * radius, sin_1 * radius);
        egui::Shape::line_segment([p0, p1], stroke)
    }));
}
