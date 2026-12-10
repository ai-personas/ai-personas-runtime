//! IEEE/IEC electrical schematic symbol painters (`egui::Painter`) and
//! per-frame monospace galley cache.

use super::model::{
    CompOrientation, ComponentKind, PinSide, PlacedComponent, SourceWaveform, SpiceComponent,
    truncate_chars_cow,
};
use crate::desktop::theme;
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, OnceLock};

const MAX_SPICE_GALLEYS: usize = 1024;

#[derive(Default)]
pub(super) struct SpiceGalleyCache {
    ppp_bits: u32,
    frame_seq: u64,
    by_font: HashMap<u32, (u64, HashMap<String, Arc<egui::Galley>>)>,
    total_entries: usize,
}

impl SpiceGalleyCache {
    pub(super) fn begin_frame(&mut self, ppp_bits: u32) {
        self.frame_seq = self.frame_seq.wrapping_add(1);
        if self.ppp_bits != ppp_bits {
            self.by_font.clear();
            self.total_entries = 0;
            self.ppp_bits = ppp_bits;
            return;
        }
        if self.total_entries > MAX_SPICE_GALLEYS {
            let prev_frame = self.frame_seq.wrapping_sub(1);
            let mut kept = 0usize;
            self.by_font.retain(|_, (last_used, map)| {
                if *last_used == prev_frame {
                    kept += map.len();
                    true
                } else {
                    false
                }
            });
            self.total_entries = kept;
            if self.total_entries > MAX_SPICE_GALLEYS {
                self.by_font.clear();
                self.total_entries = 0;
            }
        }
    }

    pub(super) fn layout_mono(
        &mut self,
        painter: &egui::Painter,
        text: &str,
        font_px: f32,
    ) -> Arc<egui::Galley> {
        let font_key = font_px.to_bits();
        let frame_seq = self.frame_seq;
        if let Some((last_used, map)) = self.by_font.get_mut(&font_key) {
            *last_used = frame_seq;
            if let Some(cached) = map.get(text) {
                return Arc::clone(cached);
            }
        }
        if self.total_entries >= MAX_SPICE_GALLEYS * 2 {
            self.by_font
                .retain(|_, (last_used, _)| *last_used == frame_seq);
            self.total_entries = self.by_font.values().map(|(_, m)| m.len()).sum();
            if self.total_entries >= MAX_SPICE_GALLEYS * 2 {
                self.by_font.clear();
                self.total_entries = 0;
            }
        }
        let galley = painter.layout_no_wrap(
            text.to_owned(),
            FontId::monospace(font_px),
            Color32::PLACEHOLDER,
        );
        let (last_used, map) = self
            .by_font
            .entry(font_key)
            .or_insert_with(|| (frame_seq, HashMap::new()));
        *last_used = frame_seq;
        map.insert(text.to_owned(), Arc::clone(&galley));
        self.total_entries += 1;
        galley
    }
}

// ============================================================================
// Electrical Schematic Symbol Drawing (`egui::Painter`)
// ============================================================================

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_component_symbol(
    painter: &egui::Painter,
    galleys: &mut SpiceGalleyCache,
    comp: &SpiceComponent,
    placed: &PlacedComponent,
    sr: Rect,
    to_screen: &impl Fn(Pos2) -> Pos2,
    scale: f32,
    scale_sqrt: f32,
    color: Color32,
    text_color: Color32,
    p: theme::Palette,
    dark: bool,
    dimmed: bool,
) {
    let w = (1.7_f32 * scale_sqrt).clamp(1.1_f32, 2.8_f32);
    let stroke = Stroke::new(w, color);
    let cx = sr.center().x;
    let cy = sr.center().y;

    match comp.kind {
        ComponentKind::Resistor => {
            if placed.orientation == CompOrientation::Horizontal {
                let x0 = sr.left();
                let x1 = sr.right();
                let zx0 = cx - sr.width() * 0.28_f32;
                let zx1 = cx + sr.width() * 0.28_f32;
                let amp = sr.height() * 0.20_f32;
                let peaks = 6usize;
                let mut pts = Vec::with_capacity(peaks + 4);
                pts.push(Pos2::new(x0, cy));
                pts.push(Pos2::new(zx0, cy));
                for i in 0..peaks {
                    let frac = (i as f32 + 0.5_f32) / (peaks as f32);
                    let px = zx0 + (zx1 - zx0) * frac;
                    let py = cy + if i % 2 == 0 { -amp } else { amp };
                    pts.push(Pos2::new(px, py));
                }
                pts.push(Pos2::new(zx1, cy));
                pts.push(Pos2::new(x1, cy));
                painter.add(Shape::line(pts, stroke));
            } else {
                let y0 = sr.top();
                let y1 = sr.bottom();
                let zy0 = cy - sr.height() * 0.28_f32;
                let zy1 = cy + sr.height() * 0.28_f32;
                let amp = sr.width() * 0.16_f32;
                let peaks = 6usize;
                let mut pts = Vec::with_capacity(peaks + 4);
                pts.push(Pos2::new(cx, y0));
                pts.push(Pos2::new(cx, zy0));
                for i in 0..peaks {
                    let frac = (i as f32 + 0.5_f32) / (peaks as f32);
                    let py = zy0 + (zy1 - zy0) * frac;
                    let px = cx + if i % 2 == 0 { -amp } else { amp };
                    pts.push(Pos2::new(px, py));
                }
                pts.push(Pos2::new(cx, zy1));
                pts.push(Pos2::new(cx, y1));
                painter.add(Shape::line(pts, stroke));
            }
        }
        ComponentKind::Capacitor => {
            if placed.orientation == CompOrientation::Horizontal {
                let gap = (sr.width() * 0.06_f32).clamp(3.0_f32, 9.0_f32);
                let plate_h = sr.height() * 0.30_f32;
                painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(cx - gap, cy)], stroke);
                painter.line_segment([Pos2::new(cx + gap, cy), Pos2::new(sr.right(), cy)], stroke);
                let plate_stroke = Stroke::new(w * 1.25_f32, color);
                painter.line_segment(
                    [Pos2::new(cx - gap, cy - plate_h), Pos2::new(cx - gap, cy + plate_h)],
                    plate_stroke,
                );
                painter.line_segment(
                    [Pos2::new(cx + gap, cy - plate_h), Pos2::new(cx + gap, cy + plate_h)],
                    plate_stroke,
                );
            } else {
                let gap = (sr.height() * 0.06_f32).clamp(3.0_f32, 9.0_f32);
                let plate_w = sr.width() * 0.24_f32;
                painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - gap)], stroke);
                painter.line_segment([Pos2::new(cx, cy + gap), Pos2::new(cx, sr.bottom())], stroke);
                let plate_stroke = Stroke::new(w * 1.25_f32, color);
                painter.line_segment(
                    [Pos2::new(cx - plate_w, cy - gap), Pos2::new(cx + plate_w, cy - gap)],
                    plate_stroke,
                );
                painter.line_segment(
                    [Pos2::new(cx - plate_w, cy + gap), Pos2::new(cx + plate_w, cy + gap)],
                    plate_stroke,
                );
            }
        }
        ComponentKind::Inductor => {
            let coils = 4usize;
            if placed.orientation == CompOrientation::Horizontal {
                let lx0 = cx - sr.width() * 0.32_f32;
                let lx1 = cx + sr.width() * 0.32_f32;
                painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(lx0, cy)], stroke);
                painter.line_segment([Pos2::new(lx1, cy), Pos2::new(sr.right(), cy)], stroke);
                let r = (lx1 - lx0) / (2.0_f32 * coils as f32);
                let arc_unit = inductor_horiz_arc_unit();
                let mut pts = Vec::with_capacity(coils * arc_unit.len() + 1);
                for c in 0..coils {
                    let acx = lx0 + r * (2.0_f32 * c as f32 + 1.0_f32);
                    for &(cos_a, sin_a) in arc_unit {
                        pts.push(Pos2::new(acx + r * cos_a, cy - r * 1.15_f32 * sin_a));
                    }
                }
                painter.add(Shape::line(pts, stroke));
            } else {
                let ly0 = cy - sr.height() * 0.32_f32;
                let ly1 = cy + sr.height() * 0.32_f32;
                painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, ly0)], stroke);
                painter.line_segment([Pos2::new(cx, ly1), Pos2::new(cx, sr.bottom())], stroke);
                let r = (ly1 - ly0) / (2.0_f32 * coils as f32);
                let arc_unit = inductor_vert_arc_unit();
                let mut pts = Vec::with_capacity(coils * arc_unit.len() + 1);
                for c in 0..coils {
                    let acy = ly0 + r * (2.0_f32 * c as f32 + 1.0_f32);
                    for &(cos_a, sin_a) in arc_unit {
                        pts.push(Pos2::new(cx + r * 1.15_f32 * cos_a, acy + r * sin_a));
                    }
                }
                painter.add(Shape::line(pts, stroke));
            }
        }
        ComponentKind::Diode => {
            if placed.orientation == CompOrientation::Horizontal {
                let half = sr.width() * 0.14_f32;
                let tri_h = sr.height() * 0.24_f32;
                painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(cx - half, cy)], stroke);
                painter.line_segment([Pos2::new(cx + half, cy), Pos2::new(sr.right(), cy)], stroke);
                let tri = vec![
                    Pos2::new(cx - half, cy - tri_h),
                    Pos2::new(cx - half, cy + tri_h),
                    Pos2::new(cx + half, cy),
                ];
                painter.add(Shape::convex_polygon(
                    tri,
                    color.gamma_multiply(0.24_f32),
                    stroke,
                ));
                painter.line_segment(
                    [Pos2::new(cx + half, cy - tri_h), Pos2::new(cx + half, cy + tri_h)],
                    Stroke::new(w * 1.3_f32, color),
                );
            } else {
                let half = sr.height() * 0.14_f32;
                let tri_w = sr.width() * 0.20_f32;
                painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - half)], stroke);
                painter.line_segment([Pos2::new(cx, cy + half), Pos2::new(cx, sr.bottom())], stroke);
                let tri = vec![
                    Pos2::new(cx - tri_w, cy - half),
                    Pos2::new(cx + tri_w, cy - half),
                    Pos2::new(cx, cy + half),
                ];
                painter.add(Shape::convex_polygon(
                    tri,
                    color.gamma_multiply(0.24_f32),
                    stroke,
                ));
                painter.line_segment(
                    [Pos2::new(cx - tri_w, cy + half), Pos2::new(cx + tri_w, cy + half)],
                    Stroke::new(w * 1.3_f32, color),
                );
            }
        }
        ComponentKind::VoltageSource(wf) => {
            let r = (sr.width().min(sr.height()) * 0.30_f32).max(10.0_f32);
            painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - r)], stroke);
            painter.line_segment([Pos2::new(cx, cy + r), Pos2::new(cx, sr.bottom())], stroke);
            painter.circle_filled(
                Pos2::new(cx, cy),
                r,
                p.panel.lerp_to_gamma(p.blue, if dark { 0.16 } else { 0.08 }),
            );
            painter.circle_stroke(Pos2::new(cx, cy), r, stroke);
            match wf {
                SourceWaveform::Sin | SourceWaveform::Ac => {
                    let unit = sine_source_unit();
                    let mut wave = Vec::with_capacity(unit.len());
                    for &(ux, uy) in unit {
                        wave.push(Pos2::new(cx + r * ux, cy - r * uy));
                    }
                    painter.add(Shape::line(wave, Stroke::new(w * 0.9_f32, color)));
                }
                SourceWaveform::Pulse => {
                    let s = r * 0.45_f32;
                    let pts = vec![
                        Pos2::new(cx - s, cy + s * 0.55_f32),
                        Pos2::new(cx - s * 0.35_f32, cy + s * 0.55_f32),
                        Pos2::new(cx - s * 0.35_f32, cy - s * 0.55_f32),
                        Pos2::new(cx + s * 0.35_f32, cy - s * 0.55_f32),
                        Pos2::new(cx + s * 0.35_f32, cy + s * 0.55_f32),
                        Pos2::new(cx + s, cy + s * 0.55_f32),
                    ];
                    painter.add(Shape::line(pts, Stroke::new(w * 0.9_f32, color)));
                }
                _ => {
                    // Classic `+` and `−` polarity marks.
                    let m = r * 0.24_f32;
                    let py_plus = cy - r * 0.40_f32;
                    let py_minus = cy + r * 0.44_f32;
                    painter.line_segment(
                        [Pos2::new(cx - m, py_plus), Pos2::new(cx + m, py_plus)],
                        Stroke::new(w * 0.9_f32, color),
                    );
                    painter.line_segment(
                        [Pos2::new(cx, py_plus - m), Pos2::new(cx, py_plus + m)],
                        Stroke::new(w * 0.9_f32, color),
                    );
                    painter.line_segment(
                        [Pos2::new(cx - m, py_minus), Pos2::new(cx + m, py_minus)],
                        Stroke::new(w * 0.9_f32, color),
                    );
                }
            }
        }
        ComponentKind::CurrentSource(_) => {
            let r = (sr.width().min(sr.height()) * 0.30_f32).max(10.0_f32);
            painter.line_segment([Pos2::new(cx, sr.top()), Pos2::new(cx, cy - r)], stroke);
            painter.line_segment([Pos2::new(cx, cy + r), Pos2::new(cx, sr.bottom())], stroke);
            painter.circle_filled(
                Pos2::new(cx, cy),
                r,
                p.panel.lerp_to_gamma(p.teal, if dark { 0.16 } else { 0.08 }),
            );
            painter.circle_stroke(Pos2::new(cx, cy), r, stroke);
            let top = Pos2::new(cx, cy - r * 0.52_f32);
            let bot = Pos2::new(cx, cy + r * 0.52_f32);
            painter.line_segment([top, bot], Stroke::new(w * 0.95_f32, color));
            paint_arrowhead(painter, bot, Vec2::new(0.0, 1.0), r * 0.42_f32, color);
        }
        ComponentKind::Bjt { is_pnp } => {
            let r = (sr.width().min(sr.height()) * 0.34_f32).max(12.0_f32);
            painter.circle_stroke(
                Pos2::new(cx + r * 0.1_f32, cy),
                r,
                Stroke::new(w * 0.7_f32, color.gamma_multiply(0.55_f32)),
            );
            let base_x = cx - r * 0.32_f32;
            let bar_h = r * 0.62_f32;
            // Base lead + vertical bar.
            painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(base_x, cy)], stroke);
            painter.line_segment(
                [Pos2::new(base_x, cy - bar_h), Pos2::new(base_x, cy + bar_h)],
                Stroke::new(w * 1.4_f32, color),
            );
            let col_x = placed
                .pins
                .first()
                .map(|pp| to_screen(pp.pos).x)
                .unwrap_or(sr.right() - 16.0_f32);
            let c_join = Pos2::new(col_x, cy - bar_h * 0.95_f32);
            let e_join = Pos2::new(col_x, cy + bar_h * 0.95_f32);
            // Collector lead.
            painter.line_segment([Pos2::new(base_x, cy - bar_h * 0.38_f32), c_join], stroke);
            painter.line_segment([c_join, Pos2::new(col_x, sr.top())], stroke);
            // Emitter lead + arrow.
            let e_start = Pos2::new(base_x, cy + bar_h * 0.38_f32);
            painter.line_segment([e_start, e_join], stroke);
            painter.line_segment([e_join, Pos2::new(col_x, sr.bottom())], stroke);
            let dir = (e_join - e_start).normalized();
            let arrow_len = (r * 0.34_f32).clamp(4.5_f32, 9.0_f32);
            if is_pnp {
                paint_arrowhead(painter, e_start + dir * (r * 0.25_f32), -dir, arrow_len, color);
            } else {
                paint_arrowhead(painter, e_join - dir * (r * 0.08_f32), dir, arrow_len, color);
            }
        }
        ComponentKind::Mosfet { is_pmos } => {
            let r = (sr.width().min(sr.height()) * 0.34_f32).max(12.0_f32);
            let gate_x = cx - r * 0.36_f32;
            let chan_x = cx - r * 0.14_f32;
            let bar_h = r * 0.66_f32;
            let drain_x = placed
                .pins
                .first()
                .map(|pp| to_screen(pp.pos).x)
                .unwrap_or(sr.right() - 16.0_f32);

            // Gate lead & insulated gate bar.
            painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(gate_x, cy)], stroke);
            painter.line_segment(
                [Pos2::new(gate_x, cy - bar_h), Pos2::new(gate_x, cy + bar_h)],
                Stroke::new(w * 1.15_f32, color),
            );
            // 3-segment broken MOSFET channel bar.
            for seg in [-1.0_f32, 0.0_f32, 1.0_f32] {
                let sy = cy + seg * bar_h * 0.68_f32;
                let half_seg = bar_h * 0.22_f32;
                painter.line_segment(
                    [Pos2::new(chan_x, sy - half_seg), Pos2::new(chan_x, sy + half_seg)],
                    Stroke::new(w * 1.35_f32, color),
                );
            }
            // Drain (top) and Source (bottom) leads.
            let d_y = cy - bar_h * 0.68_f32;
            let s_y = cy + bar_h * 0.68_f32;
            painter.line_segment([Pos2::new(chan_x, d_y), Pos2::new(drain_x, d_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, d_y), Pos2::new(drain_x, sr.top())], stroke);
            painter.line_segment([Pos2::new(chan_x, s_y), Pos2::new(drain_x, s_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, s_y), Pos2::new(drain_x, sr.bottom())], stroke);
            // Center body arrow (NMOS points into channel, PMOS points out of channel).
            painter.line_segment([Pos2::new(chan_x, cy), Pos2::new(drain_x, cy)], stroke);
            let arrow_len = (r * 0.30_f32).clamp(4.5_f32, 8.5_f32);
            if is_pmos {
                paint_arrowhead(
                    painter,
                    Pos2::new(drain_x - r * 0.12_f32, cy),
                    Vec2::new(1.0, 0.0),
                    arrow_len,
                    color,
                );
            } else {
                paint_arrowhead(
                    painter,
                    Pos2::new(chan_x + r * 0.08_f32, cy),
                    Vec2::new(-1.0, 0.0),
                    arrow_len,
                    color,
                );
            }
            if placed.pins.len() >= 4 {
                painter.line_segment([Pos2::new(drain_x, cy), Pos2::new(sr.right(), cy)], stroke);
            }
        }
        ComponentKind::Jfet { is_pjfet } => {
            let r = (sr.width().min(sr.height()) * 0.34_f32).max(12.0_f32);
            let chan_x = cx - r * 0.16_f32;
            let bar_h = r * 0.68_f32;
            let drain_x = placed
                .pins
                .first()
                .map(|pp| to_screen(pp.pos).x)
                .unwrap_or(sr.right() - 16.0_f32);
            painter.line_segment([Pos2::new(sr.left(), cy), Pos2::new(chan_x, cy)], stroke);
            let arr_len = (r * 0.30_f32).clamp(4.5_f32, 8.5_f32);
            if is_pjfet {
                paint_arrowhead(
                    painter,
                    Pos2::new(sr.left() + (chan_x - sr.left()) * 0.45_f32, cy),
                    Vec2::new(-1.0, 0.0),
                    arr_len,
                    color,
                );
            } else {
                paint_arrowhead(
                    painter,
                    Pos2::new(chan_x - 2.0_f32, cy),
                    Vec2::new(1.0, 0.0),
                    arr_len,
                    color,
                );
            }
            painter.line_segment(
                [Pos2::new(chan_x, cy - bar_h), Pos2::new(chan_x, cy + bar_h)],
                Stroke::new(w * 1.4_f32, color),
            );
            let d_y = cy - bar_h * 0.70_f32;
            let s_y = cy + bar_h * 0.70_f32;
            painter.line_segment([Pos2::new(chan_x, d_y), Pos2::new(drain_x, d_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, d_y), Pos2::new(drain_x, sr.top())], stroke);
            painter.line_segment([Pos2::new(chan_x, s_y), Pos2::new(drain_x, s_y)], stroke);
            painter.line_segment([Pos2::new(drain_x, s_y), Pos2::new(drain_x, sr.bottom())], stroke);
        }
        ComponentKind::ControlledVoltage { .. } | ComponentKind::ControlledCurrent { .. } => {
            let rx = sr.width() * 0.24_f32;
            let ry = sr.height() * 0.32_f32;
            let diamond = vec![
                Pos2::new(cx, cy - ry),
                Pos2::new(cx + rx, cy),
                Pos2::new(cx, cy + ry),
                Pos2::new(cx - rx, cy),
            ];
            painter.add(Shape::convex_polygon(
                diamond,
                p.panel.lerp_to_gamma(p.purple, if dark { 0.18 } else { 0.10 }),
                stroke,
            ));
            for pp in &placed.pins {
                let sp = to_screen(pp.pos);
                let target = match pp.side {
                    PinSide::Left => Pos2::new(cx - rx * 0.7_f32, sp.y),
                    PinSide::Right => Pos2::new(cx + rx * 0.7_f32, sp.y),
                    PinSide::Top => Pos2::new(cx, cy - ry),
                    PinSide::Bottom => Pos2::new(cx, cy + ry),
                };
                painter.line_segment([sp, target], stroke);
            }
            if matches!(comp.kind, ComponentKind::ControlledVoltage { .. }) {
                let m = ry * 0.22_f32;
                painter.line_segment(
                    [Pos2::new(cx - m, cy - m), Pos2::new(cx + m, cy - m)],
                    Stroke::new(w * 0.9_f32, color),
                );
                painter.line_segment(
                    [Pos2::new(cx, cy - 2.0_f32 * m), Pos2::new(cx, cy)],
                    Stroke::new(w * 0.9_f32, color),
                );
                painter.line_segment(
                    [Pos2::new(cx - m, cy + m * 1.1_f32), Pos2::new(cx + m, cy + m * 1.1_f32)],
                    Stroke::new(w * 0.9_f32, color),
                );
            } else {
                let top = Pos2::new(cx, cy - ry * 0.48_f32);
                let bot = Pos2::new(cx, cy + ry * 0.48_f32);
                painter.line_segment([top, bot], Stroke::new(w * 0.95_f32, color));
                paint_arrowhead(painter, bot, Vec2::new(0.0, 1.0), ry * 0.34_f32, color);
            }
        }
        ComponentKind::Switch { .. } => {
            let left_contact = Pos2::new(cx - sr.width() * 0.16_f32, cy);
            let right_contact = Pos2::new(cx + sr.width() * 0.16_f32, cy);
            let cr = (3.5_f32 * scale_sqrt).clamp(2.4_f32, 5.0_f32);
            painter.circle_stroke(left_contact, cr, stroke);
            painter.circle_stroke(right_contact, cr, stroke);
            // Open switch lever.
            painter.line_segment(
                [
                    left_contact + Vec2::new(cr, 0.0),
                    Pos2::new(right_contact.x - cr * 0.5_f32, cy - sr.height() * 0.24_f32),
                ],
                Stroke::new(w * 1.2_f32, color),
            );
            for pp in &placed.pins {
                let sp = to_screen(pp.pos);
                let dst = if pp.side == PinSide::Left {
                    left_contact
                } else {
                    right_contact
                };
                painter.line_segment([sp, dst], Stroke::new(w * 0.85_f32, color));
            }
        }
        ComponentKind::Subcircuit => {
            // IC package header bar + pin-1 orientation notch + pin labels.
            let hdr_h = (22.0_f32 * scale).clamp(12.0_f32, 28.0_f32);
            let hdr_rect = Rect::from_min_size(sr.min, Vec2::new(sr.width(), hdr_h));
            let hdr_fill = p.panel.lerp_to_gamma(
                p.accent,
                if dimmed {
                    0.06_f32
                } else if dark {
                    0.22_f32
                } else {
                    0.15_f32
                },
            );
            painter.rect_filled(
                hdr_rect,
                CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 0,
                    se: 0,
                },
                hdr_fill,
            );
            painter.line_segment(
                [
                    Pos2::new(sr.left(), hdr_rect.bottom()),
                    Pos2::new(sr.right(), hdr_rect.bottom()),
                ],
                Stroke::new(0.85_f32, p.border),
            );
            // IC top-center notch semicircle.
            let nr = (4.5_f32 * scale).clamp(2.5_f32, 7.0_f32);
            painter.circle_stroke(Pos2::new(cx, sr.top()), nr, Stroke::new(1.0_f32, color));

            if scale >= 0.40_f32 {
                let clip = hdr_rect.shrink(3.0_f32).intersect(painter.clip_rect());
                if clip.is_positive() {
                    let hdr_fg = p.ink_on(text_color, hdr_fill);
                    let g = galleys.layout_mono(
                        painter,
                        &placed.subckt_header,
                        (10.5_f32 * scale).clamp(7.0_f32, 14.0_f32),
                    );
                    painter.with_clip_rect(clip).galley(
                        Pos2::new(
                            hdr_rect.center().x - g.size().x * 0.5_f32,
                            hdr_rect.center().y - g.size().y * 0.5_f32,
                        ),
                        g,
                        hdr_fg,
                    );
                }
            }
            if scale >= 0.50_f32 {
                let pin_sz = (9.0_f32 * scale).clamp(6.5_f32, 12.0_f32);
                let pin_fg = if dimmed {
                    p.muted_subtle()
                } else {
                    p.muted
                };
                let pin_label_cull = painter.clip_rect().expand(72.0_f32);
                for pp in &placed.pins {
                    let Some(pin) = comp.pins.get(pp.pin_idx) else {
                        continue;
                    };
                    let sp = to_screen(pp.pos);
                    if !pin_label_cull.contains(sp) {
                        continue;
                    }
                    let label = truncate_chars_cow(&pin.pin_label, 8);
                    let g = galleys.layout_mono(painter, &label, pin_sz);
                    let pos = match pp.side {
                        PinSide::Left => {
                            Pos2::new(sp.x + 5.0_f32, sp.y - g.size().y * 0.5_f32)
                        }
                        PinSide::Right => {
                            Pos2::new(sp.x - g.size().x - 5.0_f32, sp.y - g.size().y * 0.5_f32)
                        }
                        PinSide::Top => {
                            Pos2::new(sp.x - g.size().x * 0.5_f32, sp.y + 3.0_f32)
                        }
                        PinSide::Bottom => {
                            Pos2::new(sp.x - g.size().x * 0.5_f32, sp.y - g.size().y - 3.0_f32)
                        }
                    };
                    painter.galley(pos, g, pin_fg);
                }
            }
        }
    }
}

pub(super) fn paint_gnd_symbol(
    painter: &egui::Painter,
    tip: Pos2,
    scale: f32,
    color: Color32,
    stroke_w: f32,
) {
    let s = Stroke::new(stroke_w, color);
    let w1 = (9.0_f32 * scale).clamp(5.0_f32, 16.0_f32);
    let w2 = w1 * 0.62_f32;
    let w3 = w1 * 0.28_f32;
    let dy = (3.8_f32 * scale).clamp(2.2_f32, 6.5_f32);
    painter.line_segment([Pos2::new(tip.x - w1, tip.y), Pos2::new(tip.x + w1, tip.y)], s);
    painter.line_segment(
        [Pos2::new(tip.x - w2, tip.y + dy), Pos2::new(tip.x + w2, tip.y + dy)],
        s,
    );
    painter.line_segment(
        [
            Pos2::new(tip.x - w3, tip.y + dy * 2.0_f32),
            Pos2::new(tip.x + w3, tip.y + dy * 2.0_f32),
        ],
        s,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_supply_symbol(
    painter: &egui::Painter,
    galleys: &mut SpiceGalleyCache,
    tip: Pos2,
    name: &str,
    scale: f32,
    scale_sqrt: f32,
    color: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let w = (8.0_f32 * scale).clamp(4.5_f32, 14.0_f32);
    painter.line_segment(
        [Pos2::new(tip.x - w, tip.y), Pos2::new(tip.x + w, tip.y)],
        Stroke::new((2.0_f32 * scale_sqrt).clamp(1.4_f32, 3.0_f32), color),
    );
    if scale >= 0.45_f32 {
        paint_net_pill(
            painter,
            galleys,
            Pos2::new(tip.x, tip.y - (10.0_f32 * scale).clamp(7.0_f32, 14.0_f32)),
            name,
            color,
            p,
            dark,
            scale_sqrt,
            false,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_net_pill(
    painter: &egui::Painter,
    galleys: &mut SpiceGalleyCache,
    center: Pos2,
    text: &str,
    color: Color32,
    p: theme::Palette,
    dark: bool,
    scale_sqrt: f32,
    emphasized: bool,
) {
    let font_sz = (9.5_f32 * scale_sqrt).clamp(7.5_f32, 12.5_f32);
    let label = truncate_chars_cow(text, 18);
    let galley = galleys.layout_mono(painter, &label, font_sz);
    let pad = Vec2::new(8.0_f32, 3.0_f32);
    let pill = Rect::from_center_size(center, galley.size() + pad);
    if !pill.intersects(painter.clip_rect()) {
        return;
    }
    let bg = if emphasized {
        p.panel.lerp_to_gamma(color, if dark { 0.30 } else { 0.20 })
    } else {
        floating_glass_bg(p, dark)
    };
    let fg = p.ink_on(color, bg);
    painter.rect_filled(pill, 4, bg);
    painter.rect_stroke(
        pill,
        4,
        Stroke::new(if emphasized { 1.1_f32 } else { 0.7_f32 }, color.gamma_multiply(0.65_f32)),
        StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(
            pill.left() + pad.x * 0.5_f32,
            pill.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        fg,
    );
}

fn inductor_horiz_arc_unit() -> &'static [(f32, f32); 9] {
    static TABLE: OnceLock<[(f32, f32); 9]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|step| {
            let ang = PI - (step as f32 / 8.0_f32) * PI;
            (ang.cos(), ang.sin())
        })
    })
}

fn inductor_vert_arc_unit() -> &'static [(f32, f32); 9] {
    static TABLE: OnceLock<[(f32, f32); 9]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|step| {
            let ang = -PI * 0.5_f32 + (step as f32 / 8.0_f32) * PI;
            (ang.cos(), ang.sin())
        })
    })
}

fn sine_source_unit() -> &'static [(f32, f32); 17] {
    static TABLE: OnceLock<[(f32, f32); 17]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let frac = i as f32 / 16.0_f32;
            let t = frac * 2.0_f32 * PI;
            (-0.55_f32 + frac * 1.1_f32, t.sin() * 0.34_f32)
        })
    })
}

pub(super) fn paint_arrowhead(
    painter: &egui::Painter,
    tip: Pos2,
    dir: Vec2,
    len: f32,
    color: Color32,
) {
    if dir.length_sq() < 1e-6_f32 {
        return;
    }
    let u = dir.normalized();
    let perp = Vec2::new(-u.y, u.x);
    let base = tip - u * len;
    let wing = perp * (len * 0.42_f32);
    painter.add(Shape::convex_polygon(
        vec![tip, base + wing, base - wing],
        color,
        Stroke::NONE,
    ));
}

pub(super) fn floating_glass_bg(p: theme::Palette, dark: bool) -> Color32 {
    if dark {
        Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), 238)
    } else {
        Color32::from_rgba_unmultiplied(p.panel.r(), p.panel.g(), p.panel.b(), 244)
    }
}
