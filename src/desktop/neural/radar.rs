//! Shared 12-axis radar/compass geometry, GPU star-polygon mesh rendering,
//! and canonical persona model evaluation extractors.
use crate::desktop::design;
use ai_personas::persona_model::{Evaluation, FeatureContract};
use eframe::egui::{self, Color32, Pos2, Vec2};
use std::sync::OnceLock;

/// Inner `-1.0` floor radius fraction on the calibrated 12-axis behavioral compass.
pub(super) const RADAR_MIN_RATIO: f32 = 0.14_f32;
/// Radial span fraction from `-1.0` (`RADAR_MIN_RATIO`) to `+1.0` (`1.0`).
pub(super) const RADAR_SPAN_RATIO: f32 = 0.86_f32;
/// Neutral `0.0` equilibrium ring fraction (`RADAR_MIN_RATIO + RADAR_SPAN_RATIO * 0.5`).
pub(super) const RADAR_ZERO_RATIO: f32 = 0.57_f32;

/// Map a signed inclination value in `[-1.0, 1.0]` (non-finite treated as `0.0`)
/// to its calibrated compass radius (`-1.0` at `RADAR_MIN_RATIO`, `0.0` at
/// `RADAR_ZERO_RATIO`, `+1.0` at `1.0`).
pub(super) fn radar_val_radius(radius: f32, norm: f64) -> f32 {
    let clamped = if norm.is_finite() {
        norm.clamp(-1.0_f64, 1.0_f64)
    } else {
        0.0_f64
    };
    let unit = ((clamped + 1.0_f64) * 0.5_f64) as f32;
    radius * (RADAR_MIN_RATIO + RADAR_SPAN_RATIO * unit)
}

/// Precomputed unit direction vectors for the 12 canonical radar spokes
/// starting at 12 o'clock (`-PI / 2`) and sweeping clockwise.
pub(super) fn radar_dirs_12() -> &'static [Vec2; 12] {
    static DIRS: OnceLock<[Vec2; 12]> = OnceLock::new();
    DIRS.get_or_init(|| {
        std::array::from_fn(|i| {
            let angle = std::f32::consts::TAU * (i as f32) / 12.0_f32 - std::f32::consts::FRAC_PI_2;
            let (sin_a, cos_a) = angle.sin_cos();
            egui::vec2(cos_a, sin_a)
        })
    })
}

/// Precomputed unit direction vectors for 36 vernier rim graduation ticks (every 10°),
/// starting at 12 o'clock (`-PI / 2`) and sweeping clockwise.
pub(super) fn vernier_dirs_36() -> &'static [Vec2; 36] {
    static DIRS: OnceLock<[Vec2; 36]> = OnceLock::new();
    DIRS.get_or_init(|| {
        std::array::from_fn(|i| {
            let angle = std::f32::consts::TAU * (i as f32) / 36.0_f32 - std::f32::consts::FRAC_PI_2;
            let (sin_a, cos_a) = angle.sin_cos();
            egui::vec2(cos_a, sin_a)
        })
    })
}

/// Unit direction vector for spoke `index` out of `total`, starting at 12 o'clock
/// (`-PI / 2`) and sweeping clockwise.
pub(super) fn radar_dir(index: usize, total: usize) -> Vec2 {
    match total {
        12 => radar_dirs_12()[index % 12],
        36 => vernier_dirs_36()[index % 36],
        _ => {
            let n = total.max(1) as f32;
            let angle = std::f32::consts::TAU * (index as f32) / n - std::f32::consts::FRAC_PI_2;
            let (sin_a, cos_a) = angle.sin_cos();
            egui::vec2(cos_a, sin_a)
        }
    }
}

/// Perimeter text anchor matching a spoke's unit direction `(cos_a, sin_a)` so
/// labels project cleanly outward without clipping against card edges.
pub(super) fn radar_label_align(cos_a: f32, sin_a: f32) -> egui::Align2 {
    if cos_a.abs() < 0.2_f32 {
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

/// Shared singleton standard `FeatureContract`, avoiding repeated heap allocation
/// per frame or per card.
pub(super) fn standard_contract() -> &'static FeatureContract {
    static CONTRACT: OnceLock<FeatureContract> = OnceLock::new();
    CONTRACT.get_or_init(FeatureContract::standard)
}

/// Extract the 12 canonical behavioral inclination axes from an evaluation,
/// each clamped to `[-1.0, 1.0]`. Returns `None` if no canonical axis is finite.
pub(super) fn eval_axes(eval: &Evaluation) -> Option<[f32; 12]> {
    let mut out = [0.0_f32; 12];
    let mut count = 0usize;
    for (slot, axis) in out.iter_mut().zip(design::CANONICAL_AXES.iter()) {
        if let Some(val) = eval
            .outputs
            .get(*axis)
            .map(|o| o.value)
            .filter(|v| v.is_finite())
        {
            *slot = (val as f32).clamp(-1.0_f32, 1.0_f32);
            count += 1;
        }
    }
    (count > 0).then_some(out)
}

/// Extract the `[valence, arousal, dominance]` appraisal triad from an evaluation,
/// each clamped to `[-1.0, 1.0]`. Returns `None` if any component is missing or non-finite.
pub(super) fn eval_vad(eval: &Evaluation) -> Option<[f32; 3]> {
    let read = |key: &str| {
        eval.appraisal
            .features
            .get(key)
            .and_then(|f| f.value)
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(-1.0_f32, 1.0_f32))
    };
    Some([read("valence")?, read("arousal")?, read("dominance")?])
}

/// Paint a single-draw-call GPU triangle-fan radar polygon mesh centered at `center`.
///
/// Each item in `spokes` represents one radial spoke in cyclic order:
/// `Some((pos, rim_color))` emits a rim vertex; `None` leaves an honest gap
/// so no wedge bridges missing axes.
pub(super) fn paint_radar_polygon_mesh(
    painter: &egui::Painter,
    center: Pos2,
    center_color: Color32,
    spokes: impl IntoIterator<Item = Option<(Pos2, Color32)>>,
) {
    let iter = spokes.into_iter();
    let hint = iter.size_hint().0;
    let mut mesh = egui::Mesh::default();
    if hint >= 2 {
        mesh.reserve_vertices(hint + 1);
        mesh.reserve_triangles(hint);
    }
    mesh.colored_vertex(center, center_color);
    let mut first_vertex: Option<u32> = None;
    let mut prev_vertex: Option<u32> = None;
    let mut total = 0usize;
    for (i, spoke) in iter.enumerate() {
        total = i + 1;
        if let Some((pos, rim_color)) = spoke {
            let idx = mesh.vertices.len() as u32;
            mesh.colored_vertex(pos, rim_color);
            if i == 0 {
                first_vertex = Some(idx);
            }
            if let Some(prev) = prev_vertex {
                mesh.add_triangle(0, prev, idx);
            }
            prev_vertex = Some(idx);
        } else {
            prev_vertex = None;
        }
    }
    if total >= 3 {
        if let (Some(last), Some(first)) = (prev_vertex, first_vertex) {
            mesh.add_triangle(0, last, first);
        }
    }
    if !mesh.indices.is_empty() {
        painter.add(mesh);
    }
}
