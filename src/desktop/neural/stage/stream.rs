//! Living Mind Stream Theater & real-time neural cadence instruments.
//! Every waveform bar, throughput readout, phase indicator, streaming token,
//! VAD weather micro-gauge, and inner-stance quote is driven strictly from
//! live runtime telemetry in `StageModel` and `neural::live::Progress`.
//! Stays at 0.0 Hz when no persona is live or settling from an active stream.
use super::super::{widgets, TEAL};
use super::{
    clock,
    model::{clip, DriveChip, NowState, PersonaNow, StageModel},
    state_color, Actions, Focus, View,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect,
    RichText, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetText,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{SystemTime, UNIX_EPOCH},
};

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
pub(crate) const WAVE_SAMPLES: usize = 28;
const SAMPLE_INTERVAL_SECS: f64 = 0.5_f64;
const DECAY_WINDOW_SECS: f64 = 1.6_f64;

/// Discrete real-time execution phase for an active persona turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MindPhase {
    Appraising,
    Reasoning,
    Tool,
    Composing,
}

impl MindPhase {
    const ALL: [Self; 4] = [
        Self::Appraising,
        Self::Reasoning,
        Self::Tool,
        Self::Composing,
    ];

    /// Derive the active phase strictly from real runtime fields on `PersonaNow`.
    pub(crate) fn from_persona(person: &PersonaNow) -> Option<Self> {
        if person.state == NowState::Acting
            || person.call_stage == "tool"
            || person.tool.is_some()
        {
            Some(Self::Tool)
        } else if person.state == NowState::Thinking {
            if person.live_draft.is_some() {
                Some(Self::Composing)
            } else if person.call_stage == "appraisal" {
                Some(Self::Appraising)
            } else {
                Some(Self::Reasoning)
            }
        } else {
            None
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Appraising => "Appraising",
            Self::Reasoning => "Reasoning",
            Self::Tool => "Tool",
            Self::Composing => "Composing",
        }
    }

    fn short_label(self) -> &'static str {
        match self {
            Self::Appraising => "Appraise",
            Self::Reasoning => "Reason",
            Self::Tool => "Tool",
            Self::Composing => "Compose",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Appraising => 0,
            Self::Reasoning => 1,
            Self::Tool => 2,
            Self::Composing => 3,
        }
    }
}

/// Per-persona rolling ring buffer of real `stream_bytes` velocity samples.
#[derive(Clone, Debug, Default)]
pub(crate) struct PersonaStreamTrace {
    call_id: Option<String>,
    last_bytes: u64,
    last_sample_t: f64,
    last_byte_arrival_t: f64,
    last_active_t: f64,
    was_live: bool,
    /// Smoothed real bytes/sec throughput observed for the active call.
    pub bytes_per_sec: f32,
    samples: VecDeque<f32>,
    window_peak: f32,
}

impl PersonaStreamTrace {
    pub(crate) fn samples(&self) -> &VecDeque<f32> {
        &self.samples
    }

    pub(crate) fn window_peak(&self) -> f32 {
        self.window_peak
    }

    pub(crate) fn recently_received(&self, ui_time: f64) -> bool {
        self.last_byte_arrival_t > 0.0_f64
            && ui_time >= self.last_byte_arrival_t
            && (ui_time - self.last_byte_arrival_t) < 1.25_f64
    }

    fn push_sample(&mut self, value: f32) {
        let clamped = if value.is_finite() && value > 0.0_f32 {
            value
        } else {
            0.0_f32
        };
        if self.samples.len() >= WAVE_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(clamped);
        self.window_peak = self
            .samples
            .iter()
            .copied()
            .fold(0.0_f32, f32::max);
    }
}

/// Persistent Stage state for the Living Mind Stream Theater & real-time telemetry.
#[derive(Default)]
pub(crate) struct StreamMonitorState {
    /// Whether the docked Living Mind Theater band is open above the timeline.
    pub open: bool,
    /// Compact (`196px`) vs expanded Theater (`340px`) docked height preset.
    pub theater_expanded: bool,
    /// Optionally restrict the Theater gallery to actively working personas.
    pub filter_live_only: bool,
    last_generation: u64,
    personas: BTreeMap<String, PersonaStreamTrace>,
}

impl StreamMonitorState {
    /// Sample real `stream_bytes` progression for every persona in `model`.
    /// Performs zero work on completely static idle workspaces.
    pub(crate) fn record_sample(&mut self, model: &StageModel, ui_time: f64) {
        let gen_changed = model.generation != self.last_generation;
        let any_live = model.personas.iter().any(|p| p.state.is_live());
        let any_decaying = self.personas.values().any(|t| {
            t.was_live
                || (t.last_active_t > 0.0_f64
                    && ui_time >= t.last_active_t
                    && (ui_time - t.last_active_t) < DECAY_WINDOW_SECS)
        });
        if !gen_changed && !any_live && !any_decaying {
            return;
        }

        for person in &model.personas {
            let trace = self.personas.entry(person.id.clone()).or_default();
            if person.call_id != trace.call_id {
                trace.call_id = person.call_id.clone();
                trace.last_bytes = person.stream_bytes;
                trace.last_sample_t = ui_time;
                trace.bytes_per_sec = 0.0_f32;
                if person.state.is_live() {
                    trace.last_active_t = ui_time;
                }
            }

            if person.state.is_live() {
                trace.was_live = true;
                trace.last_active_t = ui_time;
                if person.stream_bytes > trace.last_bytes {
                    let delta = (person.stream_bytes - trace.last_bytes) as f32;
                    let dt = (ui_time - trace.last_sample_t).max(0.12_f64) as f32;
                    let rate = delta / dt;
                    trace.push_sample(rate);
                    trace.bytes_per_sec = if trace.bytes_per_sec <= 0.5_f32 {
                        rate
                    } else {
                        trace.bytes_per_sec * 0.42_f32 + rate * 0.58_f32
                    };
                    trace.last_bytes = person.stream_bytes;
                    trace.last_sample_t = ui_time;
                    trace.last_byte_arrival_t = ui_time;
                } else if person.stream_bytes < trace.last_bytes {
                    trace.last_bytes = person.stream_bytes;
                    trace.last_sample_t = ui_time;
                    trace.bytes_per_sec = 0.0_f32;
                } else if trace.last_sample_t <= 0.0_f64 {
                    trace.last_sample_t = ui_time;
                } else if (ui_time - trace.last_sample_t) >= SAMPLE_INTERVAL_SECS {
                    trace.push_sample(0.0_f32);
                    trace.bytes_per_sec *= 0.62_f32;
                    if trace.bytes_per_sec < 1.0_f32 {
                        trace.bytes_per_sec = 0.0_f32;
                    }
                    trace.last_sample_t = ui_time;
                }
            } else {
                if trace.was_live {
                    trace.was_live = false;
                    trace.last_active_t = ui_time;
                    trace.bytes_per_sec = 0.0_f32;
                    trace.push_sample(0.0_f32);
                } else if trace.last_active_t > 0.0_f64
                    && (ui_time - trace.last_active_t) < DECAY_WINDOW_SECS
                    && (ui_time - trace.last_sample_t) >= SAMPLE_INTERVAL_SECS
                {
                    trace.push_sample(0.0_f32);
                    trace.last_sample_t = ui_time;
                }
                trace.bytes_per_sec = 0.0_f32;
            }
        }

        if gen_changed {
            let valid: BTreeSet<&str> = model.personas.iter().map(|p| p.id.as_str()).collect();
            self.personas.retain(|id, _| valid.contains(id.as_str()));
            self.last_generation = model.generation;
        }
    }

    /// True ONLY while at least one persona is live or within a brief settling decay
    /// immediately after a stream completes. Strictly `false` when idle (0.0 Hz).
    pub(crate) fn is_animating(&self, model: &StageModel, ui_time: f64) -> bool {
        if model.personas.iter().any(|p| p.state.is_live()) {
            return true;
        }
        self.personas.values().any(|t| {
            t.last_active_t > 0.0_f64
                && ui_time >= t.last_active_t
                && (ui_time - t.last_active_t) < DECAY_WINDOW_SECS
        })
    }

    pub(crate) fn trace(&self, id: &str) -> Option<&PersonaStreamTrace> {
        self.personas.get(id)
    }

    pub(crate) fn total_bytes_per_sec(&self, model: &StageModel) -> f32 {
        model
            .personas
            .iter()
            .filter(|p| p.state.is_live())
            .filter_map(|p| self.personas.get(&p.id))
            .map(|t| t.bytes_per_sec)
            .sum()
    }

    pub(crate) fn live_count(model: &StageModel) -> usize {
        model.personas.iter().filter(|p| p.state.is_live()).count()
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub(crate) fn format_rate(bps: f32) -> String {
    if !bps.is_finite() || bps < 1.0_f32 {
        "0 B/s".to_owned()
    } else if bps >= 1024.0_f32 {
        format!("{:.1} KB/s", bps / 1024.0_f32)
    } else {
        format!("{:.0} B/s", bps)
    }
}

pub(crate) fn format_elapsed(started_at: Option<i64>) -> Option<String> {
    let start = started_at.filter(|&ts| ts > 0)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let secs = (now - start).max(0);
    if secs >= 3600 {
        Some(format!(
            "{}:{:02}:{:02}",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60
        ))
    } else {
        Some(format!("{:02}:{:02}", secs / 60, secs % 60))
    }
}

pub(crate) fn throughput_summary(
    person: &PersonaNow,
    trace: Option<&PersonaStreamTrace>,
) -> Option<String> {
    let bps = trace.map_or(0.0_f32, |t| t.bytes_per_sec);
    if person.stream_bytes > 0 && bps >= 1.0_f32 {
        Some(format!(
            "{} · {}",
            format_bytes(person.stream_bytes),
            format_rate(bps)
        ))
    } else if person.stream_bytes > 0 {
        Some(format_bytes(person.stream_bytes))
    } else {
        None
    }
}

pub(crate) fn phosphor_caret_color(hue: Color32, time: f64, p: theme::Palette) -> Color32 {
    let breath = 0.35_f32 + 0.65_f32 * (((time * 4.6_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
    p.ink(hue).gamma_multiply(breath)
}

fn phase_seed(id: &str) -> f64 {
    let mut h = 0u64;
    for b in id.bytes() {
        h = h.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    (h % 1000) as f64 / 1000.0_f64 * std::f64::consts::TAU
}

// ---------------------------------------------------------------------------
// Shared real-time neural instruments (used by Theater, Canvas, Focus Drawer)
// ---------------------------------------------------------------------------

/// 4-Stage Mind Phase Stepper (`Appraising → Reasoning → Tool → Composing`)
/// with subtle connecting hairlines and a glowing active phase pill.
pub(crate) fn paint_phase_stepper(
    ui: &mut Ui,
    person: &PersonaNow,
    hue: Color32,
    time: f64,
    p: theme::Palette,
    dark: bool,
) {
    let avail_w = ui.available_width().max(120.0_f32);
    let compact = avail_w < 318.0_f32;
    let ultra_compact = avail_w < 216.0_f32;
    let active = MindPhase::from_persona(person);
    let active_idx = active.map(MindPhase::index);
    let ink = p.ink(hue);

    if ultra_compact {
        let (rect, _) = ui.allocate_exact_size(vec2(avail_w, 19.0_f32), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect.expand(1.0_f32));
        let cy = rect.center().y;
        let mut x = rect.left() + 4.0_f32;
        for (i, phase) in MindPhase::ALL.iter().enumerate() {
            let is_active = active_idx == Some(i);
            let is_past = active_idx.is_some_and(|a| i < a);
            if i > 0 {
                let line_col = if is_active || is_past {
                    ink.gamma_multiply(0.45_f32)
                } else {
                    p.hairline
                };
                painter.line_segment(
                    [pos2(x, cy), pos2(x + 8.0_f32, cy)],
                    Stroke::new(1.0_f32, line_col),
                );
                x += 8.0_f32;
            }
            if is_active {
                let fill = p.wash(hue);
                let pill_ink = p.ink_on(hue, fill);
                let g = WidgetText::from(
                    RichText::new(phase.short_label())
                        .monospace()
                        .size(9.5_f32)
                        .strong()
                        .color(pill_ink),
                )
                .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
                let pw = g.size().x + 14.0_f32;
                let ph = 16.0_f32;
                let pr = Rect::from_min_size(pos2(x, cy - ph * 0.5_f32), vec2(pw, ph));
                painter.rect(
                    pr,
                    CornerRadius::same(8),
                    fill,
                    Stroke::new(0.85_f32, p.border_for(hue)),
                    StrokeKind::Inside,
                );
                let breath =
                    0.55_f32 + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                painter.circle_filled(
                    pos2(pr.left() + 6.5_f32, cy),
                    2.2_f32,
                    pill_ink.gamma_multiply(breath),
                );
                painter.galley(
                    pos2(pr.left() + 11.0_f32, cy - g.size().y * 0.5_f32),
                    g,
                    pill_ink,
                );
                x += pw + 2.0_f32;
            } else {
                let c = pos2(x + 3.0_f32, cy);
                if is_past {
                    painter.circle_filled(c, 2.3_f32, ink.gamma_multiply(0.55_f32));
                } else {
                    painter.circle_stroke(c, 2.3_f32, Stroke::new(0.9_f32, p.muted.gamma_multiply(0.5_f32)));
                }
                x += 7.0_f32;
            }
        }
        return;
    }

    let labels: [&str; 4] = MindPhase::ALL.map(|ph| {
        if compact {
            ph.short_label()
        } else {
            ph.label()
        }
    });
    let font_sz = if compact { 9.5_f32 } else { 10.0_f32 };
    let galleys: Vec<_> = MindPhase::ALL
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let is_active = active_idx == Some(i);
            let mut rt = RichText::new(labels[i]).monospace().size(font_sz);
            if is_active {
                rt = rt.strong();
            }
            WidgetText::from(rt).into_galley(
                ui,
                Some(TextWrapMode::Extend),
                f32::INFINITY,
                TextStyle::Small,
            )
        })
        .collect();

    let node_widths: Vec<f32> = galleys
        .iter()
        .enumerate()
        .map(|(i, g)| {
            if active_idx == Some(i) {
                g.size().x + 18.0_f32
            } else {
                g.size().x + 11.0_f32
            }
        })
        .collect();
    let total_nodes_w: f32 = node_widths.iter().sum();
    let conn_w = ((avail_w - total_nodes_w) / 3.0_f32).clamp(6.0_f32, 26.0_f32);
    let used_w = (total_nodes_w + conn_w * 3.0_f32).min(avail_w);

    let (rect, _) = ui.allocate_exact_size(vec2(used_w, 20.0_f32), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect.expand(1.0_f32));
    let cy = rect.center().y;
    let mut x = rect.left();

    for (i, galley) in galleys.into_iter().enumerate() {
        let is_active = active_idx == Some(i);
        let is_past = active_idx.is_some_and(|a| i < a);
        let w = node_widths[i];

        if i > 0 {
            let line_col = if is_active || is_past {
                ink.gamma_multiply(if dark { 0.50_f32 } else { 0.44_f32 })
            } else {
                p.hairline
            };
            painter.line_segment(
                [pos2(x + 2.0_f32, cy), pos2(x + conn_w - 2.0_f32, cy)],
                Stroke::new(1.0_f32, line_col),
            );
            x += conn_w;
        }

        let gsz = galley.size();
        if is_active {
            let fill = p.wash(hue);
            let pill_ink = p.ink_on(hue, fill);
            let pr = Rect::from_min_size(pos2(x, cy - 8.5_f32), vec2(w, 17.0_f32));
            let breath =
                0.55_f32 + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
            painter.rect_filled(pr, CornerRadius::same(8), fill);
            painter.rect_stroke(
                pr,
                CornerRadius::same(8),
                Stroke::new(0.9_f32, p.border_for(hue)),
                StrokeKind::Inside,
            );
            let dc = pos2(pr.left() + 7.0_f32, cy);
            painter.circle_filled(dc, 3.8_f32, pill_ink.gamma_multiply(0.24_f32 * breath));
            painter.circle_filled(dc, 2.2_f32, pill_ink);
            painter.galley(
                pos2(pr.left() + 12.5_f32, cy - gsz.y * 0.5_f32),
                galley,
                pill_ink,
            );
        } else {
            let dc = pos2(x + 3.5_f32, cy);
            let text_col = if is_past {
                p.muted.lerp_to_gamma(ink, 0.35_f32)
            } else {
                p.muted.gamma_multiply(if active.is_some() { 0.68_f32 } else { 0.58_f32 })
            };
            if is_past {
                painter.circle_filled(dc, 2.3_f32, ink.gamma_multiply(0.60_f32));
            } else {
                painter.circle_stroke(dc, 2.2_f32, Stroke::new(0.85_f32, text_col));
            }
            painter.galley(pos2(x + 9.0_f32, cy - gsz.y * 0.5_f32), galley, text_col);
        }
        x += w;
    }
}

/// 28-bar Real-Time Neural Cadence Waveform painted from real `stream_bytes`
/// velocity deltas. Calms to a minimal horizontal carrier line when active
/// without token bytes, and rests still at 0 Hz when idle.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_cadence_wave(
    ui: &mut Ui,
    trace: Option<&PersonaStreamTrace>,
    person: &PersonaNow,
    hue: Color32,
    time: f64,
    width: f32,
    height: f32,
    p: theme::Palette,
    dark: bool,
) {
    let w = width.max(64.0_f32);
    let h = height.max(14.0_f32);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter().with_clip_rect(rect);
    let well_fill = if dark { p.plinth } else { p.field };
    painter.rect(
        rect,
        CornerRadius::same(5),
        well_fill,
        Stroke::new(0.75_f32, p.hairline),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(vec2(5.0_f32, 3.0_f32));
    let cy = inner.center().y;
    let ink = p.ink(hue);

    // Subtle calibration baseline across center of aperture
    painter.line_segment(
        [pos2(inner.left(), cy), pos2(inner.right(), cy)],
        Stroke::new(0.65_f32, p.hairline.gamma_multiply(0.85_f32)),
    );

    let has_real_flow = trace.is_some_and(|t| t.window_peak() > 0.5_f32);
    if let Some(tr) = trace.filter(|_| has_real_flow) {
        let samples = tr.samples();
        let norm_peak = tr.window_peak().max(140.0_f32);
        let slot_w = inner.width() / WAVE_SAMPLES as f32;
        let bar_w = (slot_w - 1.6_f32).clamp(1.6_f32, 4.2_f32);
        let max_half_h = (inner.height() * 0.5_f32).max(2.0_f32);
        let offset = WAVE_SAMPLES.saturating_sub(samples.len());
        let recently_active = person.state.is_live() && tr.recently_received(time);
        let live_pulse = if recently_active {
            0.90_f32 + 0.14_f32 * ((time * 6.0_f64).sin() as f32)
        } else {
            1.0_f32
        };

        for slot in 0..WAVE_SAMPLES {
            let x_center = inner.left() + (slot as f32 + 0.5_f32) * slot_w;
            let val = if slot >= offset {
                samples.get(slot - offset).copied().unwrap_or(0.0_f32)
            } else {
                0.0_f32
            };
            let age_t = (slot as f32) / ((WAVE_SAMPLES - 1).max(1) as f32);
            if val <= 0.5_f32 {
                let tick_col = p.muted.gamma_multiply(0.16_f32 + 0.12_f32 * age_t);
                painter.rect_filled(
                    Rect::from_center_size(pos2(x_center, cy), vec2(bar_w * 0.7_f32, 1.4_f32)),
                    CornerRadius::same(1),
                    tick_col,
                );
                continue;
            }
            let norm = (val / norm_peak).clamp(0.0_f32, 1.0_f32).powf(0.68_f32);
            let is_tip = slot == WAVE_SAMPLES - 1;
            let boost = if is_tip { live_pulse } else { 1.0_f32 };
            let half_h = (1.6_f32 + (max_half_h - 1.6_f32) * norm * boost).min(max_half_h);
            let alpha = (0.36_f32 + 0.62_f32 * age_t)
                * if person.state.is_live() { 1.0_f32 } else { 0.55_f32 };
            let bar_col = ink.gamma_multiply(alpha);
            let bar_rect = Rect::from_center_size(
                pos2(x_center, cy),
                vec2(bar_w, half_h * 2.0_f32),
            );
            if is_tip && recently_active {
                painter.rect_filled(
                    bar_rect.expand2(vec2(1.5_f32, 1.5_f32)),
                    CornerRadius::same(2),
                    ink.gamma_multiply(0.22_f32),
                );
            }
            painter.rect_filled(bar_rect, CornerRadius::same(2), bar_col);
        }
    } else if person.state.is_live() {
        // Honest minimal horizontal carrier pulse while active before bytes stream (e.g. TTFT / tool)
        let phase = phase_seed(&person.id);
        let pos_t = ((time * 1.45_f64 + phase).sin() as f32) * 0.5_f32 + 0.5_f32;
        let x = inner.left() + 4.0_f32 + (inner.width() - 8.0_f32).max(0.0_f32) * pos_t;
        let glow_span = (inner.width() * 0.22_f32).clamp(14.0_f32, 42.0_f32);
        let x0 = (x - glow_span * 0.5_f32).max(inner.left());
        let x1 = (x + glow_span * 0.5_f32).min(inner.right());
        painter.line_segment(
            [pos2(x0, cy), pos2(x1, cy)],
            Stroke::new(2.0_f32, ink.gamma_multiply(if dark { 0.42_f32 } else { 0.36_f32 })),
        );
        painter.circle_filled(pos2(x, cy), 4.2_f32, ink.gamma_multiply(0.22_f32));
        painter.circle_filled(pos2(x, cy), 2.1_f32, ink);
    } else {
        // Resting instrument endpoints (0 Hz)
        let cap_col = p.muted.gamma_multiply(0.32_f32);
        painter.circle_filled(pos2(inner.left() + 1.5_f32, cy), 1.3_f32, cap_col);
        painter.circle_filled(pos2(inner.right() - 1.5_f32, cy), 1.3_f32, cap_col);
    }

    // Honest hover tooltip explaining exact telemetry
    let tip = if person.stream_bytes > 0 {
        let rate_str = trace
            .map(|t| t.bytes_per_sec)
            .filter(|&r| r >= 1.0_f32)
            .map(|r| format!(" · {}", format_rate(r)))
            .unwrap_or_default();
        let obs = person
            .stream_observed_at
            .map(|ts| format!("\nLast byte observed at {} UTC", clock(ts)))
            .unwrap_or_default();
        format!(
            "Real-time stream cadence · {} received{rate_str}{obs}",
            format_bytes(person.stream_bytes)
        )
    } else if person.state.is_live() {
        let phase_name = MindPhase::from_persona(person)
            .map(MindPhase::label)
            .unwrap_or("Active");
        format!("{phase_name} · awaiting streamed bytes")
    } else {
        "Stream idle".to_owned()
    };
    resp.on_hover_text(tip);
}

/// Compact 7-bar live neural cadence sparkline for active Persona cards on the Canvas.
pub(crate) fn paint_micro_cadence_spark(
    ui: &mut Ui,
    trace: Option<&PersonaStreamTrace>,
    person: &PersonaNow,
    hue: Color32,
    time: f64,
    p: theme::Palette,
    dark: bool,
) {
    const BARS: usize = 7;
    let (rect, _) = ui.allocate_exact_size(vec2(28.0_f32, 14.0_f32), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    let cy = rect.center().y;
    let ink = p.ink(hue);
    let slot_w = rect.width() / BARS as f32;
    let bar_w = 2.2_f32;
    let max_half_h = rect.height() * 0.44_f32;

    let has_flow = trace.is_some_and(|t| t.window_peak() > 0.5_f32);
    if let Some(tr) = trace.filter(|_| has_flow) {
        let samples = tr.samples();
        let peak = tr.window_peak().max(140.0_f32);
        let tail_start = samples.len().saturating_sub(BARS);
        let count = samples.len() - tail_start;
        let pad = BARS.saturating_sub(count);
        for i in 0..BARS {
            let x = rect.left() + (i as f32 + 0.5_f32) * slot_w;
            let v = if i >= pad {
                samples.get(tail_start + (i - pad)).copied().unwrap_or(0.0_f32)
            } else {
                0.0_f32
            };
            let norm = (v / peak).clamp(0.0_f32, 1.0_f32).powf(0.68_f32);
            let half_h = if v > 0.5_f32 {
                (1.6_f32 + (max_half_h - 1.6_f32) * norm).min(max_half_h)
            } else {
                1.0_f32
            };
            let alpha = if v > 0.5_f32 {
                0.42_f32 + 0.56_f32 * (i as f32 / (BARS - 1) as f32)
            } else {
                0.22_f32
            };
            painter.rect_filled(
                Rect::from_center_size(pos2(x, cy), vec2(bar_w, half_h * 2.0_f32)),
                CornerRadius::same(1),
                ink.gamma_multiply(alpha),
            );
        }
    } else if person.state.is_live() {
        let phase = phase_seed(&person.id);
        let active_pos = (((time * 2.1_f64 + phase).sin() * 0.5_f64 + 0.5_f64) * (BARS - 1) as f64) as f32;
        for i in 0..BARS {
            let x = rect.left() + (i as f32 + 0.5_f32) * slot_w;
            let dist = (i as f32 - active_pos).abs();
            let prox = (1.0_f32 - dist * 0.55_f32).clamp(0.0_f32, 1.0_f32);
            let half_h = 1.2_f32 + prox * 2.4_f32;
            let alpha = (0.22_f32 + prox * 0.72_f32) * if dark { 1.0_f32 } else { 0.90_f32 };
            painter.rect_filled(
                Rect::from_center_size(pos2(x, cy), vec2(bar_w, half_h * 2.0_f32)),
                CornerRadius::same(1),
                ink.gamma_multiply(alpha),
            );
        }
    }
}

/// Recessed reading well for live incoming streaming prose with stick-to-bottom
/// auto-scroll and an inline luminous breathing phosphor caret (`▍`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_streaming_draft_well(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    text: &str,
    truncated: bool,
    hue: Color32,
    time: f64,
    min_height: f32,
    max_height: f32,
    p: theme::Palette,
    dark: bool,
) {
    let well_fill = if dark { p.plinth } else { p.field };
    let border_col = p
        .border_for(hue)
        .gamma_multiply(if dark { 0.72_f32 } else { 0.65_f32 });
    let caret_col = phosphor_caret_color(hue, time, p);
    let badge_fill = p.wash(hue);
    let badge_ink = p.ink_on(hue, badge_fill);
    let well_margin = Margin::symmetric(9, 5);
    let outer_w = ui.available_width().max(120.0_f32);
    let inner_w = (outer_w - f32::from(well_margin.left + well_margin.right)).max(100.0_f32);
    let hdr_h = 15.0_f32;
    let hdr_gap = 3.0_f32;
    let chrome_h = f32::from(well_margin.top + well_margin.bottom) + hdr_h + hdr_gap;
    let max_scroll_h = (max_height - chrome_h).max(14.0_f32);
    let min_scroll_h = (min_height - chrome_h).clamp(0.0_f32, max_scroll_h);

    egui::Frame::new()
        .fill(well_fill)
        .stroke(Stroke::new(0.85_f32, border_col))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(well_margin)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = hdr_gap;
                ui.allocate_ui_with_layout(
                    vec2(inner_w, hdr_h),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                        let breath = 0.45_f32
                            + 0.55_f32 * (((time * 3.8_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                        let (dot_r, _) =
                            ui.allocate_exact_size(vec2(7.0_f32, 7.0_f32), Sense::hover());
                        ui.painter().circle_filled(
                            dot_r.center(),
                            3.6_f32,
                            badge_ink.gamma_multiply(0.24_f32 * breath),
                        );
                        ui.painter()
                            .circle_filled(dot_r.center(), 2.1_f32, badge_ink);
                        ui.label(
                            RichText::new("Streaming live")
                                .monospace()
                                .size(9.5_f32)
                                .strong()
                                .color(badge_ink),
                        );
                        if truncated {
                            ui.label(
                                RichText::new("· Excerpt")
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            )
                            .on_hover_text("Showing the beginning of the live reply draft.");
                        }
                    },
                );

                egui::ScrollArea::vertical()
                    .id_salt(id_salt)
                    .min_scrolled_height(min_scroll_h)
                    .max_height(max_scroll_h)
                    .auto_shrink([false, min_scroll_h <= 0.5_f32])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        let text_w = ui.available_width().max(100.0_f32);
                        ui.set_width(text_w);
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            text.trim_end(),
                            0.0_f32,
                            egui::TextFormat {
                                font_id: FontId::proportional(12.2_f32),
                                color: p.text,
                                ..Default::default()
                            },
                        );
                        job.append(
                            " ▍",
                            0.0_f32,
                            egui::TextFormat {
                                font_id: FontId::monospace(12.2_f32),
                                color: caret_col,
                                ..Default::default()
                            },
                        );
                        ui.add(egui::Label::new(job).wrap().selectable(true));
                    });
            });
        });
}

/// Crisp 1-line live streaming snippet pill with inline blinking phosphor caret (`▍`)
/// for active Persona cards on the Living Stage Canvas.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_live_snippet_line(
    ui: &mut Ui,
    text: &str,
    hue: Color32,
    time: f64,
    max_w: f32,
    p: theme::Palette,
    dark: bool,
) {
    let w = max_w.max(60.0_f32);
    let well_fill = if dark {
        p.plinth.lerp_to_gamma(hue, 0.05_f32)
    } else {
        p.field.lerp_to_gamma(hue, 0.04_f32)
    };
    let border = p.border_for(hue).gamma_multiply(0.65_f32);
    let caret_col = phosphor_caret_color(hue, time, p);
    let char_budget = ((w / 6.8_f32).floor() as usize).clamp(18, 72);
    let tail_snippet = live_tail_one_line(text, char_budget);

    let (rect, _) = ui.allocate_exact_size(vec2(w, 22.0_f32), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(
        rect,
        CornerRadius::same(5),
        well_fill,
        Stroke::new(0.75_f32, border),
        StrokeKind::Inside,
    );

    let mut job = egui::text::LayoutJob::default();
    job.append(
        &tail_snippet,
        0.0_f32,
        egui::TextFormat {
            font_id: FontId::proportional(11.5_f32),
            color: p.text,
            ..Default::default()
        },
    );
    job.append(
        " ▍",
        0.0_f32,
        egui::TextFormat {
            font_id: FontId::monospace(11.5_f32),
            color: caret_col,
            ..Default::default()
        },
    );
    let galley = painter.layout_job(job);
    let gsz = galley.size();
    let pad_x = 6.5_f32;
    let text_x = if gsz.x + pad_x * 2.0_f32 > rect.width() {
        rect.right() - pad_x - gsz.x
    } else {
        rect.left() + pad_x
    };
    painter.galley(
        pos2(text_x, rect.center().y - gsz.y * 0.5_f32),
        galley,
        p.text,
    );
}

fn live_tail_one_line(text: &str, max_chars: usize) -> String {
    let flat = clip(text, usize::MAX / 8);
    let total = flat.chars().count();
    if total <= max_chars {
        return flat;
    }
    let keep = max_chars.saturating_sub(2);
    let start = flat.char_indices().nth(total - keep).map_or(0, |(i, _)| i);
    let slice = &flat[start..];
    let clean = slice.split_once(' ').map_or(slice, |(_, rest)| rest);
    format!("…{clean}")
}

/// Active tool chip + chronological micro execution trail (`a › b › c`).
pub(crate) fn paint_tool_trail(
    ui: &mut Ui,
    active_tool: Option<&str>,
    recent_tools: &[String],
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let active = active_tool.map(str::trim).filter(|t| !t.is_empty());
    if active.is_none() && recent_tools.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0_f32, 3.0_f32);
        if let Some(tool) = active {
            let fill = widgets::dual_wash(p, dark, tone);
            let ink = p.ink_on(tone, fill);
            let label = format!("Running {}", clip(tool, 30));
            let g = WidgetText::from(RichText::new(label).monospace().size(9.5_f32).strong())
                .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            let sz = g.size();
            let (r, _) = ui.allocate_exact_size(vec2(sz.x + 12.0_f32, 16.0_f32), Sense::hover());
            ui.painter().rect(
                r,
                CornerRadius::same(7),
                fill,
                Stroke::new(0.75_f32, p.border_for(tone)),
                StrokeKind::Inside,
            );
            ui.painter().galley(
                pos2(r.center().x - sz.x * 0.5_f32, r.center().y - sz.y * 0.5_f32),
                g,
                ink,
            );
        }
        if !recent_tools.is_empty() {
            let trail = recent_tools.join(" › ");
            ui.add(
                egui::Label::new(
                    RichText::new(trail)
                        .monospace()
                        .size(9.5_f32)
                        .color(p.muted),
                )
                .truncate()
                .selectable(false),
            )
            .on_hover_text(format!("Recent tools: {}", recent_tools.join(" › ")));
        }
    });
}

// ---------------------------------------------------------------------------
// Docked Living Mind Stream Theater Panel
// ---------------------------------------------------------------------------

/// Paint the collapsible Living Mind Stream Theater docked above the Activity Timeline.
pub(super) fn show(
    ctx: &egui::Context,
    view: &View,
    state: &mut StreamMonitorState,
    focus: &mut Focus,
    _actions: &mut Actions,
) {
    if !state.open {
        return;
    }

    let dark = ctx.style().visuals.dark_mode;
    let p = theme::Palette::new(dark);
    let model = view.model;
    let scoped = scoped_personas(view);
    let live_n = scoped.iter().filter(|pr| pr.state.is_live()).count();
    let any_live = live_n > 0;
    let total_bps = state.total_bytes_per_sec(model);
    let time = if state.is_animating(model, ctx.input(|i| i.time)) {
        ctx.input(|i| i.time)
    } else {
        0.0_f64
    };

    let panel_id = if state.theater_expanded {
        "stage-mind-stream-theater"
    } else {
        "stage-mind-stream-compact"
    };
    let default_h = if state.theater_expanded {
        340.0_f32
    } else {
        218.0_f32
    };
    let bg = if any_live {
        p.panel
            .lerp_to_gamma(TEAL, if dark { 0.028_f32 } else { 0.018_f32 })
    } else {
        p.panel
    };

    let panel_resp = egui::TopBottomPanel::bottom(panel_id)
        .resizable(true)
        .default_height(default_h)
        .height_range(164.0_f32..=420.0_f32)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(bg)
                .inner_margin(Margin::symmetric(14, 7)),
        )
        .show(ctx, |ui| {
            // Theater header bar (fixed 21px height so left/right groups never expand vertically)
            let mut close_clicked = false;
            let hdr_bar_w = ui.available_width().max(160.0_f32);
            let hdr_bar_h = 21.0_f32;
            ui.allocate_ui_with_layout(
                vec2(hdr_bar_w, hdr_bar_h),
                egui::Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(hdr_bar_w);
                    ui.set_min_height(hdr_bar_h);
                    ui.set_max_height(hdr_bar_h);
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    let dot_col = if any_live {
                        let breath = 0.45_f32
                            + 0.55_f32 * (((time * 3.2_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                        p.ink_on(TEAL, bg).gamma_multiply(breath)
                    } else {
                        p.muted
                    };
                    let (dot_r, _) = ui.allocate_exact_size(vec2(8.0_f32, 8.0_f32), Sense::hover());
                    if any_live {
                        ui.painter().circle_filled(
                            dot_r.center(),
                            4.2_f32,
                            dot_col.gamma_multiply(0.24_f32),
                        );
                    }
                    ui.painter().circle_filled(dot_r.center(), 2.6_f32, dot_col);

                    ui.label(
                        RichText::new("LIVING MIND STREAM")
                            .monospace()
                            .size(10.0_f32)
                            .strong()
                            .extra_letter_spacing(1.1_f32)
                            .color(if any_live { p.ink_on(TEAL, bg) } else { p.muted }),
                    );

                    let status_meta = if live_n > 0 && total_bps >= 1.0_f32 {
                        format!("{live_n} live · {}", format_rate(total_bps))
                    } else if live_n > 0 {
                        format!("{live_n} live")
                    } else if scoped.len() == 1 {
                        "1 mind · quiet".to_owned()
                    } else {
                        format!("{} minds · quiet", scoped.len())
                    };
                    ui.label(
                        RichText::new(status_meta)
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    );

                    let rem_w = ui.available_width();
                    if rem_w > 4.0_f32 {
                        ui.allocate_ui_with_layout(
                            vec2(rem_w, hdr_bar_h),
                            egui::Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.set_width(rem_w);
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                let close_btn = egui::Button::new(
                                    RichText::new("×").size(13.0_f32).strong().color(p.muted),
                                )
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::new(0.75_f32, p.border))
                                .corner_radius(CornerRadius::same(5))
                                .min_size(vec2(20.0_f32, 19.0_f32));
                                if ui
                                    .add(close_btn)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text("Close Living Mind Theater")
                                    .clicked()
                                {
                                    close_clicked = true;
                                }

                                let height_label = if state.theater_expanded {
                                    "Compact ▾"
                                } else {
                                    "Theater ▴"
                                };
                                if theater_pill_btn(
                                    ui,
                                    height_label,
                                    state.theater_expanded,
                                    p.accent,
                                    p,
                                    dark,
                                )
                                .on_hover_text(if state.theater_expanded {
                                    "Switch to compact 218px band"
                                } else {
                                    "Expand to 340px Theater view"
                                })
                                .clicked()
                                {
                                    state.theater_expanded = !state.theater_expanded;
                                }

                                if live_n > 0 && live_n < scoped.len() {
                                    let filter_lbl = if state.filter_live_only {
                                        format!("Live ({live_n})")
                                    } else {
                                        format!("All ({})", scoped.len())
                                    };
                                    if theater_pill_btn(
                                        ui,
                                        &filter_lbl,
                                        state.filter_live_only,
                                        TEAL,
                                        p,
                                        dark,
                                    )
                                    .on_hover_text("Toggle between live minds only and all personas")
                                    .clicked()
                                    {
                                        state.filter_live_only = !state.filter_live_only;
                                    }
                                }
                            },
                        );
                    }
                },
            );

            if close_clicked {
                state.open = false;
                return;
            }

            ui.add_space(5.0_f32);

            if scoped.is_empty() {
                ui.label(
                    RichText::new("No personas in this workspace scope yet.")
                        .size(12.0_f32)
                        .color(p.muted),
                );
                return;
            }

            // Pin actively streaming / working personas first, then calm peers.
            let mut ordered = scoped;
            ordered.sort_by(|a, b| {
                (!a.state.is_live())
                    .cmp(&(!b.state.is_live()))
                    .then_with(|| a.live_draft.is_none().cmp(&b.live_draft.is_none()))
                    .then_with(|| a.state.cmp(&b.state))
                    .then_with(|| a.label.cmp(&b.label))
            });
            let visible: Vec<&PersonaNow> = if state.filter_live_only && any_live {
                ordered.into_iter().filter(|pr| pr.state.is_live()).collect()
            } else {
                ordered
            };

            let avail_w = ui.available_width().max(260.0_f32);
            let card_h = (ui.available_height() - 4.0_f32).max(122.0_f32);
            let min_card_w = 340.0_f32.min((avail_w - 4.0_f32).max(260.0_f32));
            let card_w = match visible.len() {
                1 => (avail_w - 4.0_f32).clamp(min_card_w, 560.0_f32),
                2 => ((avail_w - 14.0_f32) * 0.5_f32).clamp(min_card_w, 440.0_f32),
                _ => 368.0_f32.clamp(min_card_w, 420.0_f32),
            };

            egui::ScrollArea::horizontal()
                .id_salt("stage-mind-cards-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0_f32;
                        for &person in &visible {
                            paint_mind_card(
                                ui,
                                view,
                                person,
                                state.trace(&person.id),
                                card_w,
                                card_h,
                                time,
                                focus,
                                p,
                                dark,
                            );
                        }
                    });
                });
        });

    let r = panel_resp.response.rect;
    let top_stroke = if any_live {
        p.border.lerp_to_gamma(p.ink(TEAL), 0.35_f32)
    } else {
        p.border
    };
    ctx.layer_painter(panel_resp.response.layer_id).line_segment(
        [pos2(r.left(), r.top() + 0.5_f32), pos2(r.right(), r.top() + 0.5_f32)],
        Stroke::new(1.0_f32, top_stroke),
    );
}

fn scoped_personas<'a>(view: &View<'a>) -> Vec<&'a PersonaNow> {
    let model = view.model;
    match view.scope_work {
        Some(wid) => {
            let member_ids: BTreeSet<&str> = model
                .work(wid)
                .map(|w| w.members.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let delivery_owners: BTreeSet<&str> = model
                .deliveries
                .iter()
                .filter(|d| d.work == wid)
                .map(|d| d.owner.as_str())
                .collect();
            model
                .personas
                .iter()
                .filter(|person| {
                    person.work.as_deref() == Some(wid)
                        || person.works.iter().any(|w| w == wid)
                        || member_ids.contains(person.id.as_str())
                        || delivery_owners.contains(person.id.as_str())
                })
                .collect()
        }
        None => model.personas.iter().collect(),
    }
}

fn theater_pill_btn(
    ui: &mut Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let fill = if active {
        p.panel
            .lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.13_f32 })
    } else {
        Color32::TRANSPARENT
    };
    let ink = if active {
        p.ink_on(tone, fill)
    } else {
        p.muted
    };
    let stroke = if active {
        Stroke::new(0.95_f32, p.border_for(tone))
    } else {
        Stroke::new(0.75_f32, p.hairline)
    };
    let mut rt = RichText::new(label).monospace().size(10.0_f32).color(ink);
    if active {
        rt = rt.strong();
    }
    ui.add(
        egui::Button::new(rt)
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0_f32, 19.0_f32))
            .wrap_mode(TextWrapMode::Extend),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn paint_mind_card(
    ui: &mut Ui,
    view: &View,
    person: &PersonaNow,
    trace: Option<&PersonaStreamTrace>,
    card_w: f32,
    card_h: f32,
    time: f64,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    let hue = view.color(&person.id);
    let is_live = person.state.is_live();
    let selected = *focus == Focus::Persona(person.id.clone());
    let corner = CornerRadius::same(10);

    let fill = if selected {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.12_f32 } else { 0.065_f32 })
    } else if is_live {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.065_f32 } else { 0.035_f32 })
    } else {
        p.panel
    };
    let border_col = if selected {
        p.ink_on(hue, fill)
    } else if is_live {
        p.border_for(hue)
    } else {
        p.border
    };
    let stroke_w = if selected {
        1.35_f32
    } else if is_live {
        1.05_f32
    } else {
        0.9_f32
    };

    let mut focus_clicked = false;
    let margin = Margin::symmetric(10, 7);
    let inner_w = (card_w - f32::from(margin.left + margin.right)).max(220.0_f32);
    let inner_h = (card_h - f32::from(margin.top + margin.bottom)).max(106.0_f32);
    let gap_y = 4.0_f32;
    let row1_h = 26.0_f32;
    let row2_h = 18.0_f32;
    let has_weather = person.vad.is_some() || !person.top_drives.is_empty();
    let row4_h = if has_weather { 22.0_f32 } else { 0.0_f32 };
    let fixed_h =
        row1_h + gap_y + row2_h + gap_y + if has_weather { gap_y + row4_h } else { 0.0_f32 };
    let pane_h = (inner_h - fixed_h).max(28.0_f32);

    // Explicitly switch from the gallery's horizontal layout to top-down BEFORE
    // `egui::Frame::show`, because `Frame` inherits its parent UI's layout.
    let card_resp = ui.allocate_ui_with_layout(
        vec2(card_w, card_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(card_w);
            ui.set_min_height(card_h);
            ui.set_max_height(card_h);

            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(stroke_w, border_col))
                .corner_radius(corner)
                .shadow(p.shadow())
                .inner_margin(margin)
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    ui.spacing_mut().item_spacing.y = gap_y;

                    // Row 1 (26px fixed): Breathing sigil + Name + Status pill | Phase stepper + Elapsed/Rate
                    let hdr = ui
                        .allocate_ui_with_layout(
                            vec2(inner_w, row1_h),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(inner_w);
                                ui.set_min_height(row1_h);
                                ui.set_max_height(row1_h);
                                ui.spacing_mut().item_spacing.x = 6.0_f32;

                                let (sigil_rect, sigil_resp) = ui.allocate_exact_size(
                                    vec2(26.0_f32, 26.0_f32),
                                    Sense::hover(),
                                );
                                view.paint_sigil(ui, sigil_rect, &person.id);
                                sigil_resp
                                    .on_hover_text(format!("Focus {} on Stage & Drawer", person.label));

                                let elapsed = is_live
                                    .then(|| format_elapsed(person.call_started_at))
                                    .flatten();
                                let tp = throughput_summary(person, trace);
                                let elapsed_w = elapsed.as_ref().map_or(0.0_f32, |s| {
                                    measure_mono_text_w(ui, s, 9.5_f32) + 6.0_f32
                                });
                                let tp_w = tp.as_ref().map_or(0.0_f32, |s| {
                                    measure_mono_text_w(ui, s, 9.5_f32) + 14.0_f32
                                });
                                let min_stepper_w = if MindPhase::from_persona(person).is_some() {
                                    104.0_f32
                                } else {
                                    58.0_f32
                                };
                                let right_min_w =
                                    (elapsed_w + tp_w + min_stepper_w).min(inner_w * 0.56_f32);

                                let state_chip_w = measure_mini_state_chip_width(ui, person.state);
                                let max_name_w = (inner_w
                                    - 26.0_f32
                                    - 6.0_f32
                                    - state_chip_w
                                    - 6.0_f32
                                    - right_min_w
                                    - 8.0_f32)
                                    .max(48.0_f32);
                                let name_g = WidgetText::from(
                                    RichText::new(&person.label)
                                        .size(13.0_f32)
                                        .strong()
                                        .color(p.text),
                                )
                                .into_galley(
                                    ui,
                                    Some(TextWrapMode::Truncate),
                                    max_name_w,
                                    TextStyle::Body,
                                );
                                let nsz = name_g.size();
                                let (nr, nresp) = ui.allocate_exact_size(
                                    vec2(nsz.x.min(max_name_w).ceil(), nsz.y.max(16.0_f32)),
                                    Sense::hover(),
                                );
                                ui.painter().galley(
                                    pos2(nr.left(), nr.center().y - nsz.y * 0.5_f32),
                                    name_g,
                                    p.text,
                                );
                                nresp.on_hover_text(format!(
                                    "Focus {} on Stage & Drawer",
                                    person.label
                                ));

                                paint_mini_state_chip(ui, person.state, p, dark);

                                let rem_w = ui.available_width();
                                if rem_w >= 44.0_f32 {
                                    ui.allocate_ui_with_layout(
                                        vec2(rem_w, row1_h),
                                        egui::Layout::right_to_left(Align::Center),
                                        |ui| {
                                            ui.set_width(rem_w);
                                            ui.spacing_mut().item_spacing.x = 5.0_f32;

                                            if let Some(ref el) = elapsed {
                                                if ui.available_width() >= elapsed_w {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(el)
                                                                .monospace()
                                                                .size(9.5_f32)
                                                                .color(p.ink_on(hue, fill)),
                                                        )
                                                        .extend()
                                                        .selectable(false),
                                                    )
                                                    .on_hover_text("Elapsed time in current turn");
                                                }
                                            }

                                            if let Some(ref tp_str) = tp {
                                                if ui.available_width() >= tp_w + 48.0_f32 {
                                                    paint_throughput_chip(
                                                        ui,
                                                        tp_str,
                                                        person.stream_observed_at,
                                                        p,
                                                        dark,
                                                    );
                                                }
                                            }

                                            let stepper_avail = ui.available_width();
                                            if stepper_avail >= 44.0_f32 {
                                                paint_inline_phase_stepper(
                                                    ui,
                                                    person,
                                                    hue,
                                                    time,
                                                    stepper_avail,
                                                    p,
                                                    dark,
                                                );
                                            }
                                        },
                                    );
                                }
                            },
                        )
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if hdr.clicked() {
                        focus_clicked = true;
                    }

                    // Row 2 (18px fixed): Full-width 28-bar real-time neural cadence waveform + inline tool trail
                    let active_tool = person
                        .tool
                        .as_deref()
                        .map(str::trim)
                        .filter(|t| !t.is_empty());
                    let has_tools = active_tool.is_some() || !person.recent_tools.is_empty();
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, row2_h),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.set_min_height(row2_h);
                            ui.set_max_height(row2_h);
                            ui.spacing_mut().item_spacing.x = 6.0_f32;

                            if !has_tools {
                                paint_cadence_wave(
                                    ui, trace, person, hue, time, inner_w, row2_h, p, dark,
                                );
                            } else {
                                let active_w = active_tool.map_or(0.0_f32, |t| {
                                    measure_mono_text_w(
                                        ui,
                                        &format!("Running {}", clip(t, 20)),
                                        9.5_f32,
                                    ) + 12.0_f32
                                });
                                let recent_w = if person.recent_tools.is_empty() {
                                    0.0_f32
                                } else {
                                    let joined = person.recent_tools.join(" › ");
                                    measure_mono_text_w(ui, &joined, 9.5_f32) + 4.0_f32
                                };
                                let both_gap =
                                    if active_tool.is_some() && !person.recent_tools.is_empty() {
                                        5.0_f32
                                    } else {
                                        0.0_f32
                                    };
                                let desired_trail_w = active_w + both_gap + recent_w;
                                let max_trail_w = (inner_w * 0.48_f32).clamp(96.0_f32, 188.0_f32);
                                let trail_w = desired_trail_w.min(max_trail_w);
                                let wave_w = (inner_w - trail_w - 6.0_f32).max(110.0_f32);
                                let actual_trail_w = (inner_w - wave_w - 6.0_f32).max(0.0_f32);

                                paint_cadence_wave(
                                    ui, trace, person, hue, time, wave_w, row2_h, p, dark,
                                );
                                if actual_trail_w >= 40.0_f32 {
                                    paint_inline_tool_trail(
                                        ui,
                                        active_tool,
                                        &person.recent_tools,
                                        actual_trail_w,
                                        TEAL,
                                        p,
                                        dark,
                                    );
                                }
                            }
                        },
                    );

                    // Row 3 (flex remaining height, full width): Living Thought & Streaming Draft Well
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, pane_h),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.set_min_height(pane_h);
                            ui.set_max_height(pane_h);
                            if let Some(live_text) = person
                                .live_draft
                                .as_deref()
                                .filter(|t| !t.trim().is_empty())
                            {
                                paint_streaming_draft_well(
                                    ui,
                                    ("theater-draft", &person.id),
                                    live_text,
                                    person.draft_truncated,
                                    hue,
                                    time,
                                    pane_h,
                                    pane_h,
                                    p,
                                    dark,
                                );
                            } else {
                                paint_intention_and_stance_well(
                                    ui, person, hue, inner_w, pane_h, p, dark,
                                );
                            }
                        },
                    );

                    // Row 4 (22px fixed): Live Mind Weather Footer (VAD micro-gauges + top 2 shifting drives)
                    if has_weather {
                        let foot = ui
                            .allocate_ui_with_layout(
                                vec2(inner_w, row4_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_width(inner_w);
                                    ui.set_min_height(row4_h);
                                    ui.set_max_height(row4_h);
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    if let Some(vad) = person.vad {
                                        paint_inline_vad_gauges(ui, vad, hue, p);
                                    }
                                    if person.vad.is_some() && !person.top_drives.is_empty() {
                                        let (sep_r, _) = ui.allocate_exact_size(
                                            vec2(1.0_f32, 11.0_f32),
                                            Sense::hover(),
                                        );
                                        ui.painter().line_segment(
                                            [
                                                pos2(sep_r.center().x, sep_r.top()),
                                                pos2(sep_r.center().x, sep_r.bottom()),
                                            ],
                                            Stroke::new(0.8_f32, p.hairline),
                                        );
                                    }
                                    paint_top_shift_drives(ui, person, hue, p);
                                },
                            )
                            .response
                            .interact(Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if foot.clicked() {
                            focus_clicked = true;
                        }
                    }
                })
        },
    );

    let rect = card_resp.inner.response.rect;
    design::specimen_card_chrome(
        ui.painter(),
        rect,
        10.0_f32,
        (is_live || selected).then_some(hue),
        p,
        dark,
    );

    if focus_clicked {
        *focus = Focus::Persona(person.id.clone());
    }
}

fn measure_mono_text_w(ui: &Ui, text: &str, size: f32) -> f32 {
    WidgetText::from(RichText::new(text).monospace().size(size))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
        .size()
        .x
        .ceil()
}

fn paint_throughput_chip(
    ui: &mut Ui,
    tp: &str,
    observed_at: Option<i64>,
    p: theme::Palette,
    dark: bool,
) {
    let tp_fill = if dark { p.plinth } else { p.field };
    let tp_ink = p.ink_on(TEAL, tp_fill);
    let tip = observed_at
        .map(|ts| format!("Last token observed at {} UTC", clock(ts)))
        .unwrap_or_else(|| "Live stream telemetry".to_owned());
    let g = WidgetText::from(RichText::new(tp).monospace().size(9.5_f32).color(tp_ink))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = g.size();
    let (tr, tresp) = ui.allocate_exact_size(vec2(sz.x.ceil() + 8.0_f32, 16.0_f32), Sense::hover());
    ui.painter().rect(
        tr,
        CornerRadius::same(5),
        tp_fill,
        Stroke::new(0.7_f32, p.hairline),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(tr.center().x - sz.x * 0.5_f32, tr.center().y - sz.y * 0.5_f32),
        g,
        tp_ink,
    );
    tresp.on_hover_text(tip);
}

/// Adaptive inline 4-stage phase stepper for Row 1 of a Living Mind Card.
/// Renders full short labels (`Appraise — Reason — Tool — Compose`) when width permits,
/// stepping down smoothly to glowing linked phase dots + active label pill when tighter.
fn paint_inline_phase_stepper(
    ui: &mut Ui,
    person: &PersonaNow,
    hue: Color32,
    time: f64,
    max_w: f32,
    p: theme::Palette,
    dark: bool,
) {
    let active = MindPhase::from_persona(person);
    let active_idx = active.map(MindPhase::index);
    let ink = p.ink(hue);
    let tip = match active {
        Some(ph) => format!("Phase: {} (Appraise → Reason → Tool → Compose)", ph.label()),
        None => "Mind phases: Appraise → Reason → Tool → Compose · calm".to_owned(),
    };

    let galleys: Vec<_> = MindPhase::ALL
        .iter()
        .enumerate()
        .map(|(i, ph)| {
            let mut rt = RichText::new(ph.short_label()).monospace().size(9.0_f32);
            if active_idx == Some(i) {
                rt = rt.strong();
            }
            WidgetText::from(rt).into_galley(
                ui,
                Some(TextWrapMode::Extend),
                f32::INFINITY,
                TextStyle::Small,
            )
        })
        .collect();

    let full_widths: Vec<f32> = galleys
        .iter()
        .enumerate()
        .map(|(i, g)| {
            if active_idx == Some(i) {
                g.size().x + 15.0_f32
            } else {
                g.size().x + 9.0_f32
            }
        })
        .collect();
    let total_full_nodes: f32 = full_widths.iter().sum();
    let full_min_w = total_full_nodes + 18.0_f32;

    if max_w >= full_min_w {
        let conn_w = ((max_w - total_full_nodes) / 3.0_f32).clamp(6.0_f32, 12.0_f32);
        let used_w = (total_full_nodes + conn_w * 3.0_f32).min(max_w);
        let (rect, resp) = ui.allocate_exact_size(vec2(used_w, 18.0_f32), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect.expand(1.0_f32));
        let cy = rect.center().y;
        let mut x = rect.left();

        for (i, galley) in galleys.into_iter().enumerate() {
            let is_active = active_idx == Some(i);
            let is_past = active_idx.is_some_and(|a| i < a);
            let w = full_widths[i];

            if i > 0 {
                let line_col = if is_active || is_past {
                    ink.gamma_multiply(if dark { 0.50_f32 } else { 0.44_f32 })
                } else {
                    p.hairline
                };
                painter.line_segment(
                    [pos2(x + 1.5_f32, cy), pos2(x + conn_w - 1.5_f32, cy)],
                    Stroke::new(0.95_f32, line_col),
                );
                x += conn_w;
            }

            let gsz = galley.size();
            if is_active {
                let fill = p.wash(hue);
                let pill_ink = p.ink_on(hue, fill);
                let pr = Rect::from_min_size(pos2(x, cy - 8.0_f32), vec2(w, 16.0_f32));
                let breath = 0.55_f32
                    + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                painter.rect_filled(pr, CornerRadius::same(8), fill);
                painter.rect_stroke(
                    pr,
                    CornerRadius::same(8),
                    Stroke::new(0.85_f32, p.border_for(hue)),
                    StrokeKind::Inside,
                );
                let dc = pos2(pr.left() + 6.0_f32, cy);
                painter.circle_filled(dc, 3.5_f32, pill_ink.gamma_multiply(0.24_f32 * breath));
                painter.circle_filled(dc, 2.0_f32, pill_ink);
                painter.galley(
                    pos2(pr.left() + 10.5_f32, cy - gsz.y * 0.5_f32),
                    galley,
                    pill_ink,
                );
            } else {
                let dc = pos2(x + 3.0_f32, cy);
                let text_col = if is_past {
                    p.muted.lerp_to_gamma(ink, 0.35_f32)
                } else {
                    p.muted
                        .gamma_multiply(if active.is_some() { 0.68_f32 } else { 0.60_f32 })
                };
                if is_past {
                    painter.circle_filled(dc, 2.1_f32, ink.gamma_multiply(0.60_f32));
                } else {
                    painter.circle_stroke(dc, 2.0_f32, Stroke::new(0.85_f32, text_col));
                }
                painter.galley(pos2(x + 7.5_f32, cy - gsz.y * 0.5_f32), galley, text_col);
            }
            x += w;
        }
        resp.on_hover_text(tip);
        return;
    }

    // Compact mode: 4 linked glowing dots, expanding the active stage into a pill when space allows.
    let active_pill_w = active_idx.map(|i| galleys[i].size().x + 15.0_f32);
    let compact_conn = 7.0_f32;
    let dot_slot = 6.0_f32;
    let show_active_pill = active_pill_w
        .is_some_and(|pw| pw + dot_slot * 3.0_f32 + compact_conn * 3.0_f32 + 2.0_f32 <= max_w);
    let used_w = if show_active_pill {
        (active_pill_w.unwrap_or(0.0_f32) + dot_slot * 3.0_f32 + compact_conn * 3.0_f32 + 2.0_f32)
            .min(max_w)
    } else {
        (dot_slot * 4.0_f32 + compact_conn * 3.0_f32 + 4.0_f32).min(max_w)
    };

    let (rect, resp) = ui.allocate_exact_size(vec2(used_w, 18.0_f32), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect.expand(1.0_f32));
    let cy = rect.center().y;
    let mut x = rect.left() + 1.0_f32;

    for (i, galley) in galleys.into_iter().enumerate() {
        let is_active = active_idx == Some(i);
        let is_past = active_idx.is_some_and(|a| i < a);
        if i > 0 {
            let line_col = if is_active || is_past {
                ink.gamma_multiply(0.45_f32)
            } else {
                p.hairline
            };
            painter.line_segment(
                [pos2(x, cy), pos2(x + compact_conn, cy)],
                Stroke::new(0.95_f32, line_col),
            );
            x += compact_conn;
        }

        if is_active && show_active_pill {
            let fill = p.wash(hue);
            let pill_ink = p.ink_on(hue, fill);
            let gsz = galley.size();
            let pw = gsz.x + 15.0_f32;
            let pr = Rect::from_min_size(pos2(x, cy - 8.0_f32), vec2(pw, 16.0_f32));
            let breath =
                0.55_f32 + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
            painter.rect(
                pr,
                CornerRadius::same(8),
                fill,
                Stroke::new(0.85_f32, p.border_for(hue)),
                StrokeKind::Inside,
            );
            let dc = pos2(pr.left() + 6.0_f32, cy);
            painter.circle_filled(dc, 3.5_f32, pill_ink.gamma_multiply(0.24_f32 * breath));
            painter.circle_filled(dc, 2.0_f32, pill_ink);
            painter.galley(
                pos2(pr.left() + 10.5_f32, cy - gsz.y * 0.5_f32),
                galley,
                pill_ink,
            );
            x += pw;
        } else {
            let c = pos2(x + dot_slot * 0.5_f32, cy);
            if is_active {
                let breath =
                    0.55_f32 + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                painter.circle_filled(c, 4.0_f32, ink.gamma_multiply(0.28_f32 * breath));
                painter.circle_filled(c, 2.4_f32, ink);
            } else if is_past {
                painter.circle_filled(c, 2.2_f32, ink.gamma_multiply(0.58_f32));
            } else {
                painter.circle_stroke(
                    c,
                    2.1_f32,
                    Stroke::new(0.85_f32, p.muted.gamma_multiply(0.52_f32)),
                );
            }
            x += dot_slot;
        }
    }
    resp.on_hover_text(tip);
}

/// Strictly single-line tool chip + recent execution trail for Row 2 of a Living Mind Card.
fn paint_inline_tool_trail(
    ui: &mut Ui,
    active_tool: Option<&str>,
    recent_tools: &[String],
    max_w: f32,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    ui.allocate_ui_with_layout(
        vec2(max_w, 18.0_f32),
        egui::Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(max_w);
            ui.set_min_height(18.0_f32);
            ui.set_max_height(18.0_f32);
            ui.spacing_mut().item_spacing.x = 5.0_f32;

            if let Some(tool) = active_tool {
                let fill = widgets::dual_wash(p, dark, tone);
                let ink = p.ink_on(tone, fill);
                let label = format!("Running {}", clip(tool, 20));
                let chip_max_text = (ui.available_width() - 12.0_f32).max(24.0_f32);
                let g = WidgetText::from(
                    RichText::new(&label)
                        .monospace()
                        .size(9.5_f32)
                        .strong()
                        .color(ink),
                )
                .into_galley(
                    ui,
                    Some(TextWrapMode::Truncate),
                    chip_max_text,
                    TextStyle::Small,
                );
                let sz = g.size();
                let chip_w = (sz.x.min(chip_max_text).ceil() + 10.0_f32).min(ui.available_width());
                let (r, resp) = ui.allocate_exact_size(vec2(chip_w, 16.0_f32), Sense::hover());
                ui.painter().rect(
                    r,
                    CornerRadius::same(7),
                    fill,
                    Stroke::new(0.75_f32, p.border_for(tone)),
                    StrokeKind::Inside,
                );
                ui.painter().galley(
                    pos2(r.center().x - sz.x.min(chip_max_text) * 0.5_f32, r.center().y - sz.y * 0.5_f32),
                    g,
                    ink,
                );
                resp.on_hover_text(format!("Active tool: {tool}"));
            }

            if !recent_tools.is_empty() {
                let rem = ui.available_width();
                if rem >= 28.0_f32 {
                    let trail = recent_tools.join(" › ");
                    let tg = WidgetText::from(
                        RichText::new(&trail)
                            .monospace()
                            .size(9.5_f32)
                            .color(p.muted),
                    )
                    .into_galley(ui, Some(TextWrapMode::Truncate), rem, TextStyle::Small);
                    let tsz = tg.size();
                    let (tr, tresp) = ui.allocate_exact_size(
                        vec2(tsz.x.min(rem).ceil(), 15.0_f32),
                        Sense::hover(),
                    );
                    ui.painter().galley(
                        pos2(tr.left(), tr.center().y - tsz.y * 0.5_f32),
                        tg,
                        p.muted,
                    );
                    tresp.on_hover_text(format!("Recent tools: {trail}"));
                }
            }
        },
    );
}

fn measure_mini_state_chip_width(ui: &Ui, state: NowState) -> f32 {
    WidgetText::from(RichText::new(state.label()).size(9.5_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
        .size()
        .x
        .ceil()
        + 10.0_f32
}

fn paint_mini_state_chip(ui: &mut Ui, state: NowState, p: theme::Palette, dark: bool) {
    let tone = state_color(state, p);
    let fill = if tone == p.muted {
        p.field
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let g = WidgetText::from(RichText::new(state.label()).size(9.5_f32).strong().color(ink))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = g.size();
    let (r, _) = ui.allocate_exact_size(vec2(sz.x + 10.0_f32, 15.0_f32), Sense::hover());
    ui.painter().rect(
        r,
        CornerRadius::same(7),
        fill,
        Stroke::new(0.7_f32, ink.gamma_multiply(0.35_f32)),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(r.center().x - sz.x * 0.5_f32, r.center().y - sz.y * 0.5_f32),
        g,
        ink,
    );
}

fn paint_intention_and_stance_well(
    ui: &mut Ui,
    person: &PersonaNow,
    hue: Color32,
    well_w: f32,
    well_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let well_fill = if dark { p.plinth } else { p.field };
    let (basis_label, basis_tone) = match person.eval_basis.as_str() {
        "Contextual" => ("Contextual appraisal", TEAL),
        "Baseline" => ("Baseline only", p.amber),
        _ => ("Pending", p.muted),
    };
    let stance = person
        .stance
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let doing_text = if !person.doing.trim().is_empty() {
        Some(person.doing.trim())
    } else {
        person
            .last_line
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let doing_col = match person.state {
        NowState::Thinking | NowState::Acting | NowState::Ready => p.text,
        NowState::Waiting | NowState::Invited | NowState::Paused => {
            p.text.lerp_to_gamma(p.muted, 0.20_f32)
        }
        NowState::Stopped | NowState::Idle => p.muted,
    };

    let well_margin = Margin::symmetric(9, 5);
    let inner_w = (well_w - f32::from(well_margin.left + well_margin.right)).max(120.0_f32);
    let scroll_h = (well_h - f32::from(well_margin.top + well_margin.bottom)).max(16.0_f32);

    egui::Frame::new()
        .fill(well_fill)
        .stroke(Stroke::new(0.75_f32, p.hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(well_margin)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(inner_w);
                ui.set_min_height(scroll_h);
                ui.set_max_height(scroll_h);
                egui::ScrollArea::vertical()
                    .id_salt(("theater-thought", &person.id))
                    .min_scrolled_height(scroll_h)
                    .max_height(scroll_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let text_w = ui.available_width().max(120.0_f32);
                        ui.set_width(text_w);
                        ui.spacing_mut().item_spacing.y = 4.0_f32;

                        // Active intention / current state line (full-width multi-line wrap)
                        if let Some(doing) = doing_text {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(doing).size(11.8_f32).color(doing_col),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        } else if stance.is_none() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("Quiet on the Stage")
                                        .size(11.5_f32)
                                        .color(p.muted),
                                )
                                .wrap()
                                .selectable(false),
                            );
                        }

                        // Explicit provenance badge + optional truncated Next hint on a fixed 15px row
                        ui.allocate_ui_with_layout(
                            vec2(text_w, 15.0_f32),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(text_w);
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                let bf = widgets::dual_wash(p, dark, basis_tone);
                                let bi = p.ink_on(basis_tone, bf);
                                let g = WidgetText::from(
                                    RichText::new(basis_label)
                                        .monospace()
                                        .size(9.0_f32)
                                        .strong()
                                        .color(bi),
                                )
                                .into_galley(
                                    ui,
                                    Some(TextWrapMode::Extend),
                                    f32::INFINITY,
                                    TextStyle::Small,
                                );
                                let sz = g.size();
                                let (r, _) = ui.allocate_exact_size(
                                    vec2(sz.x.ceil() + 8.0_f32, 14.0_f32),
                                    Sense::hover(),
                                );
                                ui.painter().rect(
                                    r,
                                    CornerRadius::same(4),
                                    bf,
                                    Stroke::new(0.7_f32, p.border_for(basis_tone)),
                                    StrokeKind::Inside,
                                );
                                ui.painter().galley(
                                    pos2(
                                        r.center().x - sz.x * 0.5_f32,
                                        r.center().y - sz.y * 0.5_f32,
                                    ),
                                    g,
                                    bi,
                                );
                                if let Some(next) = person
                                    .next_step
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty() && Some(*s) != doing_text)
                                {
                                    let rem = ui.available_width();
                                    if rem >= 36.0_f32 {
                                        let next_txt = format!("Next · {}", clip(next, 72));
                                        let ng = WidgetText::from(
                                            RichText::new(&next_txt)
                                                .size(10.5_f32)
                                                .color(p.muted),
                                        )
                                        .into_galley(
                                            ui,
                                            Some(TextWrapMode::Truncate),
                                            rem,
                                            TextStyle::Small,
                                        );
                                        let nsz = ng.size();
                                        let (nr, nresp) = ui.allocate_exact_size(
                                            vec2(nsz.x.min(rem).ceil(), 14.0_f32),
                                            Sense::hover(),
                                        );
                                        ui.painter().galley(
                                            pos2(nr.left(), nr.center().y - nsz.y * 0.5_f32),
                                            ng,
                                            p.muted,
                                        );
                                        nresp.on_hover_text(format!("Next: {next}"));
                                    }
                                }
                            },
                        );

                        // Recorded inner stance in warm italic Instrument Serif (full width, top-down wrap)
                        if let Some(quote) = stance {
                            let quote_col = p
                                .text
                                .lerp_to_gamma(p.muted, if dark { 0.16_f32 } else { 0.12_f32 });
                            let quote_w = (text_w - 9.0_f32).max(100.0_f32);
                            let quote_resp = ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0_f32;
                                ui.add_space(8.0_f32);
                                ui.allocate_ui_with_layout(
                                    vec2(quote_w, 0.0_f32),
                                    egui::Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(quote_w);
                                        ui.add(
                                            egui::Label::new(
                                                design::display(format!("“{quote}”"), 14.0_f32)
                                                    .italics()
                                                    .color(quote_col),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    },
                                );
                            });
                            let qr = quote_resp.response.rect;
                            ui.painter().line_segment(
                                [
                                    pos2(qr.left() + 1.5_f32, qr.top() + 2.0_f32),
                                    pos2(qr.left() + 1.5_f32, qr.bottom() - 2.0_f32),
                                ],
                                Stroke::new(1.8_f32, p.ink(hue).gamma_multiply(0.55_f32)),
                            );
                        }
                    });
            });
        });
}

fn paint_inline_vad_gauges(ui: &mut Ui, vad: [f32; 3], hue: Color32, p: theme::Palette) {
    let [v, a, d] = vad;
    if !(v.is_finite() && a.is_finite() && d.is_finite()) {
        return;
    }
    let items = [
        ("V", "Valence", v, if v >= 0.0_f32 { theme::GREEN } else { CORAL }),
        ("A", "Arousal", a, if a >= 0.0_f32 { p.amber } else { TEAL }),
        ("D", "Dominance", d, hue),
    ];
    for (tag, full, val, col) in items {
        let clamped = val.clamp(-1.0_f32, 1.0_f32);
        let (rect, resp) = ui.allocate_exact_size(vec2(32.0_f32, 14.0_f32), Sense::hover());
        let painter = ui.painter();
        let cy = rect.center().y;
        painter.text(
            pos2(rect.left() + 4.0_f32, cy),
            Align2::CENTER_CENTER,
            tag,
            FontId::monospace(9.0_f32),
            p.muted,
        );
        let track = Rect::from_min_max(
            pos2(rect.left() + 10.0_f32, cy - 2.2_f32),
            pos2(rect.right(), cy + 2.2_f32),
        );
        painter.rect_filled(track, CornerRadius::same(2), p.plinth);
        painter.rect_stroke(
            track,
            CornerRadius::same(2),
            Stroke::new(0.5_f32, p.hairline),
            StrokeKind::Inside,
        );
        let mid_x = track.center().x;
        let half = track.width() * 0.5_f32 - 0.5_f32;
        if clamped.abs() > 0.02_f32 && half > 1.0_f32 {
            let span = clamped.abs() * half;
            let bar = if clamped >= 0.0_f32 {
                Rect::from_min_max(pos2(mid_x, track.top()), pos2(mid_x + span, track.bottom()))
            } else {
                Rect::from_min_max(pos2(mid_x - span, track.top()), pos2(mid_x, track.bottom()))
            };
            painter.rect_filled(bar, CornerRadius::same(1), p.ink(col));
        }
        painter.line_segment(
            [pos2(mid_x, track.top()), pos2(mid_x, track.bottom())],
            Stroke::new(0.75_f32, p.muted.gamma_multiply(0.5_f32)),
        );
        resp.on_hover_text(format!("{full}: {clamped:+.2}"));
    }
}

fn paint_top_shift_drives(ui: &mut Ui, person: &PersonaNow, hue: Color32, p: theme::Palette) {
    if person.top_drives.is_empty() {
        return;
    }
    // Prefer the top 2 drives with genuine contextual shifts; fall back to top 2 strongest drives.
    let mut ranked: Vec<&DriveChip> = person.top_drives.iter().collect();
    let has_shifts = ranked
        .iter()
        .any(|d| d.delta.is_finite() && d.delta.abs() >= 0.015_f32);
    if has_shifts {
        ranked.sort_by(|a, b| b.delta.abs().total_cmp(&a.delta.abs()));
    }
    let items: Vec<&DriveChip> = ranked.into_iter().take(2).collect();
    let count = items.len();
    for (idx, drive) in items.into_iter().enumerate() {
        let avail = ui.available_width();
        if avail < 52.0_f32 {
            break;
        }
        let name = if drive.label.trim().is_empty() {
            drive.id.as_str()
        } else {
            drive.label.as_str()
        };
        let (txt, col) = if has_shifts && drive.delta.is_finite() && drive.delta.abs() >= 0.015_f32
        {
            let arrow = if drive.delta > 0.0_f32 { "↑" } else { "↓" };
            let tone = if drive.delta > 0.0_f32 { TEAL } else { CORAL };
            (
                format!("{arrow} {} {:+.2}", clip(name, 13), drive.delta),
                p.ink(tone),
            )
        } else {
            (
                format!("{} {:+.2}", clip(name, 13), drive.value),
                p.muted.lerp_to_gamma(p.ink(hue), 0.35_f32),
            )
        };
        let slot_max_w = if idx == 0 && count > 1 {
            (avail * 0.52_f32).max(52.0_f32)
        } else {
            avail
        };
        let g = WidgetText::from(RichText::new(&txt).monospace().size(9.5_f32).color(col))
            .into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                slot_max_w,
                TextStyle::Small,
            );
        let gsz = g.size();
        let (r, resp) = ui.allocate_exact_size(
            vec2(gsz.x.min(slot_max_w).ceil(), 15.0_f32),
            Sense::hover(),
        );
        ui.painter().galley(
            pos2(r.left(), r.center().y - gsz.y * 0.5_f32),
            g,
            col,
        );
        resp.on_hover_text(format!(
            "{name}: {:+.2}{}",
            drive.value,
            if drive.delta.abs() >= 0.015_f32 {
                format!(" (shift {:+.2} from baseline)", drive.delta)
            } else {
                String::new()
            }
        ));
    }
}
