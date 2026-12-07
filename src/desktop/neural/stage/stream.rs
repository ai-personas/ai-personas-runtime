//! Always-Live Real-Time Streaming & Visual Delta Dock (`stage-live-dock`) plus
//! real-time neural cadence instruments. Every waveform bar, throughput readout,
//! phase indicator, streaming token, VAD weather micro-gauge, inner-stance quote,
//! and visual file delta preview is driven strictly from live runtime telemetry
//! in `StageModel`, `FileRevisionLedger`, and `DeltaService`.
//! Stays at 0.0 Hz when no persona is live or settling from an active stream.
use super::super::{widgets, TEAL};
use super::{
    clock,
    model::{clip, DriveChip, NowState, PersonaNow, StageModel},
    state_color, Action, Actions, Focus, View,
};
use crate::desktop::{
    delta::{
        self,
        service::{DeltaService, Priority},
        ChangeKind, DeltaResult, DeltaVisual, FileRevision, FileRevisionLedger, RevisionSource,
    },
    design,
    flow::{
        CommandRunSummary, FlowDetail, FlowRelay, FlowRelayKind, NextTurnReaction, RelayTarget,
        TurnResponseSummary,
    },
    theme,
};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Rect,
    RichText, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetText,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const INDIGO_AGREEMENT: Color32 = Color32::from_rgb(142, 152, 232);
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

    fn tone(self, persona_hue: Color32, p: theme::Palette) -> Color32 {
        match self {
            Self::Appraising => p.amber,
            Self::Reasoning => persona_hue,
            Self::Tool => TEAL,
            Self::Composing => theme::GREEN,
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

/// Active view tab inside the Always-Live Bottom Dock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum DockMode {
    #[default]
    LiveAndChanges,
    FlowAndOutputs,
    DeltaSequence,
    RawLog,
}

/// Which compact footer strip to show on a Mind Card when height only fits one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardStripKind {
    Command,
    Delta,
}

/// Primary category filter inside the `Flow & Outputs` tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FlowKindFilter {
    #[default]
    All,
    Commands,
    Passing,
    Responses,
    Reviews,
    Agreements,
}

impl FlowKindFilter {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Commands,
        Self::Passing,
        Self::Responses,
        Self::Reviews,
        Self::Agreements,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Commands => "Commands",
            Self::Passing => "Passing",
            Self::Responses => "Responses",
            Self::Reviews => "Reviews",
            Self::Agreements => "Agreements",
        }
    }

    fn short_label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Commands => "Cmd",
            Self::Passing => "Pass",
            Self::Responses => "Resp",
            Self::Reviews => "Rev",
            Self::Agreements => "Agree",
        }
    }

    fn matches(self, relay: &FlowRelay) -> bool {
        match self {
            Self::All => true,
            Self::Commands => relay.kind == FlowRelayKind::Command,
            Self::Passing => !relay.is_self_loop,
            Self::Responses => relay.response.is_some(),
            Self::Reviews => matches!(relay.kind, FlowRelayKind::Review | FlowRelayKind::Delivery),
            Self::Agreements => relay.kind == FlowRelayKind::Agreement,
        }
    }
}

/// Terminal stream display filter in the Expanded Command Output Inspector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CommandStreamTab {
    #[default]
    Combined,
    Stdout,
    Stderr,
}

/// Vertical sizing posture for the Always-Live Bottom Dock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum DockSize {
    Ticker,
    #[default]
    Docked,
    Expanded,
}

/// Output intents emitted by `show_live_dock` for Stage Canvas coordination.
#[derive(Default)]
#[allow(dead_code)]
pub(crate) struct DockOutput {
    /// Revision id to open/expand in-place on the Stage Canvas.
    pub open_delta_on_stage: Option<u64>,
    /// Revision id selected inside the dock.
    pub select_revision: Option<u64>,
}

struct FlowCountsCache {
    flow_gen: u64,
    model_gen: u64,
    scope_work: Option<String>,
    items: Arc<Vec<(String, String, usize)>>,
}

struct FlowRelaysCache {
    flow_gen: u64,
    scope_work: Option<String>,
    persona_filter: Option<String>,
    kind_filter: FlowKindFilter,
    indices: Arc<Vec<usize>>,
}

/// Persistent Stage state for the Always-Live Real-Time Streaming & Visual Delta Dock.
pub(crate) struct StreamMonitorState {
    /// Whether the docked live band is open (defaults to `true` — open on launch).
    pub(crate) open: bool,
    /// Kept synced with `size == DockSize::Expanded` so existing callers never break.
    pub(crate) theater_expanded: bool,
    /// Optionally restrict the Live Minds gallery to actively working personas.
    pub(crate) filter_live_only: bool,
    /// Active dock tab (`LiveAndChanges`, `FlowAndOutputs`, `DeltaSequence`, `RawLog`).
    #[allow(dead_code)]
    pub(crate) mode: DockMode,
    /// Active dock size (`Ticker`, `Docked`, `Expanded`). Defaults to `Docked`.
    #[allow(dead_code)]
    pub(crate) size: DockSize,
    /// Optional persona filter in `DeltaSequence` and `FlowAndOutputs` modes.
    #[allow(dead_code)]
    pub(crate) persona_filter: Option<String>,
    /// Interactive visual delta inspector state used in Expanded `DeltaSequence`.
    #[allow(dead_code)]
    pub(crate) inspector: delta::ui::DeltaInspectorState,
    /// Currently selected flow relay id inside `FlowAndOutputs`.
    #[allow(dead_code)]
    pub(crate) selected_flow_id: Option<u64>,
    /// Follow the newest relay automatically in `FlowAndOutputs`.
    flow_follow_live: bool,
    /// Active category filter in `FlowAndOutputs`.
    flow_kind_filter: FlowKindFilter,
    /// Ordering in `FlowAndOutputs` (`false` = chronological left-to-right baton chain).
    flow_newest_first: bool,
    /// Active stream selector inside the Expanded Command Output Inspector.
    cmd_stream_tab: CommandStreamTab,
    /// Last relay id auto-scrolled to (ensures one-shot scroll & strict 0.0 Hz idle).
    last_scrolled_flow_id: Option<u64>,
    /// Last posture used for `FlowAndOutputs` scroll tracking.
    last_flow_expanded: bool,
    /// Per-persona choice between Command Strip and Visual Delta Strip in compact Mind Cards.
    card_strip_pref: BTreeMap<String, CardStripKind>,
    /// Display order in `DeltaSequence` (`true` = newest-first, `false` = chronological).
    #[allow(dead_code)]
    delta_newest_first: bool,
    /// Internal fallback revision selection when caller passes `None`.
    #[allow(dead_code)]
    selected_delta_rev: Option<u64>,
    last_generation: u64,
    personas: BTreeMap<String, PersonaStreamTrace>,
    flow_counts_cache: Option<FlowCountsCache>,
    flow_relays_cache: Option<FlowRelaysCache>,
}

impl Default for StreamMonitorState {
    fn default() -> Self {
        Self {
            open: true,
            theater_expanded: false,
            filter_live_only: false,
            mode: DockMode::LiveAndChanges,
            size: DockSize::Docked,
            persona_filter: None,
            inspector: delta::ui::DeltaInspectorState::default(),
            selected_flow_id: None,
            flow_follow_live: true,
            flow_kind_filter: FlowKindFilter::All,
            flow_newest_first: false,
            cmd_stream_tab: CommandStreamTab::Combined,
            last_scrolled_flow_id: None,
            last_flow_expanded: false,
            card_strip_pref: BTreeMap::new(),
            delta_newest_first: true,
            selected_delta_rev: None,
            last_generation: 0,
            personas: BTreeMap::new(),
            flow_counts_cache: None,
            flow_relays_cache: None,
        }
    }
}

impl StreamMonitorState {
    /// Transition dock size while keeping legacy `open` and `theater_expanded` flags in sync.
    #[allow(dead_code)]
    pub(crate) fn set_size(&mut self, size: DockSize) {
        self.size = size;
        self.open = size != DockSize::Ticker;
        self.theater_expanded = size == DockSize::Expanded;
    }

    /// Select a specific flow relay inside `FlowAndOutputs`, optionally expanding in-place.
    #[allow(dead_code)]
    pub(crate) fn select_flow_relay(&mut self, relay_id: u64, expand: bool) {
        self.mode = DockMode::FlowAndOutputs;
        self.selected_flow_id = Some(relay_id);
        self.flow_follow_live = false;
        self.flow_kind_filter = FlowKindFilter::All;
        self.persona_filter = None;
        self.last_scrolled_flow_id = None;
        if expand {
            self.set_size(DockSize::Expanded);
        } else if self.size == DockSize::Ticker {
            self.set_size(DockSize::Docked);
        }
    }

    #[allow(dead_code)]
    fn sync_from_legacy_flags(&mut self) {
        if !self.open && self.size != DockSize::Ticker {
            self.size = DockSize::Ticker;
            self.theater_expanded = false;
        } else if self.open && self.size == DockSize::Ticker {
            self.size = DockSize::Docked;
            self.theater_expanded = false;
        } else {
            self.theater_expanded = self.size == DockSize::Expanded;
        }
    }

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
                    let delta = person.stream_bytes.saturating_sub(trace.last_bytes) as f32;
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
                samples
                    .get(slot.saturating_sub(offset))
                    .copied()
                    .unwrap_or(0.0_f32)
            } else {
                0.0_f32
            };
            let age_t = (slot as f32) / (WAVE_SAMPLES.saturating_sub(1).max(1) as f32);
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
            let is_tip = slot == WAVE_SAMPLES.saturating_sub(1);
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
        let count = samples.len().saturating_sub(tail_start);
        let pad = BARS.saturating_sub(count);
        for i in 0..BARS {
            let x = rect.left() + (i as f32 + 0.5_f32) * slot_w;
            let v = if i >= pad {
                samples
                    .get(tail_start.saturating_add(i.saturating_sub(pad)))
                    .copied()
                    .unwrap_or(0.0_f32)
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
                0.42_f32 + 0.56_f32 * (i as f32 / BARS.saturating_sub(1).max(1) as f32)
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
        let active_pos = (((time * 2.1_f64 + phase).sin() * 0.5_f64 + 0.5_f64)
            * BARS.saturating_sub(1) as f64) as f32;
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
    paint_streaming_draft_well_labeled(
        ui,
        id_salt,
        "Streaming live",
        text,
        truncated,
        hue,
        time,
        min_height,
        max_height,
        p,
        dark,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_streaming_draft_well_labeled(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    header_label: &str,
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
    let well_stroke_w = 0.85_f32;
    let well_margin = Margin::symmetric(9, 5);
    let frame_pad_x = f32::from(well_margin.left + well_margin.right) + well_stroke_w * 2.0_f32;
    let frame_pad_y = f32::from(well_margin.top + well_margin.bottom) + well_stroke_w * 2.0_f32;
    let outer_w = ui.available_width().max(120.0_f32);
    let inner_w = (outer_w - frame_pad_x).max(100.0_f32);
    let hdr_h = 15.0_f32;
    let hdr_gap = 3.0_f32;
    let chrome_h = frame_pad_y + hdr_h + hdr_gap;
    let max_scroll_h = (max_height - chrome_h).max(0.0_f32);
    let min_scroll_h = (min_height - chrome_h).clamp(0.0_f32, max_scroll_h);

    egui::Frame::new()
        .fill(well_fill)
        .stroke(Stroke::new(well_stroke_w, border_col))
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
                        ui.add(
                            egui::Label::new(
                                RichText::new(header_label)
                                    .monospace()
                                    .size(9.5_f32)
                                    .strong()
                                    .color(badge_ink),
                            )
                            .truncate()
                            .selectable(false),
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
    let trimmed = text.trim_end();
    let tail_bytes = max_chars.saturating_mul(6).max(512);
    let (tail, sliced_prefix) = if trimmed.len() > tail_bytes {
        let mut start = trimmed.len().saturating_sub(tail_bytes);
        while start < trimmed.len() && !trimmed.is_char_boundary(start) {
            start = start.saturating_add(1);
        }
        (&trimmed[start..], true)
    } else {
        (trimmed, false)
    };
    let mut flat = String::with_capacity(tail.len().min(max_chars.saturating_mul(4).saturating_add(16)));
    let mut prev_ws = false;
    for ch in tail.chars() {
        if ch.is_whitespace() {
            if !flat.is_empty() && !prev_ws {
                flat.push(' ');
                prev_ws = true;
            }
        } else {
            flat.push(ch);
            prev_ws = false;
        }
    }
    let flat = flat.trim();
    let total = flat.chars().count();
    if total <= max_chars && !sliced_prefix {
        return flat.to_owned();
    }
    if total <= max_chars {
        let clean = flat.split_once(' ').map_or(flat, |(_, rest)| rest);
        return format!("…{clean}");
    }
    let keep = max_chars.saturating_sub(2);
    let start = flat
        .char_indices()
        .nth(total.saturating_sub(keep))
        .map_or(0, |(i, _)| i);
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
// Always-Live Real-Time Streaming & Visual Delta Dock (`stage-live-dock`)
// ---------------------------------------------------------------------------

/// Paint the Always-Live Real-Time Streaming & Visual Delta Dock.
///
/// - When `in_central_panel == false`:
///   - `DockSize::Ticker`: renders a sleek `34px` bottom ticker panel.
///   - `DockSize::Docked`: renders a resizable bottom dock (`default_height 228px`).
///   - `DockSize::Expanded`: returns immediately so the caller renders in `CentralPanel`.
/// - When `in_central_panel == true`: renders directly as a full Stage `CentralPanel`
///   takeover (zero popup/scrim).
#[allow(dead_code, clippy::too_many_arguments)]
pub(crate) fn show_live_dock(
    ctx: &egui::Context,
    in_central_panel: bool,
    view: &View,
    state: &mut StreamMonitorState,
    timeline_state: &mut super::timeline::State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    selected_rev_id: Option<u64>,
    focus: &mut Focus,
    actions: &mut Actions,
) -> DockOutput {
    state.sync_from_legacy_flags();
    let dark = ctx.style().visuals.dark_mode;
    let p = theme::Palette::new(dark);
    let scoped = scoped_personas(view);
    let any_live = scoped.iter().any(|pr| pr.state.is_live());
    let bg = dock_background(p, dark, any_live);

    if in_central_panel {
        return egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(bg)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                show_live_dock_body(
                    ui,
                    true,
                    view,
                    state,
                    timeline_state,
                    ledger,
                    delta_service,
                    selected_rev_id,
                    focus,
                    actions,
                    p,
                    dark,
                    bg,
                )
            })
            .inner;
    }

    match state.size {
        DockSize::Expanded => DockOutput::default(),
        DockSize::Ticker => {
            let panel_resp = egui::TopBottomPanel::bottom("stage-live-dock-ticker")
                .resizable(false)
                .exact_height(34.0_f32)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(bg)
                        .inner_margin(Margin::symmetric(14, 4)),
                )
                .show(ctx, |ui| {
                    show_ticker_bar(
                        ui,
                        view,
                        state,
                        ledger,
                        delta_service,
                        focus,
                        actions,
                        p,
                        dark,
                        bg,
                    )
                });
            paint_dock_top_hairline(ctx, &panel_resp.response, any_live, p);
            panel_resp.inner
        }
        DockSize::Docked => {
            let panel_resp = egui::TopBottomPanel::bottom("stage-live-dock-panel")
                .resizable(true)
                .default_height(252.0_f32)
                .height_range(176.0_f32..=460.0_f32)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(bg)
                        .inner_margin(Margin::symmetric(14, 7)),
                )
                .show(ctx, |ui| {
                    let (_, body_rect) =
                        ui.allocate_space(ui.available_size().max(egui::Vec2::ZERO));
                    let mut body_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt("stage-live-dock-body")
                            .max_rect(body_rect)
                            .layout(egui::Layout::top_down(Align::Min)),
                    );
                    show_live_dock_body(
                        &mut body_ui,
                        false,
                        view,
                        state,
                        timeline_state,
                        ledger,
                        delta_service,
                        selected_rev_id,
                        focus,
                        actions,
                        p,
                        dark,
                        bg,
                    )
                });
            paint_dock_top_hairline(ctx, &panel_resp.response, any_live, p);
            panel_resp.inner
        }
    }
}

/// Paint the Expanded Live Dock directly inside a caller-owned `CentralPanel` `Ui`
/// (zero popup, zero scrim).
#[allow(dead_code, clippy::too_many_arguments)]
pub(crate) fn show_live_dock_in_ui(
    ui: &mut Ui,
    view: &View,
    state: &mut StreamMonitorState,
    timeline_state: &mut super::timeline::State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    selected_rev_id: Option<u64>,
    focus: &mut Focus,
    actions: &mut Actions,
) -> DockOutput {
    state.sync_from_legacy_flags();
    let dark = ui.visuals().dark_mode;
    let p = theme::Palette::new(dark);
    let any_live = scoped_personas(view).iter().any(|pr| pr.state.is_live());
    let bg = dock_background(p, dark, any_live);
    show_live_dock_body(
        ui,
        true,
        view,
        state,
        timeline_state,
        ledger,
        delta_service,
        selected_rev_id,
        focus,
        actions,
        p,
        dark,
        bg,
    )
}

#[allow(dead_code)]
fn dock_background(p: theme::Palette, dark: bool, any_live: bool) -> Color32 {
    if any_live {
        p.panel
            .lerp_to_gamma(TEAL, if dark { 0.028_f32 } else { 0.018_f32 })
    } else {
        p.panel
    }
}

#[allow(dead_code)]
fn paint_dock_top_hairline(
    ctx: &egui::Context,
    resp: &egui::Response,
    any_live: bool,
    p: theme::Palette,
) {
    let r = resp.rect;
    let top_stroke = if any_live {
        p.border.lerp_to_gamma(p.ink(TEAL), 0.35_f32)
    } else {
        p.border
    };
    ctx.layer_painter(resp.layer_id).line_segment(
        [pos2(r.left(), r.top() + 0.5_f32), pos2(r.right(), r.top() + 0.5_f32)],
        Stroke::new(1.0_f32, top_stroke),
    );
}

fn scoped_revision_count(view: &View, ledger: &FileRevisionLedger) -> usize {
    match view.scope_work {
        Some(wid) => ledger.work_revision_count(wid),
        None => ledger.revisions.len(),
    }
}

fn latest_scoped_revision<'a>(
    view: &View<'a>,
    ledger: &'a FileRevisionLedger,
) -> Option<&'a FileRevision> {
    match view.scope_work {
        Some(wid) => ledger
            .latest_indices_for_work(wid, 1)
            .last()
            .and_then(|&idx| ledger.revisions.get(idx)),
        None => ledger.revisions.last(),
    }
}

fn scoped_flow_count(view: &View) -> usize {
    match view.scope_work {
        Some(wid) => view.flow.work_relay_indices(wid).len(),
        None => view.flow.relays.len(),
    }
}

#[allow(dead_code)]
fn latest_scoped_for_persona<'a>(
    view: &View<'a>,
    ledger: &'a FileRevisionLedger,
    persona_id: &str,
) -> Option<&'a FileRevision> {
    match view.scope_work {
        Some(wid) => ledger
            .by_persona
            .get(persona_id)
            .and_then(|idxs| {
                idxs.iter()
                    .rev()
                    .take(64)
                    .filter_map(|&idx| ledger.revisions.get(idx))
                    .find(|rev| rev.work_id.is_empty() || rev.work_id == wid)
            })
            .or_else(|| ledger.latest_for_persona(persona_id)),
        None => ledger.latest_for_persona(persona_id),
    }
}

/// Zero-allocation slice view over `FileRevisionLedger` for O(1) virtualized `DeltaSequence`.
enum DeltaViewSlice<'a> {
    All(&'a [FileRevision]),
    Indices {
        all: &'a [FileRevision],
        indices: &'a [usize],
    },
    Owned {
        all: &'a [FileRevision],
        indices: Vec<usize>,
    },
}

impl<'a> DeltaViewSlice<'a> {
    fn from_scope(
        view: &View<'a>,
        ledger: &'a FileRevisionLedger,
        persona_filter: Option<&str>,
    ) -> Self {
        let all = ledger.revisions.as_slice();
        match (view.scope_work, persona_filter) {
            (None, None) => Self::All(all),
            (None, Some(pid)) => Self::Indices {
                all,
                indices: ledger.by_persona.get(pid).map_or(&[], Vec::as_slice),
            },
            (Some(wid), None) => Self::Indices {
                all,
                indices: ledger.work_revision_indices(wid),
            },
            (Some(wid), Some(pid)) => {
                let work_idxs = ledger.work_revision_indices(wid);
                let pers_idxs: &[usize] = ledger.by_persona.get(pid).map_or(&[], Vec::as_slice);
                let indices = if pers_idxs.len() <= work_idxs.len() {
                    pers_idxs
                        .iter()
                        .copied()
                        .filter(|&idx| all.get(idx).is_some_and(|r| r.work_id == wid))
                        .collect()
                } else {
                    work_idxs
                        .iter()
                        .copied()
                        .filter(|&idx| all.get(idx).is_some_and(|r| r.persona_id == pid))
                        .collect()
                };
                Self::Owned { all, indices }
            }
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::All(s) => s.len(),
            Self::Indices { indices, .. } => indices.len(),
            Self::Owned { indices, .. } => indices.len(),
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get_chrono(&self, chrono_idx: usize) -> Option<&'a FileRevision> {
        match self {
            Self::All(s) => s.get(chrono_idx),
            Self::Indices { all, indices } => indices.get(chrono_idx).and_then(|&i| all.get(i)),
            Self::Owned { all, indices } => indices.get(chrono_idx).and_then(|&i| all.get(i)),
        }
    }

    fn get_display(&self, disp_idx: usize, newest_first: bool) -> Option<(usize, &'a FileRevision)> {
        let n = self.len();
        if disp_idx >= n {
            return None;
        }
        let chrono_idx = if newest_first {
            n.saturating_sub(1).saturating_sub(disp_idx)
        } else {
            disp_idx
        };
        self.get_chrono(chrono_idx)
            .map(|rev| (chrono_idx.saturating_add(1), rev))
    }

    fn position_chrono_by_id(&self, rev_id: u64) -> Option<usize> {
        match self {
            Self::All(s) => s.iter().position(|r| r.id == rev_id),
            Self::Indices { all, indices } => indices
                .iter()
                .position(|&i| all.get(i).is_some_and(|r| r.id == rev_id)),
            Self::Owned { all, indices } => indices
                .iter()
                .position(|&i| all.get(i).is_some_and(|r| r.id == rev_id)),
        }
    }
}

fn short_target_leaf(target: &str) -> &str {
    let trimmed = target.trim().trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
}

fn format_tool_activity_chip(person: &PersonaNow, max_total_chars: usize) -> Option<(String, String)> {
    let active_tool = person
        .tool
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let target_raw = person
        .tool_target
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());

    if let Some(tool) = active_tool {
        let verb = if person.tool_queued { "Queued" } else { "Running" };
        let (label, tip) = if let Some(tgt) = target_raw {
            let leaf = short_target_leaf(tgt);
            let combined = format!("{verb} {tool} · {leaf}");
            (
                clip(&combined, max_total_chars),
                format!("{verb} {tool}\nTarget: {tgt}"),
            )
        } else {
            let combined = format!("{verb} {tool}");
            (clip(&combined, max_total_chars), format!("{verb} tool: {tool}"))
        };
        return Some((label, tip));
    }

    if person.state.is_live() {
        if let Some(detail) = person
            .active_phase_detail
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            return Some((clip(detail, max_total_chars), detail.to_owned()));
        }
    }
    None
}

#[allow(dead_code)]
fn revision_headline_text(rev: &FileRevision, delta: Option<&DeltaResult>) -> String {
    if let Some(d) = delta {
        let h = d.headline.trim();
        if !h.is_empty() {
            return h.to_owned();
        }
    }
    let desc = rev.description.trim();
    if !desc.is_empty() {
        return desc.to_owned();
    }
    match rev.change_kind {
        ChangeKind::Created => "Created file".to_owned(),
        ChangeKind::PathRecreated => "Recreated file".to_owned(),
        ChangeKind::Retired => "Retired file".to_owned(),
        ChangeKind::MetadataOnly => "Updated metadata".to_owned(),
        ChangeKind::Modified => "Updated file".to_owned(),
    }
}

#[allow(dead_code)]
fn ordered_personas<'a>(view: &View<'a>) -> Vec<&'a PersonaNow> {
    let mut ordered = scoped_personas(view);
    ordered.sort_by(|a, b| {
        (!a.state.is_live())
            .cmp(&(!b.state.is_live()))
            .then_with(|| a.live_draft.is_none().cmp(&b.live_draft.is_none()))
            .then_with(|| a.state.cmp(&b.state))
            .then_with(|| a.label.cmp(&b.label))
    });
    ordered
}

#[allow(dead_code, clippy::too_many_arguments)]
fn show_ticker_bar(
    ui: &mut Ui,
    view: &View,
    state: &mut StreamMonitorState,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
    bg: Color32,
) -> DockOutput {
    let mut output = DockOutput::default();
    let ordered = ordered_personas(view);
    let live_n = ordered.iter().filter(|pr| pr.state.is_live()).count();
    let any_live = live_n > 0;
    let time = if state.is_animating(view.model, ui.input(|i| i.time)) {
        ui.input(|i| i.time)
    } else {
        0.0_f64
    };
    let rev_count = scoped_revision_count(view, ledger);
    let latest_rev = latest_scoped_revision(view, ledger);
    let flow_count = scoped_flow_count(view);
    let hottest_handoff = view.flow.hottest_for_work(view.scope_work);
    let hottest_live = ordered.first().copied().filter(|pr| pr.state.is_live());
    let hottest_rate = hottest_live
        .and_then(|pr| state.trace(&pr.id))
        .map(|t| t.bytes_per_sec)
        .unwrap_or(0.0_f32);
    let current_mode = state.mode;
    let total_w = ui.available_width();
    let ultra_tabs = total_w < 680.0_f32;
    let compact_tabs = total_w < 980.0_f32;

    let mut left_open_mode: Option<DockMode> = None;
    let mut left_focus_persona: Option<String> = None;
    let mut left_open_rev: Option<(u64, String)> = None;
    let mut left_inspect_flow: Option<(u64, String)> = None;
    let mut right_size: Option<DockSize> = None;

    egui::Sides::new()
        .height(26.0_f32)
        .spacing(8.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                ui.spacing_mut().item_spacing.x = if ultra_tabs { 4.0_f32 } else { 6.0_f32 };
                paint_live_status_dot(ui, any_live, time, p, bg);

                let live_tab_lbl = if compact_tabs { "Live" } else { "Live & Changes" };
                let flow_tab_lbl = if ultra_tabs {
                    "Flow".to_owned()
                } else if compact_tabs {
                    if flow_count > 0 {
                        format!("Flow ({flow_count})")
                    } else {
                        "Flow".to_owned()
                    }
                } else if flow_count > 0 {
                    format!("Flow & Outputs ({flow_count})")
                } else {
                    "Flow & Outputs".to_owned()
                };
                let delta_tab_lbl = if ultra_tabs {
                    if rev_count > 0 {
                        format!("Δ {rev_count}")
                    } else {
                        "Δ".to_owned()
                    }
                } else if compact_tabs {
                    if rev_count > 0 {
                        format!("Changes ({rev_count})")
                    } else {
                        "Changes".to_owned()
                    }
                } else if rev_count > 0 {
                    format!("Delta Sequence ({rev_count})")
                } else {
                    "Delta Sequence".to_owned()
                };
                let log_tab_lbl = if compact_tabs { "Log" } else { "Raw Log" };

                if dock_tab_btn(
                    ui,
                    live_tab_lbl,
                    current_mode == DockMode::LiveAndChanges,
                    if any_live { TEAL } else { p.accent },
                    p,
                    dark,
                    bg,
                )
                .on_hover_text("Open Live & Changes dock")
                .clicked()
                {
                    left_open_mode = Some(DockMode::LiveAndChanges);
                }
                if dock_tab_btn(
                    ui,
                    &flow_tab_lbl,
                    current_mode == DockMode::FlowAndOutputs,
                    p.blue,
                    p,
                    dark,
                    bg,
                )
                .on_hover_text("Open interactive Signal-Flow Relay & Command Output Inspector")
                .clicked()
                {
                    left_open_mode = Some(DockMode::FlowAndOutputs);
                }
                if dock_tab_btn(
                    ui,
                    &delta_tab_lbl,
                    current_mode == DockMode::DeltaSequence,
                    p.amber,
                    p,
                    dark,
                    bg,
                )
                .on_hover_text("Open visual Delta Sequence filmstrip")
                .clicked()
                {
                    left_open_mode = Some(DockMode::DeltaSequence);
                }
                if dock_tab_btn(
                    ui,
                    log_tab_lbl,
                    current_mode == DockMode::RawLog,
                    p.muted,
                    p,
                    dark,
                    bg,
                )
                .on_hover_text("Open Raw Activity Log")
                .clicked()
                {
                    left_open_mode = Some(DockMode::RawLog);
                }

                // Vertical divider between tabs and live snippet
                if ui.available_width() < 28.0_f32 {
                    return;
                }
                let (sep_r, _) = ui.allocate_exact_size(vec2(1.0_f32, 14.0_f32), Sense::hover());
                ui.painter().line_segment(
                    [
                        pos2(sep_r.center().x, sep_r.top()),
                        pos2(sep_r.center().x, sep_r.bottom()),
                    ],
                    Stroke::new(1.0_f32, p.hairline),
                );

                let prefer_handoff = hottest_handoff.is_some_and(|hh| {
                    latest_rev.is_none_or(|rev| hh.created >= rev.created)
                });

                if let Some(person) = hottest_live {
                    let hue = view.color(&person.id);
                    let ink = p.ink_on(hue, bg);
                    if ui.available_width() >= 96.0_f32 {
                        paint_micro_cadence_spark(
                            ui,
                            state.trace(&person.id),
                            person,
                            hue,
                            time,
                            p,
                            dark,
                        );
                    } else {
                        let (dot_r, _) =
                            ui.allocate_exact_size(vec2(6.0_f32, 6.0_f32), Sense::hover());
                        ui.painter().circle_filled(dot_r.center(), 3.0_f32, ink);
                    }

                    let name_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(&person.label)
                                    .size(11.5_f32)
                                    .strong()
                                    .color(ink),
                            )
                            .extend()
                            .selectable(false),
                        )
                        .interact(Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if name_resp.clicked() {
                        left_focus_persona = Some(person.id.clone());
                        left_open_mode = Some(DockMode::LiveAndChanges);
                    }

                    let snippet_text = if let Some(draft) = person
                        .live_draft
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    {
                        live_tail_one_line(draft, 54)
                    } else if let Some((chip_txt, _)) = format_tool_activity_chip(person, 54) {
                        chip_txt
                    } else if !person.doing.trim().is_empty() {
                        clip(person.doing.trim(), 54)
                    } else {
                        person.state.label().to_owned()
                    };
                    let is_streaming_draft = person
                        .live_draft
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty());
                    let snip_resp = if is_streaming_draft {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            &snippet_text,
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
                                color: phosphor_caret_color(hue, time, p),
                                ..Default::default()
                            },
                        );
                        ui.add(egui::Label::new(job).truncate().selectable(false))
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&snippet_text).size(11.5_f32).color(p.text),
                            )
                            .truncate()
                            .selectable(false),
                        )
                    }
                    .interact(Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("Click to focus persona & open Live Dock");
                    if snip_resp.clicked() {
                        left_focus_persona = Some(person.id.clone());
                        left_open_mode = Some(DockMode::LiveAndChanges);
                    }

                    if hottest_rate >= 1.0_f32 {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format_rate(hottest_rate))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.ink_on(TEAL, bg)),
                            )
                            .extend()
                            .selectable(false),
                        );
                    } else if person.stream_bytes > 0 {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format_bytes(person.stream_bytes))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.ink_on(TEAL, bg)),
                            )
                            .extend()
                            .selectable(false),
                        );
                    }
                } else if prefer_handoff {
                    if let Some(hh) = hottest_handoff {
                        let from_lbl = actor_display_name(view, &hh.from, false);
                        let to_lbl = if view.model.persona(&hh.to).is_some() {
                            view.model.label(&hh.to).to_owned()
                        } else {
                            hh.to.clone()
                        };
                        let from_hue = actor_tone(view, &hh.from, false, p);
                        let (dot_r, _) =
                            ui.allocate_exact_size(vec2(6.0_f32, 6.0_f32), Sense::hover());
                        ui.painter()
                            .circle_filled(dot_r.center(), 2.8_f32, p.ink_on(from_hue, bg));
                        let route_txt = format!("{from_lbl} → {to_lbl}");
                        let body_txt = format!("· {}", clip(&hh.snippet, 54));
                        let r1 = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(&route_txt)
                                        .size(11.0_f32)
                                        .strong()
                                        .color(p.ink_on(p.blue, bg)),
                                )
                                .extend()
                                .selectable(false),
                            )
                            .interact(Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand);
                        let r2 = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(&body_txt).size(11.0_f32).color(p.text),
                                )
                                .truncate()
                                .selectable(false),
                            )
                            .interact(Sense::click())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{route_txt} ({})\n{}\nClick to inspect in Flow & Outputs",
                                hh.kind_badge, hh.snippet
                            ));
                        if r1.clicked() || r2.clicked() {
                            left_inspect_flow = Some((hh.relay_id, hh.from.clone()));
                        }
                    }
                } else if let Some(rev) = latest_rev {
                    let delta = delta_service.get_or_request(rev.delta_key(), Priority::Visible);
                    let persona_hue = if rev.persona_id.is_empty() {
                        p.accent
                    } else {
                        view.color(&rev.persona_id)
                    };
                    let (thumb_r, thumb_resp) =
                        ui.allocate_exact_size(vec2(30.0_f32, 18.0_f32), Sense::click());
                    delta::ui::paint_delta_mini_thumb(
                        ui,
                        thumb_r,
                        rev,
                        delta.as_deref(),
                        delta_service,
                        persona_hue,
                        p,
                        dark,
                    );
                    let headline = revision_headline_text(rev, delta.as_deref());
                    let badge = rev.rev_badge();
                    let label_txt = format!("{} {badge} · {}", rev.short_name(), clip(&headline, 54));
                    let lbl_resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(&label_txt).size(11.5_f32).color(p.text),
                            )
                            .truncate()
                            .selectable(false),
                        )
                        .interact(Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{} ({badge})\n{headline}\nClick to open visual diff on Stage Canvas",
                            rev.current.path
                        ));
                    if thumb_resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
                        || lbl_resp.clicked()
                    {
                        left_open_rev = Some((rev.id, rev.persona_id.clone()));
                    }
                } else {
                    let quiet_txt = if ordered.len() == 1 {
                        "1 mind · quiet".to_owned()
                    } else {
                        format!("{} minds · quiet", ordered.len())
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(quiet_txt)
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted),
                        )
                        .truncate()
                        .selectable(false),
                    );
                }
            },
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                if theater_pill_btn(ui, "Expand ↗", false, p.accent, p, dark)
                    .on_hover_text("Expand Live Dock to full Stage view")
                    .clicked()
                {
                    right_size = Some(DockSize::Expanded);
                }
                if theater_pill_btn(
                    ui,
                    "▴ Dock",
                    true,
                    if any_live { TEAL } else { p.accent },
                    p,
                    dark,
                )
                .on_hover_text("Restore Always-Live Bottom Dock")
                .clicked()
                {
                    right_size = Some(DockSize::Docked);
                }
            },
        );

    if let Some(pid) = left_focus_persona {
        *focus = Focus::Persona(pid);
    }
    if let Some((relay_id, pid)) = left_inspect_flow {
        if !pid.is_empty() && view.model.persona(&pid).is_some() {
            *focus = Focus::Persona(pid);
        }
        actions.push(Action::InspectFlowRelay {
            relay_id,
            expand: false,
        });
    }
    if let Some((rev_id, pid)) = left_open_rev {
        if !pid.is_empty() {
            *focus = Focus::Persona(pid);
        }
        state.selected_delta_rev = Some(rev_id);
        output.select_revision = Some(rev_id);
        output.open_delta_on_stage = Some(rev_id);
    }
    if let Some(mode) = left_open_mode {
        state.mode = mode;
        state.set_size(DockSize::Docked);
    }
    if let Some(sz) = right_size {
        state.set_size(sz);
    }
    output
}

#[allow(dead_code, clippy::too_many_arguments)]
fn show_live_dock_body(
    ui: &mut Ui,
    in_central_panel: bool,
    view: &View,
    state: &mut StreamMonitorState,
    timeline_state: &mut super::timeline::State,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    selected_rev_id: Option<u64>,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
    bg: Color32,
) -> DockOutput {
    let mut output = DockOutput::default();
    let model = view.model;
    let ordered = ordered_personas(view);
    let live_n = ordered.iter().filter(|pr| pr.state.is_live()).count();
    let any_live = live_n > 0;
    let total_bps = state.total_bytes_per_sec(model);
    let time = if state.is_animating(model, ui.input(|i| i.time)) {
        ui.input(|i| i.time)
    } else {
        0.0_f64
    };
    let scoped_rev_count = scoped_revision_count(view, ledger);
    let scoped_flow_n = scoped_flow_count(view);

    // Build DeltaSequence persona filter items ONLY when in DeltaSequence (O(1) when unscoped!).
    let delta_persona_items: Vec<(String, String, usize)> =
        if state.mode == DockMode::DeltaSequence {
            match view.scope_work {
                None => ledger
                    .persona_counts
                    .iter()
                    .filter(|(pid, cnt)| !pid.is_empty() && *cnt > 0)
                    .map(|(pid, cnt)| (pid.clone(), model.label(pid).to_owned(), *cnt))
                    .collect(),
                Some(wid) => {
                    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
                    for &idx in ledger.work_revision_indices(wid) {
                        if let Some(rev) = ledger.revisions.get(idx) {
                            if !rev.persona_id.is_empty() {
                                *counts.entry(rev.persona_id.as_str()).or_insert(0) += 1;
                            }
                        }
                    }
                    counts
                        .into_iter()
                        .map(|(pid, cnt)| (pid.to_owned(), model.label(pid).to_owned(), cnt))
                        .collect()
                }
            }
        } else {
            Vec::new()
        };

    // Header bar (24px fixed height).
    // Lay out right-side controls FIRST in `Layout::right_to_left`, then strictly
    // clip left-side tabs & status inside the guaranteed remaining `left_w` so left
    // tabs and right buttons can NEVER overlap even on narrow viewports (`780×560`).
    let hdr_bar_w = ui.available_width().max(200.0_f32);
    let hdr_bar_h = 24.0_f32;
    let mut inline_persona_chips = false;

    let mut next_mode: Option<DockMode> = None;
    let mut next_size: Option<DockSize> = None;
    let mut next_persona_filter: Option<Option<String>> = None;
    let mut toggle_live_only = false;
    let mut toggle_delta_order = false;
    let mut toggle_flow_order = false;
    let mut toggle_flow_follow = false;

    ui.allocate_ui_with_layout(
        vec2(hdr_bar_w, hdr_bar_h),
        egui::Layout::right_to_left(Align::Center),
        |ui| {
            ui.set_width(hdr_bar_w);
            ui.set_min_height(hdr_bar_h);
            ui.set_max_height(hdr_bar_h);
            ui.spacing_mut().item_spacing.x = 5.0_f32;

            if in_central_panel {
                if theater_pill_btn(ui, "Ticker ▾", false, p.muted, p, dark)
                    .on_hover_text("Minimize to 34px bottom ticker")
                    .clicked()
                {
                    next_size = Some(DockSize::Ticker);
                }
                if theater_pill_btn(ui, "↙ Dock", true, p.accent, p, dark)
                    .on_hover_text("Return dock to bottom strip & show Stage Canvas")
                    .clicked()
                {
                    next_size = Some(DockSize::Docked);
                }
            } else {
                if theater_pill_btn(ui, "Expand ↗", false, p.accent, p, dark)
                    .on_hover_text("Expand Live Dock into Stage Canvas (no popup)")
                    .clicked()
                {
                    next_size = Some(DockSize::Expanded);
                }
                if theater_pill_btn(ui, "Ticker ▾", false, p.muted, p, dark)
                    .on_hover_text("Collapse to 34px bottom live ticker")
                    .clicked()
                {
                    next_size = Some(DockSize::Ticker);
                }
            }

            // Secondary mode filter/order pills only when the bar has enough breathing room.
            if hdr_bar_w >= 620.0_f32 {
                if state.mode == DockMode::LiveAndChanges
                    && live_n > 0
                    && live_n < ordered.len()
                {
                    let filter_lbl = if state.filter_live_only {
                        format!("Live ({live_n})")
                    } else {
                        format!("All ({})", ordered.len())
                    };
                    if theater_pill_btn(
                        ui,
                        &filter_lbl,
                        state.filter_live_only,
                        TEAL,
                        p,
                        dark,
                    )
                    .on_hover_text("Toggle between actively working personas and all")
                    .clicked()
                    {
                        toggle_live_only = true;
                    }
                } else if state.mode == DockMode::FlowAndOutputs {
                    if scoped_flow_n > 1 {
                        let order_lbl = if state.flow_newest_first {
                            "Newest ▾"
                        } else {
                            "Chrono →"
                        };
                        if theater_pill_btn(ui, order_lbl, false, p.blue, p, dark)
                            .on_hover_text(
                                "Switch between chronological baton order and newest-first",
                            )
                            .clicked()
                        {
                            toggle_flow_order = true;
                        }
                    }
                    if scoped_flow_n > 0 && hdr_bar_w >= 760.0_f32 {
                        if theater_pill_btn(
                            ui,
                            "Follow live",
                            state.flow_follow_live,
                            TEAL,
                            p,
                            dark,
                        )
                        .on_hover_text("Auto-follow the newest command or handoff")
                        .clicked()
                        {
                            toggle_flow_follow = true;
                        }
                    }
                } else if state.mode == DockMode::DeltaSequence && scoped_rev_count > 1 {
                    let order_lbl = if state.delta_newest_first {
                        "Newest ▾"
                    } else {
                        "Chrono ▴"
                    };
                    if theater_pill_btn(ui, order_lbl, false, p.amber, p, dark)
                        .on_hover_text("Switch between newest-first and chronological order")
                        .clicked()
                    {
                        toggle_delta_order = true;
                    }
                }
            }

            // Left-side mode tabs & status readout strictly bounded to guaranteed remaining width.
            let left_w = (ui.available_width() - 6.0_f32).max(0.0_f32);
            if left_w > 24.0_f32 {
                ui.allocate_ui_with_layout(
                    vec2(left_w, hdr_bar_h),
                    egui::Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_width(left_w);
                        ui.set_min_height(hdr_bar_h);
                        ui.set_max_height(hdr_bar_h);
                        ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));

                        let ultra_tabs = left_w < 305.0_f32;
                        let compact_tabs = left_w < 470.0_f32;
                        ui.spacing_mut().item_spacing.x =
                            if ultra_tabs { 3.5_f32 } else { 5.5_f32 };

                        paint_live_status_dot(ui, any_live, time, p, bg);

                        // Segmented mode tabs across 3 clean width tiers
                        let live_lbl = if compact_tabs {
                            "Live"
                        } else {
                            "Live & Changes"
                        };
                        let flow_lbl = if ultra_tabs {
                            "Flow".to_owned()
                        } else if compact_tabs {
                            if scoped_flow_n > 0 {
                                format!("Flow ({scoped_flow_n})")
                            } else {
                                "Flow".to_owned()
                            }
                        } else if scoped_flow_n > 0 {
                            format!("Flow & Outputs ({scoped_flow_n})")
                        } else {
                            "Flow & Outputs".to_owned()
                        };
                        let delta_lbl = if ultra_tabs {
                            if scoped_rev_count > 0 {
                                format!("Δ {scoped_rev_count}")
                            } else {
                                "Δ".to_owned()
                            }
                        } else if compact_tabs {
                            if scoped_rev_count > 0 {
                                format!("Changes ({scoped_rev_count})")
                            } else {
                                "Changes".to_owned()
                            }
                        } else if scoped_rev_count > 0 {
                            format!("Delta Sequence ({scoped_rev_count})")
                        } else {
                            "Delta Sequence".to_owned()
                        };
                        let log_lbl = if compact_tabs { "Log" } else { "Raw Log" };

                        if dock_tab_btn(
                            ui,
                            live_lbl,
                            state.mode == DockMode::LiveAndChanges,
                            if any_live { TEAL } else { p.accent },
                            p,
                            dark,
                            bg,
                        )
                        .on_hover_text("Live & Changes")
                        .clicked()
                        {
                            next_mode = Some(DockMode::LiveAndChanges);
                        }
                        if dock_tab_btn(
                            ui,
                            &flow_lbl,
                            state.mode == DockMode::FlowAndOutputs,
                            p.blue,
                            p,
                            dark,
                            bg,
                        )
                        .on_hover_text(
                            "Visual signal-flow relays, passing chains & full command output inspector",
                        )
                        .clicked()
                        {
                            next_mode = Some(DockMode::FlowAndOutputs);
                        }
                        if dock_tab_btn(
                            ui,
                            &delta_lbl,
                            state.mode == DockMode::DeltaSequence,
                            p.amber,
                            p,
                            dark,
                            bg,
                        )
                        .on_hover_text("Visual Delta Sequence filmstrip")
                        .clicked()
                        {
                            next_mode = Some(DockMode::DeltaSequence);
                        }
                        if dock_tab_btn(
                            ui,
                            log_lbl,
                            state.mode == DockMode::RawLog,
                            p.muted,
                            p,
                            dark,
                            bg,
                        )
                        .on_hover_text("Raw Activity Log")
                        .clicked()
                        {
                            next_mode = Some(DockMode::RawLog);
                        }

                        // Live throughput / flow / visual changes meta readout when space remains
                        if ui.available_width() >= 112.0_f32 {
                            let (status_meta, status_col) =
                                if live_n > 0 && total_bps >= 1.0_f32 {
                                    (
                                        format!("{live_n} live · {}", format_rate(total_bps)),
                                        p.ink_on(TEAL, bg),
                                    )
                                } else if live_n > 0 {
                                    (format!("{live_n} live"), p.ink_on(TEAL, bg))
                                } else if state.mode == DockMode::FlowAndOutputs {
                                    (
                                        format!(
                                            "{} cmd · {} pass",
                                            view.flow.total_commands, view.flow.total_passing
                                        ),
                                        p.ink_on(p.blue, bg),
                                    )
                                } else if scoped_rev_count > 0 {
                                    (
                                        format!(
                                            "{scoped_rev_count} visual {}",
                                            if scoped_rev_count == 1 {
                                                "change"
                                            } else {
                                                "changes"
                                            }
                                        ),
                                        p.muted,
                                    )
                                } else if ordered.len() == 1 {
                                    ("1 mind · quiet".to_owned(), p.muted)
                                } else {
                                    (format!("{} minds · quiet", ordered.len()), p.muted)
                                };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(status_meta)
                                        .monospace()
                                        .size(10.0_f32)
                                        .color(status_col),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        }

                        // Inline persona filter chips when wide in DeltaSequence
                        if state.mode == DockMode::DeltaSequence
                            && !delta_persona_items.is_empty()
                            && ui.available_width() >= 250.0_f32
                            && delta_persona_items.len() <= 5
                        {
                            inline_persona_chips = true;
                            let (sep_r, _) =
                                ui.allocate_exact_size(vec2(1.0_f32, 13.0_f32), Sense::hover());
                            ui.painter().line_segment(
                                [
                                    pos2(sep_r.center().x, sep_r.top()),
                                    pos2(sep_r.center().x, sep_r.bottom()),
                                ],
                                Stroke::new(1.0_f32, p.hairline),
                            );
                            if let Some(pick) = paint_persona_filter_chips(
                                ui,
                                view,
                                state.persona_filter.as_deref(),
                                scoped_rev_count,
                                &delta_persona_items,
                                false,
                                p,
                                dark,
                            ) {
                                next_persona_filter = Some(pick);
                            }
                        }
                    },
                );
            }
        },
    );

    if let Some(m) = next_mode {
        state.mode = m;
    }
    if let Some(sz) = next_size {
        state.set_size(sz);
    }
    if let Some(pf) = next_persona_filter {
        state.persona_filter = pf;
    }
    if toggle_live_only {
        state.filter_live_only = !state.filter_live_only;
    }
    if toggle_delta_order {
        state.delta_newest_first = !state.delta_newest_first;
    }
    if toggle_flow_order {
        state.flow_newest_first = !state.flow_newest_first;
        state.last_scrolled_flow_id = None;
    }
    if toggle_flow_follow {
        state.flow_follow_live = !state.flow_follow_live;
        if state.flow_follow_live {
            state.last_scrolled_flow_id = None;
        }
    }

    // Secondary persona filter strip when in DeltaSequence and chips didn't fit inline
    if state.mode == DockMode::DeltaSequence
        && !inline_persona_chips
        && !delta_persona_items.is_empty()
    {
        ui.add_space(4.0_f32);
        let mut strip_pick: Option<Option<String>> = None;
        egui::ScrollArea::horizontal()
            .id_salt("stage-delta-persona-filter-scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(20.0_f32);
                    ui.set_max_height(20.0_f32);
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    strip_pick = paint_persona_filter_chips(
                        ui,
                        view,
                        state.persona_filter.as_deref(),
                        scoped_rev_count,
                        &delta_persona_items,
                        hdr_bar_w < 780.0_f32,
                        p,
                        dark,
                    );
                });
            });
        if let Some(pf) = strip_pick {
            state.persona_filter = pf;
        }
    }

    ui.add_space(5.0_f32);

    match state.mode {
        DockMode::LiveAndChanges => {
            show_mode_live_and_changes(
                ui,
                in_central_panel,
                view,
                state,
                &ordered,
                scoped_rev_count,
                ledger,
                delta_service,
                selected_rev_id,
                time,
                focus,
                actions,
                &mut output,
                p,
                dark,
            );
        }
        DockMode::FlowAndOutputs => {
            show_mode_flow_and_outputs(
                ui,
                in_central_panel,
                view,
                state,
                focus,
                actions,
                p,
                dark,
            );
        }
        DockMode::DeltaSequence => {
            show_mode_delta_sequence(
                ui,
                in_central_panel,
                view,
                state,
                ledger,
                delta_service,
                selected_rev_id,
                focus,
                &mut output,
                p,
                dark,
            );
        }
        DockMode::RawLog => {
            super::timeline::show_embedded(ui, view, timeline_state, focus, actions);
        }
    }

    output
}

#[allow(dead_code)]
fn paint_live_status_dot(ui: &mut Ui, any_live: bool, time: f64, p: theme::Palette, bg: Color32) {
    let dot_col = if any_live {
        let breath = 0.45_f32 + 0.55_f32 * (((time * 3.2_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
        p.ink_on(TEAL, bg).gamma_multiply(breath)
    } else {
        p.muted
    };
    let (dot_r, _) = ui.allocate_exact_size(vec2(8.0_f32, 8.0_f32), Sense::hover());
    if any_live {
        ui.painter()
            .circle_filled(dot_r.center(), 4.2_f32, dot_col.gamma_multiply(0.24_f32));
    }
    ui.painter().circle_filled(dot_r.center(), 2.6_f32, dot_col);
}

#[allow(dead_code)]
fn dock_tab_btn(
    ui: &mut Ui,
    label: &str,
    active: bool,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
    bg: Color32,
) -> egui::Response {
    let fill = if active {
        p.panel
            .lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.13_f32 })
    } else {
        bg.lerp_to_gamma(p.field, 0.72_f32)
    };
    let ink = if active {
        p.ink_on(tone, fill)
    } else {
        p.muted
    };
    let stroke = if active {
        Stroke::new(1.0_f32, p.border_for(tone))
    } else {
        Stroke::new(0.7_f32, p.hairline)
    };
    let mut rt = RichText::new(label).monospace().size(10.0_f32).color(ink);
    if active {
        rt = rt.strong();
    }
    ui.add(
        egui::Button::new(rt)
            .small()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(7))
            .min_size(vec2(0.0_f32, 20.0_f32))
            .wrap_mode(TextWrapMode::Extend),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

#[allow(dead_code)]
fn paint_persona_filter_chips(
    ui: &mut Ui,
    view: &View,
    current_filter: Option<&str>,
    total_count: usize,
    items: &[(String, String, usize)],
    compact: bool,
    p: theme::Palette,
    dark: bool,
) -> Option<Option<String>> {
    let mut picked: Option<Option<String>> = None;
    let all_active = current_filter.is_none();
    let all_lbl = if compact {
        "All".to_owned()
    } else {
        format!("All ({total_count})")
    };
    if theater_pill_btn(ui, &all_lbl, all_active, p.accent, p, dark).clicked() && !all_active {
        picked = Some(None);
    }
    let name_cap = if compact { 8 } else { 14 };
    for (pid, label, cnt) in items {
        let active = current_filter == Some(pid.as_str());
        let hue = view.color(pid);
        let chip_lbl = format!("{} ({cnt})", clip(label, name_cap));
        if theater_pill_btn(ui, &chip_lbl, active, hue, p, dark).clicked() {
            picked = Some(if active { None } else { Some(pid.clone()) });
        }
    }
    picked
}

#[derive(Default)]
struct MindCardInteraction {
    focus_persona: bool,
    open_rejection_seq: Option<i64>,
    open_rev_id: Option<u64>,
    inspect_flow_relay: Option<(u64, bool)>,
    open_persona_flow: Option<String>,
    toggle_strip_pref: Option<CardStripKind>,
}

fn apply_mind_card_interaction(
    persona_id: &str,
    interaction: MindCardInteraction,
    view: &View,
    state: &mut StreamMonitorState,
    focus: &mut Focus,
    actions: &mut Actions,
    mut output: Option<&mut DockOutput>,
) {
    if let Some(pref) = interaction.toggle_strip_pref {
        state.card_strip_pref.insert(persona_id.to_owned(), pref);
    }
    if let Some(seq) = interaction.open_rejection_seq {
        *focus = Focus::Persona(persona_id.to_owned());
        actions.push(Action::OpenRejection(seq));
    } else if let Some((relay_id, expand)) = interaction.inspect_flow_relay {
        *focus = Focus::Persona(persona_id.to_owned());
        actions.push(Action::InspectFlowRelay { relay_id, expand });
    } else if let Some(pid) = interaction.open_persona_flow {
        *focus = Focus::Persona(pid.clone());
        state.mode = DockMode::FlowAndOutputs;
        state.persona_filter = Some(pid.clone());
        state.flow_kind_filter = FlowKindFilter::All;
        state.flow_follow_live = false;
        state.last_scrolled_flow_id = None;
        let latest_for_p = view
            .flow
            .persona(&pid)
            .and_then(|fp| {
                fp.last_passed_relay_id
                    .or_else(|| fp.live_command.as_ref().map(|c| c.id))
                    .or_else(|| fp.last_command.as_ref().map(|c| c.id))
            })
            .or_else(|| {
                view.flow
                    .persona_relay_indices(&pid)
                    .last()
                    .and_then(|&idx| view.flow.relays.get(idx))
                    .map(|r| r.id)
            });
        if let Some(rid) = latest_for_p {
            state.selected_flow_id = Some(rid);
        }
        if state.size == DockSize::Ticker {
            state.set_size(DockSize::Docked);
        }
    } else if let Some(rev_id) = interaction.open_rev_id {
        *focus = Focus::Persona(persona_id.to_owned());
        if let Some(out) = output.as_deref_mut() {
            out.select_revision = Some(rev_id);
            out.open_delta_on_stage = Some(rev_id);
        }
    } else if interaction.focus_persona {
        *focus = Focus::Persona(persona_id.to_owned());
    }
}

#[allow(dead_code)]
fn mind_card_width_for_row(avail_w: f32, count: usize, gap: f32, single_max: f32) -> f32 {
    let usable_w = (avail_w - 4.0_f32).max(200.0_f32);
    let soft_floor = 244.0_f32;
    if count <= 1 {
        return usable_w.floor().min(single_max).max(soft_floor.min(usable_w));
    }
    let all_w = ((avail_w - gap * (count - 1) as f32 - 4.0_f32) / count as f32).floor();
    if all_w >= soft_floor {
        let max_w = if count == 2 { 440.0_f32 } else { 404.0_f32 };
        return all_w.min(max_w);
    }
    for cols in [4usize, 3, 2, 1] {
        if cols >= count {
            continue;
        }
        let w = ((avail_w - gap * (cols - 1) as f32 - 4.0_f32) / cols as f32).floor();
        if w >= 252.0_f32 {
            let max_w = match cols {
                1 => single_max,
                2 => 440.0_f32,
                _ => 404.0_f32,
            };
            return w.min(max_w);
        }
    }
    usable_w.floor().min(single_max).max(soft_floor.min(usable_w))
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LatestChangeSourceTag {
    Shared,
    Asset,
    SharedAndAsset,
}

#[allow(dead_code)]
impl LatestChangeSourceTag {
    fn from_source(source: &RevisionSource) -> Self {
        match source {
            RevisionSource::Workspace { .. } => Self::Shared,
            RevisionSource::Asset { .. } => Self::Asset,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Shared => "Shared",
            Self::Asset => "Asset",
            Self::SharedAndAsset => "Shared + Asset",
        }
    }

    fn tooltip_label(self) -> &'static str {
        match self {
            Self::Shared => "Shared workspace",
            Self::Asset => "Registered asset",
            Self::SharedAndAsset => "Shared workspace + Registered asset",
        }
    }

    fn tone(self, p: theme::Palette) -> Color32 {
        match self {
            Self::Shared => p.blue,
            Self::Asset => p.amber,
            Self::SharedAndAsset => TEAL,
        }
    }
}

#[allow(dead_code)]
struct LatestChangeCard<'a> {
    rev: &'a FileRevision,
    paired_rev_id: Option<u64>,
    source_tag: LatestChangeSourceTag,
}

#[allow(dead_code)]
impl LatestChangeCard<'_> {
    fn is_selected(&self, active_rev_id: Option<u64>) -> bool {
        active_rev_id.is_some_and(|id| id == self.rev.id || self.paired_rev_id == Some(id))
    }
}

#[allow(dead_code)]
fn revision_stem_key(rev: &FileRevision) -> String {
    let short = rev.short_name();
    let stem = Path::new(short)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(short);
    stem.to_ascii_lowercase()
}

#[allow(dead_code)]
fn collapse_latest_change_pairs<'a>(
    raw_revs: &[&'a FileRevision],
    limit: usize,
) -> (Vec<LatestChangeCard<'a>>, usize) {
    let mut cards: Vec<LatestChangeCard<'a>> = Vec::with_capacity(raw_revs.len().min(limit));
    let mut open_single_idx: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    let mut merged_pairs: usize = 0;

    for &rev in raw_revs {
        let incoming_tag = LatestChangeSourceTag::from_source(&rev.source);
        let digest = rev.current.blob_digest.trim();
        let key = if !digest.is_empty() {
            Some((
                rev.persona_id.trim().to_owned(),
                digest.to_ascii_lowercase(),
                revision_stem_key(rev),
            ))
        } else {
            None
        };

        if let Some(ref k) = key {
            if let Some(&idx) = open_single_idx.get(k) {
                let existing_tag = cards[idx].source_tag;
                if existing_tag != incoming_tag
                    && existing_tag != LatestChangeSourceTag::SharedAndAsset
                {
                    let existing_rev = cards[idx].rev;
                    let existing_has_ext = !existing_rev.ext().is_empty();
                    let incoming_has_ext = !rev.ext().is_empty();
                    let choose_incoming = match (&existing_rev.source, &rev.source) {
                        (RevisionSource::Workspace { .. }, RevisionSource::Asset { .. }) => {
                            (incoming_has_ext || !existing_has_ext)
                                && (rev.previous.is_some() || existing_rev.previous.is_none())
                        }
                        (RevisionSource::Asset { .. }, RevisionSource::Workspace { .. }) => {
                            (incoming_has_ext && !existing_has_ext)
                                || (rev.previous.is_some() && existing_rev.previous.is_none())
                        }
                        _ => false,
                    };
                    if choose_incoming {
                        cards[idx].paired_rev_id = Some(existing_rev.id);
                        cards[idx].rev = rev;
                    } else {
                        cards[idx].paired_rev_id = Some(rev.id);
                    }
                    cards[idx].source_tag = LatestChangeSourceTag::SharedAndAsset;
                    open_single_idx.remove(k);
                    merged_pairs = merged_pairs.saturating_add(1);
                    continue;
                }
            }
        }

        if cards.len() >= limit {
            continue;
        }
        let idx = cards.len();
        cards.push(LatestChangeCard {
            rev,
            paired_rev_id: None,
            source_tag: incoming_tag,
        });
        if let Some(k) = key {
            open_single_idx.entry(k).or_insert(idx);
        }
    }

    (cards, merged_pairs)
}

#[allow(dead_code, clippy::too_many_arguments)]
fn show_mode_live_and_changes(
    ui: &mut Ui,
    in_central_panel: bool,
    view: &View,
    state: &mut StreamMonitorState,
    ordered: &[&PersonaNow],
    scoped_rev_count: usize,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    selected_rev_id: Option<u64>,
    time: f64,
    focus: &mut Focus,
    actions: &mut Actions,
    output: &mut DockOutput,
    p: theme::Palette,
    dark: bool,
) {
    let any_live = ordered.iter().any(|pr| pr.state.is_live());
    let visible: Vec<&PersonaNow> = if state.filter_live_only && any_live {
        ordered.iter().copied().filter(|pr| pr.state.is_live()).collect()
    } else {
        ordered.to_vec()
    };
    let raw_latest_revs: Vec<&FileRevision> = match view.scope_work {
        Some(wid) => ledger.latest_for_work(wid, 48),
        None => ledger.latest_revisions(48),
    };
    let (latest_cards, merged_pairs) = collapse_latest_change_pairs(&raw_latest_revs, 24);
    let latest_changes_count = scoped_rev_count
        .saturating_sub(merged_pairs)
        .max(latest_cards.len());
    let active_selected_rev = selected_rev_id.or(state.selected_delta_rev);

    if visible.is_empty() && latest_cards.is_empty() {
        ui.label(
            RichText::new("No personas or visual file changes in this workspace scope yet.")
                .size(12.0_f32)
                .color(p.muted),
        );
        return;
    }

    let avail_w = ui.available_width().max(260.0_f32);
    let avail_h = if in_central_panel {
        ui.available_height().max(144.0_f32)
    } else {
        ui.available_height().max(1.0_f32)
    };
    let use_split = avail_w >= 960.0_f32 && !latest_cards.is_empty() && !visible.is_empty();
    let mut card_interactions: Vec<(String, MindCardInteraction)> = Vec::new();

    if use_split {
        let sep_w = 11.0_f32;
        let left_w = ((avail_w - sep_w) * 0.56_f32).floor().max(320.0_f32);
        let right_w = (avail_w - left_w - sep_w).max(260.0_f32);
        let sub_hdr_h = 16.0_f32;
        let mut jump_to_sequence = false;

        ui.allocate_ui_with_layout(
            vec2(avail_w, avail_h),
            egui::Layout::left_to_right(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.x = 0.0_f32;

                // Left 56%: Live Persona Streams
                ui.allocate_ui_with_layout(
                    vec2(left_w, avail_h),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        ui.set_min_height(avail_h);
                        ui.set_max_height(avail_h);
                        ui.spacing_mut().item_spacing.y = 4.0_f32;

                        ui.allocate_ui_with_layout(
                            vec2(left_w, sub_hdr_h),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_width(left_w);
                                ui.set_min_height(sub_hdr_h);
                                ui.set_max_height(sub_hdr_h);
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.label(
                                    RichText::new(format!("LIVE MINDS · {}", visible.len()))
                                        .monospace()
                                        .size(9.5_f32)
                                        .strong()
                                        .extra_letter_spacing(0.8_f32)
                                        .color(if any_live { p.ink(TEAL) } else { p.muted }),
                                );
                            },
                        );

                        let pane_scroll_h = ui.available_height().max(0.0_f32);
                        if in_central_panel && pane_scroll_h >= 360.0_f32 {
                            let card_h = 236.0_f32;
                            let card_w = (left_w - 10.0_f32).max(280.0_f32);
                            egui::ScrollArea::vertical()
                                .id_salt("stage-live-minds-expanded-vscroll")
                                .max_height(pane_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 8.0_f32;
                                    for &person in &visible {
                                        let p_rev = latest_scoped_for_persona(view, ledger, &person.id);
                                        let pref = state.card_strip_pref.get(&person.id).copied();
                                        let inter = paint_mind_card_with_delta(
                                            ui,
                                            view,
                                            person,
                                            state.trace(&person.id),
                                            p_rev,
                                            Some(delta_service),
                                            pref,
                                            card_w,
                                            card_h,
                                            time,
                                            focus,
                                            p,
                                            dark,
                                        );
                                        card_interactions.push((person.id.clone(), inter));
                                    }
                                });
                        } else {
                            let card_h = (pane_scroll_h - 4.0_f32).max(80.0_f32).min(pane_scroll_h);
                            let card_gap = 8.0_f32;
                            let card_w = mind_card_width_for_row(
                                left_w,
                                visible.len(),
                                card_gap,
                                520.0_f32,
                            );
                            egui::ScrollArea::horizontal()
                                .id_salt("stage-live-minds-split-hscroll")
                                .max_height(pane_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = card_gap;
                                        for &person in &visible {
                                            let p_rev =
                                                latest_scoped_for_persona(view, ledger, &person.id);
                                            let pref =
                                                state.card_strip_pref.get(&person.id).copied();
                                            let inter = paint_mind_card_with_delta(
                                                ui,
                                                view,
                                                person,
                                                state.trace(&person.id),
                                                p_rev,
                                                Some(delta_service),
                                                pref,
                                                card_w,
                                                card_h,
                                                time,
                                                focus,
                                                p,
                                                dark,
                                            );
                                            card_interactions.push((person.id.clone(), inter));
                                        }
                                    });
                                });
                        }
                    },
                );

                // Vertical 1px hairline divider between Mind Streams and Latest Visual Deltas
                let (sep_r, _) = ui.allocate_exact_size(vec2(sep_w, avail_h), Sense::hover());
                ui.painter().line_segment(
                    [
                        pos2(sep_r.center().x, sep_r.top() + 2.0_f32),
                        pos2(sep_r.center().x, sep_r.bottom() - 2.0_f32),
                    ],
                    Stroke::new(1.0_f32, p.hairline),
                );

                // Right 44%: Latest Visual Deltas
                ui.allocate_ui_with_layout(
                    vec2(right_w, avail_h),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(right_w);
                        ui.set_min_height(avail_h);
                        ui.set_max_height(avail_h);
                        ui.spacing_mut().item_spacing.y = 4.0_f32;

                        egui::Sides::new()
                            .height(sub_hdr_h)
                            .spacing(6.0_f32)
                            .shrink_left()
                            .show(
                                ui,
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "LATEST CHANGES · {latest_changes_count}"
                                        ))
                                        .monospace()
                                        .size(9.5_f32)
                                        .strong()
                                        .extra_letter_spacing(0.8_f32)
                                        .color(p.ink(p.amber)),
                                    );
                                },
                                |ui| {
                                    let seq_btn = ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Sequence →")
                                                    .monospace()
                                                    .size(9.5_f32)
                                                    .color(p.muted),
                                            )
                                            .small()
                                            .frame(false),
                                        )
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text("Open full Delta Sequence filmstrip");
                                    if seq_btn.clicked() {
                                        jump_to_sequence = true;
                                    }
                                },
                            );

                        let pane_scroll_h = ui.available_height().max(0.0_f32);
                        if in_central_panel && pane_scroll_h >= 360.0_f32 {
                            let cols: usize = if right_w >= 480.0_f32 { 2 } else { 1 };
                            let gap_x = 8.0_f32;
                            let card_w = ((right_w - 10.0_f32 - gap_x * cols.saturating_sub(1) as f32)
                                / cols.max(1) as f32)
                                .max(180.0_f32);
                            let card_h = 176.0_f32;
                            egui::ScrollArea::vertical()
                                .id_salt("stage-latest-changes-expanded-vscroll")
                                .max_height(pane_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 8.0_f32;
                                    for chunk in latest_cards.chunks(cols.max(1)) {
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap_x;
                                            for card in chunk {
                                                paint_clickable_delta_card(
                                                    ui,
                                                    view,
                                                    card,
                                                    delta_service,
                                                    card.is_selected(active_selected_rev),
                                                    card_w,
                                                    card_h,
                                                    focus,
                                                    output,
                                                    p,
                                                    dark,
                                                );
                                            }
                                        });
                                    }
                                });
                        } else {
                            let card_h = (pane_scroll_h - 4.0_f32).max(0.0_f32);
                            let card_w = if latest_cards.len() == 1 {
                                (right_w - 4.0_f32).clamp(220.0_f32, 320.0_f32)
                            } else {
                                244.0_f32.min((right_w - 4.0_f32).max(180.0_f32))
                            };
                            let scroll_out = egui::ScrollArea::horizontal()
                                .id_salt("stage-latest-changes-split-hscroll")
                                .max_height(pane_scroll_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0_f32;
                                        for card in &latest_cards {
                                            paint_clickable_delta_card(
                                                ui,
                                                view,
                                                card,
                                                delta_service,
                                                card.is_selected(active_selected_rev),
                                                card_w,
                                                card_h,
                                                focus,
                                                output,
                                                p,
                                                dark,
                                            );
                                        }
                                    });
                                });
                            let can_scroll_right = scroll_out.content_size.x
                                > scroll_out.inner_rect.width() + 2.0_f32
                                && scroll_out.state.offset.x + scroll_out.inner_rect.width()
                                    < scroll_out.content_size.x - 2.0_f32;
                            if can_scroll_right {
                                paint_right_edge_fade(ui, scroll_out.inner_rect, p.panel);
                            }
                        }
                    },
                );
            },
        );

        for (pid, inter) in card_interactions {
            apply_mind_card_interaction(&pid, inter, view, state, focus, actions, Some(output));
        }
        if jump_to_sequence {
            state.mode = DockMode::DeltaSequence;
        }
        if let Some(rev_id) = output.select_revision {
            state.selected_delta_rev = Some(rev_id);
        }
        return;
    }

    // Unified horizontal gallery (when avail_w < 960px or only one side has items)
    let card_h = (avail_h - 4.0_f32).max(80.0_f32).min(avail_h);
    let card_gap = 8.0_f32;
    let single_max = if latest_cards.is_empty() {
        560.0_f32
    } else {
        404.0_f32
    };
    let mind_card_w = mind_card_width_for_row(avail_w, visible.len(), card_gap, single_max);
    let delta_card_w = 244.0_f32;

    let unified_scroll = egui::ScrollArea::horizontal()
        .id_salt("stage-live-unified-hscroll")
        .max_height(avail_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = card_gap;
                for &person in &visible {
                    let p_rev = latest_scoped_for_persona(view, ledger, &person.id);
                    let pref = state.card_strip_pref.get(&person.id).copied();
                    let inter = paint_mind_card_with_delta(
                        ui,
                        view,
                        person,
                        state.trace(&person.id),
                        p_rev,
                        Some(delta_service),
                        pref,
                        mind_card_w,
                        card_h,
                        time,
                        focus,
                        p,
                        dark,
                    );
                    card_interactions.push((person.id.clone(), inter));
                }

                if !visible.is_empty() && !latest_cards.is_empty() {
                    let (sep_r, _) =
                        ui.allocate_exact_size(vec2(6.0_f32, card_h), Sense::hover());
                    ui.painter().line_segment(
                        [
                            pos2(sep_r.center().x, sep_r.top() + 8.0_f32),
                            pos2(sep_r.center().x, sep_r.bottom() - 8.0_f32),
                        ],
                        Stroke::new(1.0_f32, p.hairline),
                    );
                }

                for card in &latest_cards {
                    paint_clickable_delta_card(
                        ui,
                        view,
                        card,
                        delta_service,
                        card.is_selected(active_selected_rev),
                        delta_card_w,
                        card_h,
                        focus,
                        output,
                        p,
                        dark,
                    );
                }
            });
        });
    if !latest_cards.is_empty() {
        let can_scroll_right = unified_scroll.content_size.x
            > unified_scroll.inner_rect.width() + 2.0_f32
            && unified_scroll.state.offset.x + unified_scroll.inner_rect.width()
                < unified_scroll.content_size.x - 2.0_f32;
        if can_scroll_right {
            paint_right_edge_fade(ui, unified_scroll.inner_rect, p.panel);
        }
    }

    for (pid, inter) in card_interactions {
        apply_mind_card_interaction(&pid, inter, view, state, focus, actions, Some(output));
    }
    if let Some(rev_id) = output.select_revision {
        state.selected_delta_rev = Some(rev_id);
    }
}

fn paint_right_edge_fade(ui: &Ui, viewport: Rect, bg: Color32) {
    let fade_w = 20.0_f32.min(viewport.width() * 0.25_f32);
    if fade_w < 6.0_f32 || viewport.height() < 6.0_f32 {
        return;
    }
    // Egui's ScrollArea expands its content clip rect by `clip_rect_margin` (~3pt = 6px),
    // so scrolled card strokes can poke past `viewport.right()` at 100% alpha. Paint a solid
    // `bg` cap over the overhang immediately after the fade so the edge terminates cleanly.
    let margin = ui.visuals().clip_rect_margin.max(3.0_f32) + 1.0_f32;
    let solid_bg = Color32::from_rgb(bg.r(), bg.g(), bg.b());
    let fade_rect = Rect::from_min_max(
        pos2(viewport.right() - fade_w, viewport.top() - margin),
        pos2(viewport.right(), viewport.bottom() + margin),
    );
    let cap_rect = Rect::from_min_max(
        pos2(viewport.right(), viewport.top() - margin),
        pos2(viewport.right() + margin, viewport.bottom() + margin),
    );
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(fade_rect.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(fade_rect.right_top(), solid_bg);
    mesh.colored_vertex(fade_rect.right_bottom(), solid_bg);
    mesh.colored_vertex(fade_rect.left_bottom(), Color32::TRANSPARENT);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    let extended_clip = Rect::from_min_max(
        pos2(viewport.left(), viewport.top() - margin),
        pos2(viewport.right() + margin, viewport.bottom() + margin),
    );
    let painter = ui.painter().with_clip_rect(extended_clip);
    painter.add(egui::Shape::mesh(mesh));
    painter.rect_filled(cap_rect, CornerRadius::ZERO, solid_bg);
}

#[allow(dead_code)]
fn measure_delta_micro_pill_w(ui: &Ui, text: &str) -> f32 {
    let galley = WidgetText::from(RichText::new(text).monospace().size(9.0_f32)).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    (galley.size().x + 8.0_f32).ceil()
}

#[allow(dead_code)]
fn paint_delta_micro_pill(ui: &mut Ui, text: &str, tone: Color32, p: theme::Palette) {
    let fill = p.wash(tone);
    let ink = p.ink_on(tone, fill);
    let border = p.border_for(tone);
    let galley = WidgetText::from(RichText::new(text).monospace().size(9.0_f32).color(ink))
        .into_galley(
            ui,
            Some(TextWrapMode::Extend),
            f32::INFINITY,
            TextStyle::Small,
        );
    let pad_x = 4.0_f32;
    let pad_y = 1.5_f32;
    let desired = vec2(
        (galley.size().x + pad_x * 2.0_f32).ceil(),
        (galley.size().y + pad_y * 2.0_f32).ceil().max(14.5_f32),
    );
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(4),
        fill,
        Stroke::new(0.75_f32, border),
        StrokeKind::Inside,
    );
    let gsz = galley.size();
    painter.galley(
        pos2(rect.left() + pad_x, rect.center().y - gsz.y * 0.5_f32),
        galley,
        ink,
    );
}

#[allow(dead_code)]
fn paint_bounded_change_label(
    ui: &mut Ui,
    rich: RichText,
    max_w: f32,
    row_h: f32,
    fallback_col: Color32,
) {
    let cap_w = max_w.max(24.0_f32);
    let galley = WidgetText::from(rich).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        cap_w,
        TextStyle::Body,
    );
    let gsz = galley.size();
    let alloc_w = gsz.x.min(cap_w).ceil().max(1.0_f32);
    let (rect, _) = ui.allocate_exact_size(vec2(alloc_w, row_h), Sense::hover());
    ui.painter().galley(
        pos2(rect.left(), rect.center().y - gsz.y * 0.5_f32),
        galley,
        fallback_col,
    );
}

#[allow(dead_code)]
fn format_change_timestamp(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "-".to_owned();
    }
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if now_secs >= unix_secs {
        let elapsed = now_secs - unix_secs;
        if elapsed < 45 {
            return "just now".to_owned();
        }
        if elapsed < 3600 {
            return format!("{}m ago", elapsed / 60);
        }
        if elapsed < 86_400 {
            return format!("{}h ago", elapsed / 3600);
        }
    }
    format!("{} UTC", clock(unix_secs))
}

#[allow(dead_code)]
fn format_change_byte_delta(delta: i64) -> String {
    let sign = if delta > 0 {
        "+"
    } else if delta < 0 {
        "-"
    } else {
        ""
    };
    let mag = delta.unsigned_abs();
    if mag >= 1_048_576 {
        format!("{sign}{:.1} MB", mag as f64 / 1_048_576.0_f64)
    } else if mag >= 1024 {
        format!("{sign}{:.1} KB", mag as f64 / 1024.0_f64)
    } else {
        format!("{sign}{mag} B")
    }
}

#[allow(dead_code)]
fn delta_card_key_chip(
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    thumb_rect: Rect,
    p: theme::Palette,
) -> Option<(String, Color32)> {
    let thumb_has_code_stat =
        thumb_rect.width() >= 72.0_f32 && thumb_rect.height() >= 28.0_f32;
    let thumb_has_metric_stat =
        thumb_rect.width() >= 76.0_f32 && thumb_rect.height() >= 48.0_f32;
    let thumb_has_image_stat =
        thumb_rect.width() >= 34.0_f32 && thumb_rect.height() >= 20.0_f32;
    if let Some(d) = delta {
        match &d.visual {
            DeltaVisual::Code(c) if c.added_lines > 0 || c.removed_lines > 0 => {
                if !thumb_has_code_stat || rev.byte_delta().is_none() {
                    let tone = if c.added_lines >= c.removed_lines {
                        theme::GREEN
                    } else {
                        CORAL
                    };
                    return Some((format!("+{} -{}", c.added_lines, c.removed_lines), tone));
                }
            }
            DeltaVisual::Metrics(_) if thumb_has_metric_stat => {
                if let Some(bd) = rev.byte_delta() {
                    let tone = if bd > 0 {
                        theme::GREEN
                    } else if bd < 0 {
                        CORAL
                    } else {
                        p.muted
                    };
                    return Some((format_change_byte_delta(bd), tone));
                }
            }
            DeltaVisual::Image(img) if img.changed_pct.is_some() && thumb_has_image_stat => {
                if let Some((txt, col)) = d.chips.iter().find(|(t, _)| !t.starts_with('Δ')) {
                    return Some((txt.replace('\u{2212}', "-"), *col));
                }
            }
            _ => {
                if let Some((txt, col)) = d.chips.first() {
                    return Some((txt.replace('\u{2212}', "-"), *col));
                }
            }
        }
    }
    if let Some(bd) = rev.byte_delta() {
        let tone = if bd > 0 {
            theme::GREEN
        } else if bd < 0 {
            CORAL
        } else {
            p.muted
        };
        return Some((format_change_byte_delta(bd), tone));
    }
    None
}

#[allow(dead_code, clippy::too_many_arguments)]
fn paint_clickable_delta_card(
    ui: &mut Ui,
    view: &View,
    card: &LatestChangeCard<'_>,
    delta_service: &mut DeltaService,
    selected: bool,
    card_w: f32,
    card_h: f32,
    focus: &mut Focus,
    output: &mut DockOutput,
    p: theme::Palette,
    dark: bool,
) {
    let rev = card.rev;
    let w = card_w.max(160.0_f32);
    let h = card_h.max(112.0_f32);
    let (alloc_id, slot_rect) = ui.allocate_space(vec2(w, h));
    let delta = if ui.is_rect_visible(slot_rect.expand(w * 0.5_f32)) {
        delta_service.get_or_request(rev.delta_key(), Priority::Visible)
    } else {
        delta_service.get(&rev.delta_key())
    };
    if !ui.is_rect_visible(slot_rect) {
        let _ = ui.interact(slot_rect, alloc_id, Sense::hover());
        return;
    }

    let persona_name = if rev.persona_id.is_empty() {
        ""
    } else {
        view.model.label(&rev.persona_id)
    };
    let persona_color = if rev.persona_id.is_empty() {
        p.accent
    } else {
        view.color(&rev.persona_id)
    };

    let corner = CornerRadius::same(9);
    let margin = Margin::symmetric(9, 7);
    let inner_w = (w - f32::from(margin.left + margin.right)).max(120.0_f32);
    let inner_h = (h - f32::from(margin.top + margin.bottom)).max(92.0_f32);
    let gap_y = 4.0_f32;
    let row1_h = 20.0_f32;
    let row3_h = 18.0_f32;
    let row4_h = 16.0_f32;
    let fixed_h = row1_h + row3_h + row4_h + gap_y * 3.0_f32;
    let thumb_h = (inner_h - fixed_h).clamp(32.0_f32, 96.0_f32);

    let hovered = ui.is_enabled() && ui.rect_contains_pointer(slot_rect);
    let fill = if selected {
        p.panel
            .lerp_to_gamma(persona_color, if dark { 0.12_f32 } else { 0.065_f32 })
    } else if hovered {
        p.panel
            .lerp_to_gamma(p.hover, if dark { 0.45_f32 } else { 0.55_f32 })
    } else {
        p.panel
    };
    let border_col = if selected {
        p.ink_on(persona_color, fill)
    } else if hovered {
        p.border_for(persona_color)
    } else {
        p.border
    };
    let stroke_w = if selected { 1.35_f32 } else { 0.9_f32 };

    let (fmt_tag, fmt_tone) = widgets::format_pill(&rev.current.path);
    let rev_badge = rev.rev_badge();
    let src_label = card.source_tag.label();
    let src_tone = card.source_tag.tone(p);
    let ts_label = format_change_timestamp(rev.created);
    let headline = revision_headline_text(rev, delta.as_deref());

    let outer = ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(slot_rect)
            .layout(egui::Layout::top_down(Align::Min)),
        |ui| {
            ui.set_width(w);
            ui.set_min_height(h);
            ui.set_max_height(h);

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

                    // Row 1 (20px): Persona dot + name + format pill + rev_badge + source tag | timestamp
                    egui::Sides::new()
                        .height(row1_h)
                        .spacing(6.0_f32)
                        .shrink_left()
                        .show(
                            ui,
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 3.5_f32;
                                let (dot_r, _) =
                                    ui.allocate_exact_size(vec2(8.0_f32, 8.0_f32), Sense::hover());
                                let dot_ink = p.ink_on(persona_color, fill);
                                ui.painter().circle_filled(
                                    dot_r.center(),
                                    4.0_f32,
                                    dot_ink.gamma_multiply(0.24_f32),
                                );
                                ui.painter().circle_filled(dot_r.center(), 2.3_f32, dot_ink);

                                let name_disp = if persona_name.trim().is_empty() {
                                    rev.persona_id.as_str()
                                } else {
                                    persona_name
                                };
                                let fmt_w = measure_delta_micro_pill_w(ui, fmt_tag);
                                let rev_w = measure_delta_micro_pill_w(ui, &rev_badge);
                                let src_w = measure_delta_micro_pill_w(ui, src_label);
                                let rem_after_dot = ui.available_width();

                                let (show_rev_pill, eff_src_label): (bool, String) =
                                    match card.source_tag {
                                        LatestChangeSourceTag::Shared
                                        | LatestChangeSourceTag::Asset => {
                                            (true, src_label.to_owned())
                                        }
                                        LatestChangeSourceTag::SharedAndAsset => {
                                            let full_w = fmt_w + rev_w + src_w + 10.5_f32;
                                            let combined_w = fmt_w + src_w + 7.0_f32;
                                            if rem_after_dot - full_w >= 56.0_f32 {
                                                (true, src_label.to_owned())
                                            } else if rem_after_dot - combined_w >= 44.0_f32 {
                                                (false, src_label.to_owned())
                                            } else if rev_badge.len() <= 5 {
                                                (false, format!("{rev_badge} · Shared"))
                                            } else {
                                                (false, src_label.to_owned())
                                            }
                                        }
                                    };
                                let eff_src_w = if eff_src_label == src_label {
                                    src_w
                                } else {
                                    measure_delta_micro_pill_w(ui, &eff_src_label)
                                };
                                let pills_reserve = fmt_w
                                    + eff_src_w
                                    + if show_rev_pill {
                                        rev_w + 10.5_f32
                                    } else {
                                        7.0_f32
                                    };
                                let name_cap = (rem_after_dot - pills_reserve).max(28.0_f32);
                                paint_bounded_change_label(
                                    ui,
                                    RichText::new(name_disp).size(11.0_f32).color(p.text),
                                    name_cap,
                                    row1_h,
                                    p.text,
                                );

                                paint_delta_micro_pill(ui, fmt_tag, fmt_tone, p);
                                if show_rev_pill {
                                    paint_delta_micro_pill(ui, &rev_badge, p.muted, p);
                                }
                                paint_delta_micro_pill(ui, &eff_src_label, src_tone, p);
                            },
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&ts_label)
                                            .monospace()
                                            .size(9.0_f32)
                                            .color(p.muted),
                                    )
                                    .extend()
                                    .selectable(false),
                                );
                            },
                        );

                    // Row 2 (flex visual preview): crisp miniature delta thumbnail
                    let (thumb_rect, _) =
                        ui.allocate_exact_size(vec2(inner_w, thumb_h), Sense::hover());
                    delta::ui::paint_delta_mini_thumb(
                        ui,
                        thumb_rect,
                        rev,
                        delta.as_deref(),
                        delta_service,
                        persona_color,
                        p,
                        dark,
                    );

                    let key_chip = delta_card_key_chip(rev, delta.as_deref(), thumb_rect, p);

                    // Row 3 (18px): Filename bold truncated | key change chip
                    egui::Sides::new()
                        .height(row3_h)
                        .spacing(6.0_f32)
                        .shrink_left()
                        .show(
                            ui,
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(rev.short_name())
                                            .size(12.2_f32)
                                            .strong()
                                            .color(p.text),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            },
                            |ui| {
                                if let Some((ref chip_txt, chip_col)) = key_chip {
                                    paint_delta_micro_pill(ui, chip_txt, chip_col, p);
                                }
                            },
                        );

                    // Row 4 (16px): Plain-English delta headline truncated cleanly
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, row4_h),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&headline).size(11.0_f32).color(p.muted),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        },
                    );
                })
        },
    );

    let card_rect = outer.inner.response.rect;
    design::specimen_card_chrome(
        ui.painter(),
        card_rect,
        9.0_f32,
        selected.then_some(persona_color),
        p,
        dark,
    );

    let card_id = ui.id().with(("delta-card", rev.id, &rev.current.blob_digest));
    let mut resp = ui
        .interact(card_rect, card_id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);

    let source_tip = card.source_tag.tooltip_label();
    resp = resp.on_hover_ui(|ui| {
        let mut tip = format!("{} ({} · {})", rev.current.path, rev_badge, source_tip);
        let who = if persona_name.trim().is_empty() {
            rev.persona_id.as_str()
        } else {
            persona_name
        };
        if !who.is_empty() {
            tip.push_str(&format!("\nBy {who} · {ts_label}"));
        }
        if !headline.is_empty() {
            tip.push_str(&format!("\n{headline}"));
        }
        let desc_trimmed = rev.description.trim();
        if !desc_trimmed.is_empty() && desc_trimmed != headline {
            tip.push_str(&format!("\n\n{desc_trimmed}"));
        }
        if let Some(bd) = rev.byte_delta() {
            tip.push_str(&format!("\nSize delta: {}", format_change_byte_delta(bd)));
        }
        ui.label(tip);
    });

    if resp.clicked() {
        if !rev.persona_id.is_empty() {
            *focus = Focus::Persona(rev.persona_id.clone());
        }
        output.select_revision = Some(rev.id);
        output.open_delta_on_stage = Some(rev.id);
    }
}

#[allow(dead_code, clippy::too_many_arguments)]
fn show_mode_delta_sequence(
    ui: &mut Ui,
    in_central_panel: bool,
    view: &View,
    state: &mut StreamMonitorState,
    ledger: &FileRevisionLedger,
    delta_service: &mut DeltaService,
    selected_rev_id: Option<u64>,
    focus: &mut Focus,
    output: &mut DockOutput,
    p: theme::Palette,
    dark: bool,
) {
    let total_scoped = scoped_revision_count(view, ledger);
    if total_scoped == 0 {
        ui.label(
            RichText::new(
                "No visual file changes recorded yet — file edits and saved artifacts will appear here live.",
            )
            .size(12.0_f32)
            .color(p.muted),
        );
        return;
    }

    let slice = DeltaViewSlice::from_scope(view, ledger, state.persona_filter.as_deref());
    if slice.is_empty() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("No visual changes recorded for this persona filter.")
                    .size(12.0_f32)
                    .color(p.muted),
            );
            if theater_pill_btn(ui, "Show all personas", true, p.accent, p, dark).clicked() {
                state.persona_filter = None;
            }
        });
        return;
    }

    let total_steps = slice.len();
    let newest_first = state.delta_newest_first;
    let active_rev_id = selected_rev_id
        .or(state.selected_delta_rev)
        .filter(|&id| slice.position_chrono_by_id(id).is_some())
        .or_else(|| slice.get_display(0, newest_first).map(|(_, r)| r.id));

    if !in_central_panel {
        // Virtualized Docked filmstrip (`260 × card_h`) — renders only ~4-6 visible cards per frame!
        let avail_h = ui.available_height().max(1.0_f32);
        let density_h = if total_steps >= 2 && avail_h >= 122.0_f32 {
            11.0_f32
        } else {
            0.0_f32
        };
        let density_gap = if density_h > 0.0_f32 { 3.0_f32 } else { 0.0_f32 };
        let strip_avail_h = (avail_h - density_h - density_gap).max(1.0_f32);
        let rail_h = 15.0_f32;
        let rail_gap = 2.0_f32;
        let card_h = (strip_avail_h - rail_h - rail_gap - 4.0_f32).max(0.0_f32);
        let slot_h = (rail_h + rail_gap + card_h).min(strip_avail_h);
        let card_w = 260.0_f32;
        let gap = 8.0_f32;
        let stride = card_w + gap;
        let total_w = (total_steps as f32) * card_w
            + (total_steps.saturating_sub(1) as f32) * gap;
        let mut clicked_rev: Option<(u64, String)> = None;

        egui::ScrollArea::horizontal()
            .id_salt((
                "stage-delta-sequence-docked-hscroll",
                state.persona_filter.as_deref(),
                newest_first,
            ))
            .max_height(strip_avail_h)
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let (content_rect, _) =
                    ui.allocate_exact_size(vec2(total_w.max(1.0_f32), slot_h), Sense::hover());
                let vis_start = ((viewport.min.x / stride).floor().max(0.0_f32) as usize)
                    .saturating_sub(1)
                    .min(total_steps);
                let vis_end = (((viewport.max.x / stride).ceil().max(0.0_f32) as usize)
                    .saturating_add(2))
                .max(vis_start)
                .min(total_steps);

                for disp_idx in vis_start..vis_end {
                    let Some((step_no, rev)) = slice.get_display(disp_idx, newest_first) else {
                        continue;
                    };
                    let is_selected = active_rev_id == Some(rev.id);
                    let has_next = disp_idx.saturating_add(1) < total_steps;
                    let slot_x = content_rect.left() + (disp_idx as f32) * stride;
                    let slot_rect = Rect::from_min_size(
                        pos2(slot_x, content_rect.top()),
                        vec2(card_w, slot_h),
                    );
                    let mut slot_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("delta-seq-docked-slot", rev.id))
                            .max_rect(slot_rect)
                            .layout(egui::Layout::top_down(Align::Min)),
                    );
                    let clicked = paint_sequence_filmstrip_slot(
                        &mut slot_ui,
                        view,
                        rev,
                        step_no,
                        total_steps,
                        has_next,
                        is_selected,
                        card_w,
                        rail_h,
                        rail_gap,
                        card_h,
                        slot_h,
                        delta_service,
                        p,
                        dark,
                    );
                    if clicked.0 || clicked.1 {
                        clicked_rev = Some((rev.id, rev.persona_id.clone()));
                    }
                }
            });

        if density_h > 0.0_f32 {
            ui.add_space(density_gap);
            if let Some(pick) = paint_delta_density_rail(
                ui,
                &slice,
                active_rev_id,
                newest_first,
                ui.available_width().max(120.0_f32),
                density_h,
                p,
                dark,
            ) {
                clicked_rev = Some(pick);
            }
        }

        if let Some((rev_id, pid)) = clicked_rev {
            if !pid.is_empty() {
                *focus = Focus::Persona(pid);
            }
            state.selected_delta_rev = Some(rev_id);
            output.select_revision = Some(rev_id);
            output.open_delta_on_stage = Some(rev_id);
        }
        return;
    }

    // Expanded (CentralPanel) mode: virtualized top ~130px horizontal filmstrip + density rail + bottom full interactive inspector
    let total_avail_h = ui.available_height().max(320.0_f32);
    let rail_h = 14.0_f32;
    let rail_gap = 2.0_f32;
    let strip_card_h = 112.0_f32;
    let slot_h = rail_h + rail_gap + strip_card_h;
    let strip_box_h = (slot_h + 10.0_f32).min(total_avail_h * 0.40_f32);
    let strip_card_w = 240.0_f32;
    let gap = 8.0_f32;
    let stride = strip_card_w + gap;
    let total_w = (total_steps as f32) * strip_card_w
        + (total_steps.saturating_sub(1) as f32) * gap;
    let mut selected_in_strip: Option<(u64, String, bool)> = None;

    ui.allocate_ui_with_layout(
        vec2(ui.available_width().max(240.0_f32), strip_box_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_min_height(strip_box_h);
            ui.set_max_height(strip_box_h);
            egui::ScrollArea::horizontal()
                .id_salt((
                    "stage-delta-sequence-expanded-hscroll",
                    state.persona_filter.as_deref(),
                    newest_first,
                ))
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    let (content_rect, _) =
                        ui.allocate_exact_size(vec2(total_w.max(1.0_f32), slot_h), Sense::hover());
                    let vis_start = ((viewport.min.x / stride).floor().max(0.0_f32) as usize)
                        .saturating_sub(1)
                        .min(total_steps);
                    let vis_end = (((viewport.max.x / stride).ceil().max(0.0_f32) as usize)
                        .saturating_add(2))
                    .max(vis_start)
                    .min(total_steps);

                    for disp_idx in vis_start..vis_end {
                        let Some((step_no, rev)) = slice.get_display(disp_idx, newest_first) else {
                            continue;
                        };
                        let is_selected = active_rev_id == Some(rev.id);
                        let has_next = disp_idx.saturating_add(1) < total_steps;
                        let slot_x = content_rect.left() + (disp_idx as f32) * stride;
                        let slot_rect = Rect::from_min_size(
                            pos2(slot_x, content_rect.top()),
                            vec2(strip_card_w, slot_h),
                        );
                        let mut slot_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt(("delta-seq-expanded-slot", rev.id))
                                .max_rect(slot_rect)
                                .layout(egui::Layout::top_down(Align::Min)),
                        );
                        let (clicked, dbl_clicked) = paint_sequence_filmstrip_slot(
                            &mut slot_ui,
                            view,
                            rev,
                            step_no,
                            total_steps,
                            has_next,
                            is_selected,
                            strip_card_w,
                            rail_h,
                            rail_gap,
                            strip_card_h,
                            slot_h,
                            delta_service,
                            p,
                            dark,
                        );
                        if dbl_clicked {
                            selected_in_strip = Some((rev.id, rev.persona_id.clone(), true));
                        } else if clicked {
                            selected_in_strip = Some((rev.id, rev.persona_id.clone(), false));
                        }
                    }
                });
        },
    );

    if total_steps >= 2 {
        ui.add_space(3.0_f32);
        if let Some((rev_id, pid)) = paint_delta_density_rail(
            ui,
            &slice,
            active_rev_id,
            newest_first,
            ui.available_width().max(240.0_f32),
            10.0_f32,
            p,
            dark,
        ) {
            selected_in_strip = Some((rev_id, pid, false));
        }
    }

    if let Some((rev_id, pid, open_on_stage)) = selected_in_strip {
        if !pid.is_empty() {
            *focus = Focus::Persona(pid);
        }
        state.selected_delta_rev = Some(rev_id);
        output.select_revision = Some(rev_id);
        if open_on_stage {
            output.open_delta_on_stage = Some(rev_id);
            state.set_size(DockSize::Docked);
        }
    }

    // Hairline divider between top filmstrip and bottom interactive inspector
    let (div_r, _) =
        ui.allocate_exact_size(vec2(ui.available_width().max(120.0_f32), 6.0_f32), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(div_r.left(), div_r.center().y),
            pos2(div_r.right(), div_r.center().y),
        ],
        Stroke::new(1.0_f32, p.border),
    );

    let effective_rev_id = state
        .selected_delta_rev
        .or(active_rev_id)
        .filter(|&id| slice.position_chrono_by_id(id).is_some())
        .or_else(|| slice.get_display(0, newest_first).map(|(_, r)| r.id));

    let Some(chrono_pos) = effective_rev_id.and_then(|id| slice.position_chrono_by_id(id)) else {
        return;
    };
    let Some(mut active_rev) = slice.get_chrono(chrono_pos) else {
        return;
    };
    let step_no = chrono_pos.saturating_add(1);
    let has_prev = chrono_pos > 0;
    let has_next = chrono_pos.saturating_add(1) < total_steps;

    let mut step_delta: i8 = 0;
    let mut open_stage_clicked = false;
    let nav_h = 22.0_f32;
    egui::Sides::new()
        .height(nav_h)
        .spacing(8.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                ui.add_enabled_ui(has_prev, |ui| {
                    if theater_pill_btn(ui, "‹ Prev", false, p.muted, p, dark)
                        .on_hover_text("Previous chronological change")
                        .clicked()
                    {
                        step_delta = -1;
                    }
                });
                ui.add_enabled_ui(has_next, |ui| {
                    if theater_pill_btn(ui, "Next ›", false, p.muted, p, dark)
                        .on_hover_text("Next chronological change")
                        .clicked()
                    {
                        step_delta = 1;
                    }
                });
                ui.label(
                    RichText::new(format!("Step #{step_no} of {total_steps}"))
                        .monospace()
                        .size(10.5_f32)
                        .strong()
                        .color(p.ink(p.amber)),
                );
                if !active_rev.persona_id.is_empty() {
                    let hue = view.color(&active_rev.persona_id);
                    ui.label(
                        RichText::new(format!("· {}", view.model.label(&active_rev.persona_id)))
                            .size(11.5_f32)
                            .strong()
                            .color(p.ink(hue)),
                    );
                }
                if active_rev.created > 0 {
                    ui.label(
                        RichText::new(format!("· {} UTC", clock(active_rev.created)))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    );
                }
            },
            |ui| {
                if theater_pill_btn(ui, "Open on Stage ↙", false, p.accent, p, dark)
                    .on_hover_text("Return dock to bottom & inspect this diff on the Stage Canvas")
                    .clicked()
                {
                    open_stage_clicked = true;
                }
            },
        );

    if step_delta < 0 && has_prev {
        if let Some(prev_rev) = slice.get_chrono(chrono_pos.saturating_sub(1)) {
            active_rev = prev_rev;
            state.selected_delta_rev = Some(prev_rev.id);
            output.select_revision = Some(prev_rev.id);
            if !prev_rev.persona_id.is_empty() {
                *focus = Focus::Persona(prev_rev.persona_id.clone());
            }
        }
    } else if step_delta > 0 && has_next {
        if let Some(next_rev) = slice.get_chrono(chrono_pos.saturating_add(1)) {
            active_rev = next_rev;
            state.selected_delta_rev = Some(next_rev.id);
            output.select_revision = Some(next_rev.id);
            if !next_rev.persona_id.is_empty() {
                *focus = Focus::Persona(next_rev.persona_id.clone());
            }
        }
    }
    if open_stage_clicked {
        output.select_revision = Some(active_rev.id);
        output.open_delta_on_stage = Some(active_rev.id);
        state.set_size(DockSize::Docked);
    }

    ui.add_space(4.0_f32);
    let inspector_h = ui.available_height().max(180.0_f32);
    let active_delta = delta_service.get_or_request(active_rev.delta_key(), Priority::Interactive);
    delta::ui::paint_delta_inspector(
        ui,
        active_rev,
        active_delta.as_deref(),
        delta_service,
        &mut state.inspector,
        inspector_h,
        false,
        p,
        dark,
    );
}

#[allow(dead_code, clippy::too_many_arguments)]
fn paint_sequence_filmstrip_slot(
    ui: &mut Ui,
    view: &View,
    rev: &FileRevision,
    step_no: usize,
    total_steps: usize,
    has_next: bool,
    selected: bool,
    card_w: f32,
    rail_h: f32,
    rail_gap: f32,
    card_h: f32,
    slot_h: f32,
    delta_service: &mut DeltaService,
    p: theme::Palette,
    dark: bool,
) -> (bool, bool) {
    let slot_rect = Rect::from_min_size(ui.cursor().min, vec2(card_w, slot_h));
    let delta = if ui.is_rect_visible(slot_rect.expand(card_w * 0.6_f32)) {
        delta_service.get_or_request(rev.delta_key(), Priority::Visible)
    } else {
        delta_service.get(&rev.delta_key())
    };
    let persona_name = if rev.persona_id.is_empty() {
        ""
    } else {
        view.model.label(&rev.persona_id)
    };
    let persona_color = if rev.persona_id.is_empty() {
        p.accent
    } else {
        view.color(&rev.persona_id)
    };

    let mut clicked = false;
    let mut dbl_clicked = false;
    ui.allocate_ui_with_layout(
        vec2(card_w, slot_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(card_w);
            ui.set_min_height(slot_h);
            ui.set_max_height(slot_h);
            ui.spacing_mut().item_spacing.y = rail_gap;

            // Sequence step connector rail (`● #14 / 48 ────────`)
            let (rail_r, _) = ui.allocate_exact_size(vec2(card_w, rail_h), Sense::hover());
            if ui.is_rect_visible(rail_r) {
                let painter = ui.painter();
                let cy = rail_r.center().y;
                let dot_c = pos2(rail_r.left() + 5.0_f32, cy);
                let tone = if selected {
                    p.ink(persona_color)
                } else {
                    p.ink(persona_color).gamma_multiply(0.75_f32)
                };
                if selected {
                    painter.circle_filled(dot_c, 4.4_f32, tone.gamma_multiply(0.24_f32));
                }
                painter.circle_filled(dot_c, if selected { 2.8_f32 } else { 2.2_f32 }, tone);
                let step_txt = format!("#{step_no}/{total_steps}");
                let g = painter.layout_no_wrap(
                    step_txt,
                    FontId::monospace(9.0_f32),
                    if selected { p.text } else { p.muted },
                );
                let gsz = g.size();
                let txt_x = dot_c.x + 6.0_f32;
                painter.galley(
                    pos2(txt_x, cy - gsz.y * 0.5_f32),
                    g,
                    if selected { p.text } else { p.muted },
                );
                if has_next {
                    let line_x0 = txt_x + gsz.x + 6.0_f32;
                    let line_x1 = rail_r.right() + 7.0_f32;
                    if line_x1 > line_x0 + 4.0_f32 {
                        painter.line_segment(
                            [pos2(line_x0, cy), pos2(line_x1, cy)],
                            Stroke::new(0.9_f32, p.hairline),
                        );
                    }
                }
            }

            let resp = delta::ui::paint_delta_card(
                ui,
                rev,
                delta.as_deref(),
                delta_service,
                persona_name,
                persona_color,
                selected,
                card_w,
                card_h,
                p,
                dark,
            );
            clicked = resp.clicked();
            dbl_clicked = resp.double_clicked();
        },
    );
    (clicked, dbl_clicked)
}

// ---------------------------------------------------------------------------
// Legacy Docked Living Mind Stream Theater Panel (kept compiling during migration)
// ---------------------------------------------------------------------------

/// Paint the collapsible Living Mind Stream Theater docked above the Activity Timeline.
#[allow(dead_code)]
pub(super) fn show(
    ctx: &egui::Context,
    view: &View,
    state: &mut StreamMonitorState,
    focus: &mut Focus,
    actions: &mut Actions,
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
    let bg = dock_background(p, dark, any_live);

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
                    paint_live_status_dot(ui, any_live, time, p, bg);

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
                                .small()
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
                state.set_size(DockSize::Ticker);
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

            let ordered = ordered_personas(view);
            let visible: Vec<&PersonaNow> = if state.filter_live_only && any_live {
                ordered.into_iter().filter(|pr| pr.state.is_live()).collect()
            } else {
                ordered
            };

            let avail_w = ui.available_width().max(260.0_f32);
            let scroll_h = ui.available_height().max(1.0_f32);
            let card_h = (scroll_h - 4.0_f32).max(80.0_f32).min(scroll_h);
            let min_card_w = 340.0_f32.min((avail_w - 4.0_f32).max(260.0_f32));
            let card_w = match visible.len() {
                1 => (avail_w - 4.0_f32).clamp(min_card_w, 560.0_f32),
                2 => ((avail_w - 14.0_f32) * 0.5_f32).clamp(min_card_w, 440.0_f32),
                _ => 368.0_f32.clamp(min_card_w, 420.0_f32),
            };

            let mut legacy_interactions: Vec<(String, MindCardInteraction)> = Vec::new();
            egui::ScrollArea::horizontal()
                .id_salt("stage-mind-cards-scroll")
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0_f32;
                        for &person in &visible {
                            let pref = state.card_strip_pref.get(&person.id).copied();
                            let inter = paint_mind_card_with_delta(
                                ui,
                                view,
                                person,
                                state.trace(&person.id),
                                None,
                                None,
                                pref,
                                card_w,
                                card_h,
                                time,
                                focus,
                                p,
                                dark,
                            );
                            legacy_interactions.push((person.id.clone(), inter));
                        }
                    });
                });
            for (pid, inter) in legacy_interactions {
                apply_mind_card_interaction(&pid, inter, view, state, focus, actions, None);
            }
        });

    paint_dock_top_hairline(ctx, &panel_resp.response, any_live, p);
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
            .small()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(8))
            .min_size(vec2(0.0_f32, 19.0_f32))
            .wrap_mode(TextWrapMode::Extend),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn paint_mind_card_with_delta(
    ui: &mut Ui,
    view: &View,
    person: &PersonaNow,
    trace: Option<&PersonaStreamTrace>,
    latest_rev: Option<&FileRevision>,
    mut delta_service: Option<&mut DeltaService>,
    strip_pref: Option<CardStripKind>,
    card_w: f32,
    card_h: f32,
    time: f64,
    focus: &Focus,
    p: theme::Palette,
    dark: bool,
) -> MindCardInteraction {
    let mut interaction = MindCardInteraction::default();
    let hue = view.color(&person.id);
    let is_live = person.state.is_live();
    let selected = *focus == Focus::Persona(person.id.clone());
    let corner = CornerRadius::same(10);
    let flow_persona = view.flow.persona(&person.id);
    let live_or_last_cmd =
        flow_persona.and_then(|fp| fp.live_command.as_deref().or(fp.last_command.as_deref()));

    let has_rejection_streak = person.consecutive_rejections >= 2;
    let rejection_reason = has_rejection_streak
        .then(|| {
            person
                .last_rejection_reason
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
        })
        .flatten();

    let fill = if selected {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.12_f32 } else { 0.065_f32 })
    } else if has_rejection_streak {
        p.panel
            .lerp_to_gamma(CORAL, if dark { 0.08_f32 } else { 0.048_f32 })
    } else if is_live {
        p.panel
            .lerp_to_gamma(hue, if dark { 0.065_f32 } else { 0.035_f32 })
    } else {
        p.panel
    };
    let border_col = if selected {
        p.ink_on(hue, fill)
    } else if has_rejection_streak {
        p.border
            .lerp_to_gamma(p.ink(CORAL), if dark { 0.72_f32 } else { 0.62_f32 })
    } else if is_live {
        p.border_for(hue)
    } else {
        p.border
    };
    let stroke_w = if selected {
        1.35_f32
    } else if has_rejection_streak {
        1.25_f32
    } else if is_live {
        1.05_f32
    } else {
        0.9_f32
    };

    let margin = Margin::symmetric(10, 7);
    let frame_pad_x = f32::from(margin.left + margin.right) + stroke_w * 2.0_f32;
    let frame_pad_y = f32::from(margin.top + margin.bottom) + stroke_w * 2.0_f32;
    let inner_w = (card_w - frame_pad_x).max(160.0_f32);
    let inner_h = (card_h - frame_pad_y).max(48.0_f32);
    let gap_y = if inner_h < 154.0_f32 || (!is_live && inner_h < 188.0_f32) {
        3.0_f32
    } else {
        4.0_f32
    };
    let row1_h = 24.0_f32;
    let row2_h = if is_live { 18.0_f32 } else { 16.0_f32 };
    let cmd_strip_h = 34.0_f32;
    let rev_strip_h = 30.0_f32;
    let row_weather_h = 20.0_f32;
    let base_h = row1_h + gap_y + row2_h + gap_y;
    let rej_banner_h = 18.0_f32;
    let show_rej_banner =
        rejection_reason.is_some() && inner_h >= base_h + gap_y + rej_banner_h + 16.0_f32;
    let rej_h = if show_rej_banner {
        gap_y + rej_banner_h
    } else {
        0.0_f32
    };

    let has_cmd = live_or_last_cmd.is_some();
    let has_rev = latest_rev.is_some() && delta_service.is_some();
    let (show_cmd, show_rev, can_toggle_strip) = if inner_h >= 196.0_f32 {
        (has_cmd, has_rev, false)
    } else if inner_h >= 134.0_f32 {
        match (has_cmd, has_rev) {
            (true, true) => {
                let default_kind = match (live_or_last_cmd, latest_rev) {
                    (Some(c), Some(r)) if c.is_live || c.created >= r.created => {
                        CardStripKind::Command
                    }
                    (Some(_), None) => CardStripKind::Command,
                    _ => CardStripKind::Delta,
                };
                let chosen = strip_pref.unwrap_or(default_kind);
                (
                    chosen == CardStripKind::Command,
                    chosen == CardStripKind::Delta,
                    true,
                )
            }
            (true, false) => (true, false, false),
            (false, true) => (false, true, false),
            (false, false) => (false, false, false),
        }
    } else {
        (false, false, false)
    };

    let row4_h = (if show_cmd { gap_y + cmd_strip_h } else { 0.0_f32 })
        + (if show_rev { gap_y + rev_strip_h } else { 0.0_f32 });
    let has_passing = flow_persona
        .and_then(|fp| fp.last_passed_to.as_ref())
        .is_some();
    let has_weather_content =
        person.vad.is_some() || !person.top_drives.is_empty() || has_passing;
    let has_weather = has_weather_content
        && inner_h >= base_h + rej_h + row4_h + 36.0_f32 + gap_y + row_weather_h;
    let fixed_h = base_h
        + rej_h
        + row4_h
        + if has_weather { gap_y + row_weather_h } else { 0.0_f32 };
    let pane_h = (inner_h - fixed_h).max(0.0_f32);

    // Pre-fetch visible latest delta ONLY when rendering the embedded change strip.
    let card_slot_rect = Rect::from_min_size(ui.cursor().min, vec2(card_w, card_h));
    let latest_delta: Option<Arc<DeltaResult>> = if show_rev {
        match (latest_rev, delta_service.as_deref_mut()) {
            (Some(rev), Some(svc)) => {
                if ui.is_rect_visible(card_slot_rect.expand(card_w * 0.5_f32)) {
                    svc.get_or_request(rev.delta_key(), Priority::Visible)
                } else {
                    svc.get(&rev.delta_key())
                }
            }
            _ => None,
        }
    } else {
        None
    };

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

                    // Row 1 (24px fixed): Breathing sigil + Name + Status pill + optional rejection pill | Phase stepper + Elapsed/Rate
                    let mut rej_chip_rect: Option<Rect> = None;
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
                                    vec2(24.0_f32, 24.0_f32),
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
                                let right_cap_frac = if inner_w < 280.0_f32 {
                                    0.44_f32
                                } else {
                                    0.56_f32
                                };
                                let right_min_w = (elapsed_w + tp_w + min_stepper_w)
                                    .min(inner_w * right_cap_frac);

                                let state_chip_w = measure_mini_state_chip_width(ui, person.state);
                                let rej_chip_w = if has_rejection_streak {
                                    measure_mini_rejection_chip_width(
                                        ui,
                                        person.consecutive_rejections,
                                    ) + 6.0_f32
                                } else {
                                    0.0_f32
                                };
                                let name_floor = if inner_w < 280.0_f32 {
                                    58.0_f32
                                } else {
                                    48.0_f32
                                };
                                let max_name_w = (inner_w
                                    - 24.0_f32
                                    - 6.0_f32
                                    - state_chip_w
                                    - rej_chip_w
                                    - 6.0_f32
                                    - right_min_w
                                    - 8.0_f32)
                                    .max(name_floor);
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
                                if has_rejection_streak {
                                    rej_chip_rect = Some(paint_mini_rejection_chip(
                                        ui,
                                        person.consecutive_rejections,
                                        p,
                                        dark,
                                    ));
                                }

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
                                                    selected,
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
                    let mut rej_chip_acted = false;
                    if let Some(r_rect) = rej_chip_rect {
                        let rej_tip = match rejection_reason {
                            Some(why) => format!(
                                "{} consecutive rejected decisions · Click to inspect\n{why}",
                                person.consecutive_rejections
                            ),
                            None => format!(
                                "{} consecutive rejected decisions · Click to inspect",
                                person.consecutive_rejections
                            ),
                        };
                        let r_resp = ui
                            .interact(
                                r_rect,
                                ui.id().with(("mind-rej-chip", &person.id)),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(rej_tip);
                        if r_resp.clicked() {
                            if let Some(seq) = person.last_rejection_seq {
                                interaction.open_rejection_seq = Some(seq);
                            } else {
                                interaction.focus_persona = true;
                            }
                            rej_chip_acted = true;
                        }
                    }
                    if !rej_chip_acted && hdr.clicked() {
                        interaction.focus_persona = true;
                    }

                    // Row 2 (18px fixed): Cadence waveform + live tool/target/phase chip & recent tools
                    let activity_chip = format_tool_activity_chip(person, 34);
                    let has_trail = activity_chip.is_some() || !person.recent_tools.is_empty();
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, row2_h),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.set_min_height(row2_h);
                            ui.set_max_height(row2_h);
                            ui.spacing_mut().item_spacing.x = 6.0_f32;

                            if !has_trail {
                                paint_cadence_wave(
                                    ui, trace, person, hue, time, inner_w, row2_h, p, dark,
                                );
                            } else {
                                let chip_w = activity_chip.as_ref().map_or(0.0_f32, |(lbl, _)| {
                                    measure_mono_text_w(ui, lbl, 9.5_f32) + 12.0_f32
                                });
                                let recent_w = if person.recent_tools.is_empty() {
                                    0.0_f32
                                } else {
                                    let joined = person.recent_tools.join(" › ");
                                    measure_mono_text_w(ui, &joined, 9.5_f32) + 4.0_f32
                                };
                                let both_gap =
                                    if activity_chip.is_some() && !person.recent_tools.is_empty() {
                                        5.0_f32
                                    } else {
                                        0.0_f32
                                    };
                                let desired_trail_w = chip_w + both_gap + recent_w;
                                let max_trail_w = (inner_w * 0.56_f32).clamp(112.0_f32, 226.0_f32);
                                let trail_w = desired_trail_w.min(max_trail_w);
                                let wave_w = (inner_w - trail_w - 6.0_f32).max(96.0_f32);
                                let actual_trail_w = (inner_w - wave_w - 6.0_f32).max(0.0_f32);

                                paint_cadence_wave(
                                    ui, trace, person, hue, time, wave_w, row2_h, p, dark,
                                );
                                if actual_trail_w >= 40.0_f32 {
                                    let chip_tone = if person.tool_queued { p.amber } else { TEAL };
                                    paint_inline_tool_trail(
                                        ui,
                                        activity_chip
                                            .as_ref()
                                            .map(|(l, t)| (l.as_str(), t.as_str())),
                                        &person.recent_tools,
                                        actual_trail_w,
                                        row2_h,
                                        chip_tone,
                                        p,
                                        dark,
                                    );
                                }
                            }
                        },
                    );

                    // Optional coral rejection reason strip (18px fixed) when persona has >= 2 consecutive rejections
                    if show_rej_banner {
                        if let Some(reason) = rejection_reason {
                            let rej_fill = widgets::dual_wash(p, dark, CORAL);
                            let rej_ink = p.ink_on(CORAL, rej_fill);
                            let char_budget =
                                ((inner_w / 6.8_f32).floor() as usize).clamp(24, 110);
                            let line = format!("Rejected: {}", clip(reason, char_budget));
                            let (strip_r, strip_resp) = ui.allocate_exact_size(
                                vec2(inner_w, rej_banner_h),
                                Sense::click(),
                            );
                            let painter = ui.painter().with_clip_rect(strip_r);
                            painter.rect_filled(strip_r, CornerRadius::same(5), rej_fill);
                            painter.rect_stroke(
                                strip_r,
                                CornerRadius::same(5),
                                Stroke::new(0.75_f32, widgets::dual_border(p, dark, CORAL)),
                                StrokeKind::Inside,
                            );
                            let galley = WidgetText::from(
                                RichText::new(&line).size(10.5_f32).color(rej_ink),
                            )
                            .into_galley(
                                ui,
                                Some(TextWrapMode::Truncate),
                                (inner_w - 12.0_f32).max(40.0_f32),
                                TextStyle::Small,
                            );
                            painter.galley(
                                pos2(
                                    strip_r.left() + 6.0_f32,
                                    strip_r.center().y - galley.size().y * 0.5_f32,
                                ),
                                galley,
                                rej_ink,
                            );
                            let tip = format!(
                                "{} consecutive rejected decisions · Click to inspect\n{reason}",
                                person.consecutive_rejections
                            );
                            if strip_resp
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                if let Some(seq) = person.last_rejection_seq {
                                    interaction.open_rejection_seq = Some(seq);
                                } else {
                                    interaction.focus_persona = true;
                                }
                            }
                        }
                    }

                    // Row 3 (flex >= 44px): Live Streaming Draft OR Real Previous Response / Stance Well
                    if pane_h >= 16.0_f32 {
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
                                    let stream_lbl = person
                                        .active_phase_detail
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or("Streaming response");
                                    paint_streaming_draft_well_labeled(
                                        ui,
                                        ("theater-draft", &person.id),
                                        stream_lbl,
                                        live_text,
                                        person.draft_truncated,
                                        hue,
                                        time,
                                        pane_h,
                                        pane_h,
                                        p,
                                        dark,
                                    );
                                } else if paint_response_or_stance_well(
                                    ui,
                                    person,
                                    flow_persona.and_then(|fp| fp.last_response.as_deref()),
                                    hue,
                                    inner_w,
                                    pane_h,
                                    p,
                                    dark,
                                ) {
                                    interaction.open_persona_flow = Some(person.id.clone());
                                }
                            },
                        );
                    }

                    // Row 4a (34px fixed): Real Command & stdout/stderr Terminal Strip
                    if show_cmd {
                        if let Some(cmd) = live_or_last_cmd {
                            let (clicked_cmd, flipped_to_delta) = paint_persona_command_strip(
                                ui,
                                cmd,
                                inner_w,
                                cmd_strip_h,
                                can_toggle_strip,
                                p,
                                dark,
                            );
                            if flipped_to_delta {
                                interaction.toggle_strip_pref = Some(CardStripKind::Delta);
                            } else if clicked_cmd {
                                interaction.inspect_flow_relay = Some((cmd.id, false));
                            }
                        }
                    }

                    // Row 4b (30px fixed): Clickable latest visual change strip
                    if show_rev {
                        if let (Some(rev), Some(svc)) = (latest_rev, delta_service.as_deref_mut()) {
                            let (clicked_rev, flipped_to_cmd) = paint_persona_latest_change_strip(
                                ui,
                                rev,
                                latest_delta.as_deref(),
                                svc,
                                hue,
                                inner_w,
                                rev_strip_h,
                                can_toggle_strip,
                                p,
                                dark,
                            );
                            if flipped_to_cmd {
                                interaction.toggle_strip_pref = Some(CardStripKind::Command);
                            } else if clicked_rev {
                                interaction.open_rev_id = Some(rev.id);
                            }
                        }
                    }

                    // Row 5 (20px fixed): Mind Weather + Clickable `→ Passed to: Peer / ↻ Self` Pill
                    if has_weather {
                        let mut passed_clicked = false;
                        let mut weather_clicked = false;
                        egui::Sides::new()
                            .height(row_weather_h)
                            .spacing(10.0_f32)
                            .shrink_left()
                            .show(
                                ui,
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    let left_resp = ui
                                        .horizontal_centered(|ui| {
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
                                        })
                                        .response
                                        .interact(Sense::click())
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                    if left_resp.clicked() {
                                        weather_clicked = true;
                                    }
                                },
                                |ui| {
                                    if let Some(fp) = flow_persona {
                                        if let Some(target) = fp.last_passed_to.as_ref() {
                                            if paint_passing_pill(
                                                ui,
                                                view,
                                                target,
                                                fp.last_passed_snippet.as_deref(),
                                                fp.last_passed_created,
                                                p,
                                                dark,
                                            ) {
                                                passed_clicked = true;
                                            }
                                        }
                                    }
                                },
                            );
                        if passed_clicked {
                            if let Some(rid) = flow_persona.and_then(|fp| fp.last_passed_relay_id)
                            {
                                interaction.inspect_flow_relay = Some((rid, false));
                            } else {
                                interaction.open_persona_flow = Some(person.id.clone());
                            }
                        } else if weather_clicked {
                            interaction.focus_persona = true;
                        }
                    }
                })
        },
    );

    let rect = card_resp.inner.response.rect;
    let phase_sig_tone = if let Some(ph) = MindPhase::from_persona(person) {
        Some(ph.tone(hue, p))
    } else if person.state == NowState::Paused || person.consecutive_rejections >= 2 {
        Some(CORAL)
    } else if person.state == NowState::Ready {
        Some(theme::GREEN)
    } else if selected {
        Some(hue)
    } else {
        None
    };
    design::specimen_card_chrome(
        ui.painter(),
        rect,
        10.0_f32,
        phase_sig_tone,
        p,
        dark,
    );
    // Semantic left spine signature tying each Mind Card to its active cognitive phase or status.
    if let Some(spine_tone) = phase_sig_tone {
        let spine_r = Rect::from_min_max(
            pos2(rect.left() + 2.5_f32, rect.top() + 9.0_f32),
            pos2(rect.left() + 5.0_f32, rect.bottom() - 9.0_f32),
        );
        if spine_r.height() >= 8.0_f32 {
            let spine_col = p
                .ink(spine_tone)
                .gamma_multiply(if is_live || selected { 0.82_f32 } else { 0.56_f32 });
            ui.painter()
                .rect_filled(spine_r, CornerRadius::same(2), spine_col);
        }
    }

    interaction
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_command_strip(
    ui: &mut Ui,
    cmd: &CommandRunSummary,
    strip_w: f32,
    strip_h: f32,
    show_delta_toggle: bool,
    p: theme::Palette,
    dark: bool,
) -> (bool, bool) {
    let predicted = Rect::from_min_size(ui.cursor().min, vec2(strip_w, strip_h));
    let hovered = ui.is_enabled() && ui.rect_contains_pointer(predicted);
    let stripe_tone = if cmd.is_live {
        if cmd.live_state == "pending" {
            p.amber
        } else {
            TEAL
        }
    } else if cmd.success && !cmd.problem {
        theme::GREEN
    } else {
        CORAL
    };
    let fill = if hovered {
        p.hover
    } else if dark {
        p.plinth
    } else {
        p.field
    };
    let stroke_w = if hovered { 0.95_f32 } else { 0.75_f32 };
    let border_col = if hovered {
        p.border_for(stripe_tone)
    } else if cmd.problem {
        p.border_for(CORAL).gamma_multiply(0.75_f32)
    } else {
        p.hairline
    };

    let (rect, resp) = ui.allocate_exact_size(vec2(strip_w, strip_h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return (false, false);
    }

    let mut flipped = false;
    let mut toggle_rect: Option<Rect> = None;

    {
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect(
            rect,
            CornerRadius::same(6),
            fill,
            Stroke::new(stroke_w, border_col),
            StrokeKind::Inside,
        );
        // 2.5px left vertical semantic stripe
        let stripe_rect = Rect::from_min_max(
            pos2(rect.left() + 1.5_f32, rect.top() + 3.0_f32),
            pos2(rect.left() + 4.0_f32, rect.bottom() - 3.0_f32),
        );
        painter.rect_filled(stripe_rect, CornerRadius::same(2), p.ink(stripe_tone));

        let content_l = rect.left() + 9.0_f32;
        let content_r = rect.right() - 6.0_f32;
        let line1_cy = rect.top() + 9.5_f32;
        let line2_cy = rect.bottom() - 8.5_f32;

        // Right-side elements on Line 1: `↗`, optional `Δ` toggle, optional elapsed, status pill
        let mut cursor_r = content_r;

        let arrow_col = if hovered {
            p.ink_on(stripe_tone, fill)
        } else {
            p.muted
        };
        let arrow_g = WidgetText::from(
            RichText::new("↗")
                .monospace()
                .size(9.5_f32)
                .color(arrow_col),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let arrow_sz = arrow_g.size();
        cursor_r -= arrow_sz.x;
        painter.galley(
            pos2(cursor_r, line1_cy - arrow_sz.y * 0.5_f32),
            arrow_g,
            arrow_col,
        );
        cursor_r -= 4.0_f32;

        if show_delta_toggle {
            let tg_w = 21.0_f32;
            let tg_h = 13.0_f32;
            let tg_r = Rect::from_min_size(
                pos2(cursor_r - tg_w, line1_cy - tg_h * 0.5_f32),
                vec2(tg_w, tg_h),
            );
            let tg_hov = ui.rect_contains_pointer(tg_r);
            let tg_fill = if tg_hov {
                widgets::dual_wash(p, dark, p.amber)
            } else {
                fill.lerp_to_gamma(p.amber, if dark { 0.14_f32 } else { 0.09_f32 })
            };
            let tg_border = if tg_hov {
                widgets::dual_border(p, dark, p.amber)
            } else {
                widgets::dual_border(p, dark, p.amber).gamma_multiply(0.75_f32)
            };
            let tg_ink = if tg_hov {
                p.ink_on(p.amber, tg_fill)
            } else {
                p.ink_on(p.amber, tg_fill).gamma_multiply(0.92_f32)
            };
            painter.rect(
                tg_r,
                CornerRadius::same(6),
                tg_fill,
                Stroke::new(0.85_f32, tg_border),
                StrokeKind::Inside,
            );
            let tg_g = WidgetText::from(
                RichText::new("Δ")
                    .monospace()
                    .size(8.8_f32)
                    .strong()
                    .color(tg_ink),
            )
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            let tgsz = tg_g.size();
            painter.galley(
                pos2(
                    tg_r.center().x - tgsz.x * 0.5_f32,
                    tg_r.center().y - tgsz.y * 0.5_f32,
                ),
                tg_g,
                tg_ink,
            );
            toggle_rect = Some(tg_r);
            cursor_r = tg_r.left() - 4.0_f32;
        }

        if let Some(ms) = cmd.elapsed_ms.filter(|_| strip_w >= 270.0_f32) {
            let dur = format_duration_ms(ms);
            let dur_g = WidgetText::from(
                RichText::new(&dur)
                    .monospace()
                    .size(8.8_f32)
                    .color(p.muted),
            )
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            let dsz = dur_g.size();
            cursor_r -= dsz.x;
            painter.galley(pos2(cursor_r, line1_cy - dsz.y * 0.5_f32), dur_g, p.muted);
            cursor_r -= 4.0_f32;
        }

        let (badge_txt, badge_tone) = command_status_pill_spec(cmd, p);
        let badge_fill = widgets::dual_wash(p, dark, badge_tone);
        let badge_ink = p.ink_on(badge_tone, badge_fill);
        let badge_g = WidgetText::from(
            RichText::new(&badge_txt)
                .monospace()
                .size(8.8_f32)
                .strong()
                .color(badge_ink),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let bsz = badge_g.size();
        let bw = bsz.x + 8.0_f32;
        let br = Rect::from_min_size(pos2(cursor_r - bw, line1_cy - 6.5_f32), vec2(bw, 13.0_f32));
        painter.rect(
            br,
            CornerRadius::same(4),
            badge_fill,
            Stroke::new(0.7_f32, widgets::dual_border(p, dark, badge_tone)),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(br.center().x - bsz.x * 0.5_f32, br.center().y - bsz.y * 0.5_f32),
            badge_g,
            badge_ink,
        );
        cursor_r = br.left() - 6.0_f32;

        // Left Line 1: `$ <command_line>` (mono 10.0px strong, truncated cleanly)
        let cmd_max_w = (cursor_r - content_l).max(36.0_f32);
        let cmd_txt = format!("$ {}", cmd.command_line);
        let cmd_g = WidgetText::from(
            RichText::new(&cmd_txt)
                .monospace()
                .size(10.0_f32)
                .strong()
                .color(p.text),
        )
        .into_galley(ui, Some(TextWrapMode::Truncate), cmd_max_w, TextStyle::Small);
        let csz = cmd_g.size();
        painter.galley(
            pos2(content_l, line1_cy - csz.y * 0.5_f32),
            cmd_g,
            p.text,
        );

        // Line 2 (13px clipped single-line paint — real stderr / stdout / output files)
        let line2_w = (content_r - content_l).max(40.0_f32);
        let (out_txt, out_col) = command_output_preview_line(cmd, fill, p);
        let out_g = WidgetText::from(
            RichText::new(&out_txt)
                .monospace()
                .size(9.6_f32)
                .color(out_col),
        )
        .into_galley(ui, Some(TextWrapMode::Truncate), line2_w, TextStyle::Small);
        let osz = out_g.size();
        painter.galley(
            pos2(content_l, line2_cy - osz.y * 0.5_f32),
            out_g,
            out_col,
        );
    }

    if let Some(tg_r) = toggle_rect {
        let tg_resp = ui
            .interact(
                tg_r,
                ui.id().with(("mind-card-cmd-toggle-delta", cmd.id)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Switch strip to latest visual file change (Δ)");
        if tg_resp.clicked() {
            flipped = true;
        }
    }

    let mut tip = format!("$ {}", cmd.command_line);
    if let Some(code) = cmd.exit_code {
        tip.push_str(&format!("\nExit {code}"));
    } else if cmd.is_live {
        tip.push_str(&format!("\nLive ({})", cmd.live_state));
    }
    if let Some(ms) = cmd.elapsed_ms {
        tip.push_str(&format!(" · {}", format_duration_ms(ms)));
    }
    if !cmd.stderr_preview.trim().is_empty() {
        tip.push_str(&format!(
            "\nstderr: {}",
            meaningful_output_preview(&cmd.stderr_preview, 140)
        ));
    } else if !cmd.stdout_preview.trim().is_empty() {
        tip.push_str(&format!(
            "\nstdout: {}",
            meaningful_output_preview(&cmd.stdout_preview, 140)
        ));
    }
    tip.push_str("\nClick to inspect command & output in Flow & Outputs");

    let clicked = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
        && !flipped;
    (clicked, flipped)
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_latest_change_strip(
    ui: &mut Ui,
    rev: &FileRevision,
    delta: Option<&DeltaResult>,
    delta_service: &mut DeltaService,
    hue: Color32,
    strip_w: f32,
    strip_h: f32,
    show_cmd_toggle: bool,
    p: theme::Palette,
    dark: bool,
) -> (bool, bool) {
    let predicted = Rect::from_min_size(ui.cursor().min, vec2(strip_w, strip_h));
    let hovered = ui.is_enabled() && ui.rect_contains_pointer(predicted);
    let fill = if hovered {
        p.hover
    } else if dark {
        p.plinth
    } else {
        p.field
    };
    let stroke_w = if hovered { 0.95_f32 } else { 0.75_f32 };
    let stroke = if hovered {
        Stroke::new(stroke_w, p.border_for(hue))
    } else {
        Stroke::new(stroke_w, p.hairline)
    };
    let badge = rev.rev_badge();
    let headline = revision_headline_text(rev, delta);
    let pad = Margin::symmetric(4, 2);
    let inner_w = (strip_w - f32::from(pad.left + pad.right) - stroke_w * 2.0_f32).max(80.0_f32);
    let inner_h = (strip_h - f32::from(pad.top + pad.bottom) - stroke_w * 2.0_f32).max(22.0_f32);
    let thumb_h = inner_h.min(24.0_f32);
    let mut cmd_toggle_rect: Option<Rect> = None;

    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                vec2(inner_w, inner_h),
                egui::Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    ui.spacing_mut().item_spacing.x = 6.0_f32;

                    // Crisp 44×24px miniature visual delta preview
                    let (thumb_r, _) =
                        ui.allocate_exact_size(vec2(44.0_f32, thumb_h), Sense::hover());
                    delta::ui::paint_delta_mini_thumb(
                        ui,
                        thumb_r,
                        rev,
                        delta,
                        delta_service,
                        hue,
                        p,
                        dark,
                    );

                    // Right two-line summary painted directly inside exact rect so it never inflates card height
                    let text_w = (inner_w - 44.0_f32 - 6.0_f32).max(40.0_f32);
                    let (text_r, _) =
                        ui.allocate_exact_size(vec2(text_w, inner_h), Sense::hover());
                    if ui.is_rect_visible(text_r) {
                        let painter = ui.painter().with_clip_rect(text_r);
                        let top_cy = text_r.top() + inner_h * 0.27_f32;
                        let bot_cy = text_r.top() + inner_h * 0.76_f32;

                        let arrow_col = if hovered { p.ink_on(hue, fill) } else { p.muted };
                        let arrow_g = WidgetText::from(
                            RichText::new("↗")
                                .monospace()
                                .size(9.5_f32)
                                .color(arrow_col),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Small,
                        );
                        let arrow_sz = arrow_g.size();
                        let arrow_x = (text_r.right() - arrow_sz.x).max(text_r.left());
                        let mut right_bound = arrow_x;

                        if show_cmd_toggle {
                            let tg_w = 28.0_f32;
                            let tg_h = 13.0_f32;
                            let tg_top = (top_cy - tg_h * 0.5_f32).max(text_r.top());
                            let tg_r = Rect::from_min_size(
                                pos2(right_bound - tg_w - 4.0_f32, tg_top),
                                vec2(tg_w, tg_h),
                            );
                            let tg_hov = ui.rect_contains_pointer(tg_r);
                            let tg_fill = if tg_hov {
                                widgets::dual_wash(p, dark, p.blue)
                            } else {
                                fill.lerp_to_gamma(p.blue, if dark { 0.14_f32 } else { 0.09_f32 })
                            };
                            let tg_border = if tg_hov {
                                widgets::dual_border(p, dark, p.blue)
                            } else {
                                widgets::dual_border(p, dark, p.blue).gamma_multiply(0.75_f32)
                            };
                            let tg_ink = if tg_hov {
                                p.ink_on(p.blue, tg_fill)
                            } else {
                                p.ink_on(p.blue, tg_fill).gamma_multiply(0.92_f32)
                            };
                            painter.rect(
                                tg_r,
                                CornerRadius::same(6),
                                tg_fill,
                                Stroke::new(0.85_f32, tg_border),
                                StrokeKind::Inside,
                            );
                            let tg_g = WidgetText::from(
                                RichText::new("Cmd")
                                    .monospace()
                                    .size(8.4_f32)
                                    .strong()
                                    .color(tg_ink),
                            )
                            .into_galley(
                                ui,
                                Some(TextWrapMode::Extend),
                                f32::INFINITY,
                                TextStyle::Small,
                            );
                            let tgsz = tg_g.size();
                            painter.galley(
                                pos2(
                                    tg_r.center().x - tgsz.x * 0.5_f32,
                                    tg_r.center().y - tgsz.y * 0.5_f32,
                                ),
                                tg_g,
                                tg_ink,
                            );
                            cmd_toggle_rect = Some(tg_r);
                            right_bound = tg_r.left() - 3.0_f32;
                        }

                        let badge_col = p.ink_on(hue, fill);
                        let badge_g = WidgetText::from(
                            RichText::new(&badge)
                                .monospace()
                                .size(9.0_f32)
                                .color(badge_col),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Small,
                        );
                        let badge_sz = badge_g.size();

                        let name_max_w =
                            (right_bound - text_r.left() - badge_sz.x - 8.0_f32).max(20.0_f32);
                        let name_g = WidgetText::from(
                            RichText::new(rev.short_name())
                                .size(10.5_f32)
                                .strong()
                                .color(p.text),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Truncate),
                            name_max_w,
                            TextStyle::Small,
                        );
                        let name_sz = name_g.size();

                        painter.galley(
                            pos2(text_r.left(), top_cy - name_sz.y * 0.5_f32),
                            name_g,
                            p.text,
                        );
                        let badge_x = text_r.left() + name_sz.x.min(name_max_w) + 4.0_f32;
                        if badge_x + badge_sz.x <= right_bound - 2.0_f32 {
                            painter.galley(
                                pos2(badge_x, top_cy - badge_sz.y * 0.5_f32),
                                badge_g,
                                badge_col,
                            );
                        }
                        painter.galley(
                            pos2(arrow_x, top_cy - arrow_sz.y * 0.5_f32),
                            arrow_g,
                            arrow_col,
                        );

                        let head_g = WidgetText::from(
                            RichText::new(&headline).size(10.0_f32).color(p.muted),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Truncate),
                            text_w,
                            TextStyle::Small,
                        );
                        let head_sz = head_g.size();
                        painter.galley(
                            pos2(text_r.left(), bot_cy - head_sz.y * 0.5_f32),
                            head_g,
                            p.muted,
                        );
                    }
                },
            );
        })
        .response;

    let strip_id = ui
        .id()
        .with(("mind-card-latest-change", rev.id, &rev.current.blob_digest));
    let tip = format!(
        "Latest visual change: {} ({badge})\n{headline}\nClick to open interactive diff on Stage Canvas",
        rev.current.path
    );
    let strip_clicked = ui
        .interact(frame_resp.rect, strip_id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked();

    let mut flipped = false;
    if let Some(tg_r) = cmd_toggle_rect {
        let tg_resp = ui
            .interact(
                tg_r,
                ui.id().with(("mind-card-delta-toggle-cmd", rev.id)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Switch strip to latest command output");
        if tg_resp.clicked() {
            flipped = true;
        }
    }

    (strip_clicked && !flipped, flipped)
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

/// Slim interactive semantic change-density sparkline rail painted beneath the
/// Delta Sequence filmstrip (up to 48 bins colored by Created / Modified / Retired).
#[allow(clippy::too_many_arguments)]
fn paint_delta_density_rail(
    ui: &mut Ui,
    slice: &DeltaViewSlice<'_>,
    active_rev_id: Option<u64>,
    newest_first: bool,
    width: f32,
    height: f32,
    p: theme::Palette,
    dark: bool,
) -> Option<(u64, String)> {
    let total = slice.len();
    if total == 0 {
        return None;
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let painter = ui.painter().with_clip_rect(rect);
    let track_bg = if dark { p.plinth } else { p.field };
    painter.rect(
        rect,
        CornerRadius::same(4),
        track_bg,
        Stroke::new(0.6_f32, p.hairline),
        StrokeKind::Inside,
    );

    let bins = total.min(48).max(1);
    let inner = rect.shrink2(vec2(4.0_f32, 2.0_f32));
    if inner.width() <= 4.0_f32 || inner.height() <= 2.0_f32 {
        return None;
    }
    let step = inner.width() / bins as f32;
    let bar_w = (step - 1.2_f32).clamp(1.6_f32, 14.0_f32);

    struct BinStat {
        start: usize,
        count: usize,
        created: usize,
        modified: usize,
        retired: usize,
        has_active: bool,
    }
    let mut stats: Vec<BinStat> = Vec::with_capacity(bins);
    let mut max_count: usize = 1;
    for b in 0..bins {
        let start = (b * total) / bins;
        let end = (((b + 1) * total) / bins).max(start + 1).min(total);
        let mut created = 0usize;
        let mut modified = 0usize;
        let mut retired = 0usize;
        let mut has_active = false;
        for idx in start..end {
            if let Some((_, rev)) = slice.get_display(idx, newest_first) {
                if active_rev_id == Some(rev.id) {
                    has_active = true;
                }
                match rev.change_kind {
                    ChangeKind::Created | ChangeKind::PathRecreated => created += 1,
                    ChangeKind::Retired => retired += 1,
                    ChangeKind::Modified | ChangeKind::MetadataOnly => modified += 1,
                }
            }
        }
        let count = end.saturating_sub(start);
        max_count = max_count.max(count);
        stats.push(BinStat {
            start,
            count,
            created,
            modified,
            retired,
            has_active,
        });
    }

    for (b, st) in stats.iter().enumerate() {
        let tone = if st.retired > 0 && st.retired >= st.created && st.retired >= st.modified {
            CORAL
        } else if st.created >= st.modified && st.created > 0 {
            theme::GREEN
        } else {
            p.amber
        };
        let norm = (st.count as f32 / max_count as f32).clamp(0.32_f32, 1.0_f32);
        let bh = (inner.height() * norm).max(2.0_f32);
        let cx = inner.left() + (b as f32 + 0.5_f32) * step;
        let bar = Rect::from_min_max(
            pos2(cx - bar_w * 0.5_f32, inner.bottom() - bh),
            pos2(cx + bar_w * 0.5_f32, inner.bottom()),
        );
        let col = if st.has_active {
            p.ink(tone)
        } else {
            p.ink(tone).gamma_multiply(if dark { 0.55_f32 } else { 0.50_f32 })
        };
        painter.rect_filled(bar, CornerRadius::same(1), col);
        if st.has_active {
            painter.rect_stroke(
                bar.expand(0.6_f32),
                CornerRadius::same(1),
                Stroke::new(1.0_f32, p.text),
                StrokeKind::Outside,
            );
        }
    }

    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!(
            "Change density across {total} revisions (green = created, amber = modified, coral = retired) · Click to jump"
        ));
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - inner.left()) / inner.width()).clamp(0.0_f32, 0.999_f32);
            let b = (t * bins as f32) as usize;
            if let Some(st) = stats.get(b) {
                if let Some((_, rev)) = slice.get_display(st.start, newest_first) {
                    return Some((rev.id, rev.persona_id.clone()));
                }
            }
        }
    }
    None
}

/// Crisp miniature `10×10px` vector glyph for the active `MindPhase`.
fn paint_phase_vector_glyph(painter: &egui::Painter, rect: Rect, phase: MindPhase, color: Color32) {
    let c = rect.center();
    let r = (rect.width().min(rect.height()) * 0.42_f32).max(2.8_f32);
    match phase {
        MindPhase::Appraising => {
            // Compass diamond + center focus dot
            let pts = vec![
                pos2(c.x, c.y - r),
                pos2(c.x + r, c.y),
                pos2(c.x, c.y + r),
                pos2(c.x - r, c.y),
            ];
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.05_f32, color)));
            painter.circle_filled(c, 1.2_f32, color);
        }
        MindPhase::Reasoning => {
            // 3-node neural triad
            let a = pos2(c.x, c.y - r * 0.85_f32);
            let b = pos2(c.x - r * 0.85_f32, c.y + r * 0.65_f32);
            let d = pos2(c.x + r * 0.85_f32, c.y + r * 0.65_f32);
            let wire = Stroke::new(0.85_f32, color.gamma_multiply(0.75_f32));
            painter.line_segment([a, b], wire);
            painter.line_segment([b, d], wire);
            painter.line_segment([d, a], wire);
            painter.circle_filled(a, 1.35_f32, color);
            painter.circle_filled(b, 1.35_f32, color);
            painter.circle_filled(d, 1.35_f32, color);
        }
        MindPhase::Tool => {
            // Precision ring + 4 cardinal gear ticks
            painter.circle_stroke(c, r * 0.62_f32, Stroke::new(1.1_f32, color));
            for (dx, dy) in [(0.0_f32, -1.0_f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                painter.line_segment(
                    [
                        pos2(c.x + dx * r * 0.65_f32, c.y + dy * r * 0.65_f32),
                        pos2(c.x + dx * r * 1.05_f32, c.y + dy * r * 1.05_f32),
                    ],
                    Stroke::new(1.1_f32, color),
                );
            }
        }
        MindPhase::Composing => {
            // Diagonal fountain nib + ink stroke
            let tip = pos2(c.x - r * 0.85_f32, c.y + r * 0.85_f32);
            let top = pos2(c.x + r * 0.75_f32, c.y - r * 0.75_f32);
            painter.line_segment([tip, top], Stroke::new(1.3_f32, color));
            painter.line_segment(
                [
                    pos2(c.x - r * 0.9_f32, c.y + r * 0.9_f32),
                    pos2(c.x + r * 0.85_f32, c.y + r * 0.9_f32),
                ],
                Stroke::new(0.95_f32, color.gamma_multiply(0.72_f32)),
            );
        }
    }
}

/// Adaptive inline 4-stage phase stepper for Row 1 of a Living Mind Card.
/// Renders full short labels (`Appraise — Reason — Tool — Compose`) when width permits,
/// stepping down smoothly to glowing linked phase dots + active label pill when tighter.
#[allow(clippy::too_many_arguments)]
fn paint_inline_phase_stepper(
    ui: &mut Ui,
    person: &PersonaNow,
    hue: Color32,
    time: f64,
    max_w: f32,
    selected: bool,
    p: theme::Palette,
    dark: bool,
) {
    let active = MindPhase::from_persona(person);
    let active_idx = active.map(MindPhase::index);
    let active_tone = active.map_or(hue, |ph| ph.tone(hue, p));
    let ink = p.ink(active_tone);
    let active_line_col = ink.gamma_multiply(if dark && selected {
        0.74_f32
    } else if dark {
        0.54_f32
    } else {
        0.46_f32
    });
    let inactive_line_col = if dark && selected {
        p.muted
            .lerp_to_gamma(ink, 0.35_f32)
            .gamma_multiply(0.74_f32)
    } else if dark {
        p.border.lerp_to_gamma(p.muted, 0.22_f32)
    } else {
        p.hairline
    };
    let conn_stroke_w = if dark && selected { 1.15_f32 } else { 0.95_f32 };
    let tip = match active {
        Some(ph) => format!("Phase: {} (Appraise → Reason → Tool → Compose)", ph.label()),
        None => "Mind phases: Appraise → Reason → Tool → Compose · calm".to_owned(),
    };

    let show_glyph = active.is_some() && max_w >= 64.0_f32;
    let glyph_reserve = if show_glyph { 13.0_f32 } else { 0.0_f32 };
    let stepper_max_w = (max_w - glyph_reserve).max(24.0_f32);

    if let Some(ph) = active.filter(|_| show_glyph) {
        let (gr, gresp) = ui.allocate_exact_size(vec2(10.0_f32, 14.0_f32), Sense::hover());
        paint_phase_vector_glyph(ui.painter(), gr, ph, ink);
        gresp.on_hover_text(&tip);
    }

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

    if stepper_max_w >= full_min_w {
        let conn_w = ((stepper_max_w - total_full_nodes) / 3.0_f32).clamp(6.0_f32, 12.0_f32);
        let used_w = (total_full_nodes + conn_w * 3.0_f32).min(stepper_max_w);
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
                    active_line_col
                } else {
                    inactive_line_col
                };
                painter.line_segment(
                    [pos2(x + 1.5_f32, cy), pos2(x + conn_w - 1.5_f32, cy)],
                    Stroke::new(conn_stroke_w, line_col),
                );
                x += conn_w;
            }

            let gsz = galley.size();
            if is_active {
                let fill = p.wash(active_tone);
                let pill_ink = p.ink_on(active_tone, fill);
                let pr = Rect::from_min_size(pos2(x, cy - 8.0_f32), vec2(w, 16.0_f32));
                let breath = 0.55_f32
                    + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                painter.rect_filled(pr, CornerRadius::same(8), fill);
                painter.rect_stroke(
                    pr,
                    CornerRadius::same(8),
                    Stroke::new(0.85_f32, p.border_for(active_tone)),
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
                } else if dark && selected {
                    p.muted
                        .lerp_to_gamma(ink, 0.22_f32)
                        .gamma_multiply(0.78_f32)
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
        .is_some_and(|pw| pw + dot_slot * 3.0_f32 + compact_conn * 3.0_f32 + 2.0_f32 <= stepper_max_w);
    let used_w = if show_active_pill {
        (active_pill_w.unwrap_or(0.0_f32)
            + dot_slot * 3.0_f32
            + compact_conn * 3.0_f32
            + 2.0_f32)
            .min(stepper_max_w)
    } else {
        (dot_slot * 4.0_f32 + compact_conn * 3.0_f32 + 4.0_f32).min(stepper_max_w)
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
                active_line_col
            } else {
                inactive_line_col
            };
            painter.line_segment(
                [pos2(x, cy), pos2(x + compact_conn, cy)],
                Stroke::new(conn_stroke_w, line_col),
            );
            x += compact_conn;
        }

        if is_active && show_active_pill {
            let fill = p.wash(active_tone);
            let pill_ink = p.ink_on(active_tone, fill);
            let gsz = galley.size();
            let pw = gsz.x + 15.0_f32;
            let pr = Rect::from_min_size(pos2(x, cy - 8.0_f32), vec2(pw, 16.0_f32));
            let breath =
                0.55_f32 + 0.45_f32 * (((time * 3.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
            painter.rect(
                pr,
                CornerRadius::same(8),
                fill,
                Stroke::new(0.85_f32, p.border_for(active_tone)),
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
                let ring_col = if dark && selected {
                    p.muted
                        .lerp_to_gamma(ink, 0.28_f32)
                        .gamma_multiply(0.78_f32)
                } else {
                    p.muted.gamma_multiply(0.56_f32)
                };
                painter.circle_stroke(
                    c,
                    2.1_f32,
                    Stroke::new(if dark && selected { 0.95_f32 } else { 0.85_f32 }, ring_col),
                );
            }
            x += dot_slot;
        }
    }
    resp.on_hover_text(tip);
}

/// Strictly single-line tool/phase chip + recent execution trail for Row 2 of a Living Mind Card.
#[allow(clippy::too_many_arguments)]
fn paint_inline_tool_trail(
    ui: &mut Ui,
    active_chip: Option<(&str, &str)>,
    recent_tools: &[String],
    max_w: f32,
    row_h: f32,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let h = row_h.max(14.0_f32);
    ui.allocate_ui_with_layout(
        vec2(max_w, h),
        egui::Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(max_w);
            ui.set_min_height(h);
            ui.set_max_height(h);
            ui.spacing_mut().item_spacing.x = 5.0_f32;

            if let Some((label, hover_tip)) = active_chip {
                let fill = widgets::dual_wash(p, dark, tone);
                let ink = p.ink_on(tone, fill);
                let chip_max_text = (ui.available_width() - 12.0_f32).max(24.0_f32);
                let g = WidgetText::from(
                    RichText::new(label)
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
                let (r, resp) =
                    ui.allocate_exact_size(vec2(chip_w, h.min(16.0_f32)), Sense::hover());
                ui.painter().rect(
                    r,
                    CornerRadius::same(7),
                    fill,
                    Stroke::new(0.75_f32, p.border_for(tone)),
                    StrokeKind::Inside,
                );
                ui.painter().galley(
                    pos2(
                        r.center().x - sz.x.min(chip_max_text) * 0.5_f32,
                        r.center().y - sz.y * 0.5_f32,
                    ),
                    g,
                    ink,
                );
                resp.on_hover_text(hover_tip);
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

fn measure_mini_rejection_chip_width(ui: &Ui, count: u32) -> f32 {
    let label = format!("{count} rejected");
    WidgetText::from(RichText::new(label).monospace().size(9.0_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
        .size()
        .x
        .ceil()
        + 10.0_f32
}

fn paint_mini_rejection_chip(
    ui: &mut Ui,
    count: u32,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let fill = widgets::dual_wash(p, dark, CORAL);
    let ink = p.ink_on(CORAL, fill);
    let label = format!("{count} rejected");
    let g = WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(9.0_f32)
            .strong()
            .color(ink),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = g.size();
    let (r, _) = ui.allocate_exact_size(vec2(sz.x + 10.0_f32, 15.0_f32), Sense::hover());
    ui.painter().rect(
        r,
        CornerRadius::same(7),
        fill,
        Stroke::new(0.8_f32, widgets::dual_border(p, dark, CORAL)),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(r.center().x - sz.x * 0.5_f32, r.center().y - sz.y * 0.5_f32),
        g,
        ink,
    );
    r
}

#[allow(clippy::too_many_arguments)]
fn paint_response_or_stance_well(
    ui: &mut Ui,
    person: &PersonaNow,
    last_response: Option<&TurnResponseSummary>,
    hue: Color32,
    well_w: f32,
    well_h: f32,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let well_fill = if dark { p.plinth } else { p.field };
    let well_stroke_w = 0.75_f32;
    let well_margin = Margin {
        left: 8,
        right: 8,
        top: 3,
        bottom: 4,
    };
    let inner_w =
        (well_w - f32::from(well_margin.left + well_margin.right) - well_stroke_w * 2.0_f32)
            .max(100.0_f32);
    let inner_h =
        (well_h - f32::from(well_margin.top + well_margin.bottom) - well_stroke_w * 2.0_f32)
            .max(0.0_f32);
    let hdr_h = 15.0_f32;
    let hdr_gap = 2.0_f32;
    let bottom_inset = 2.0_f32;
    let show_hdr = inner_h >= 28.0_f32;
    let raw_scroll_h = if show_hdr {
        (inner_h - hdr_h - hdr_gap - bottom_inset).max(0.0_f32)
    } else {
        (inner_h - bottom_inset).max(0.0_f32)
    };

    let mut details_clicked = false;
    let is_live = person.state.is_live();

    // Strip lightweight inline markdown emphasis markers once so measurement and rendering match.
    let cleaned_resp: Option<(String, Option<String>)> = last_response.map(|resp| {
        let headline = strip_inline_markdown(resp.headline.trim());
        let cont = strip_inline_markdown(resp.continuation_detail.trim());
        let reason = strip_inline_markdown(resp.work_reason.trim());
        let sub_text = if !cont.is_empty() && cont != headline {
            Some(format!("Next: {cont}"))
        } else if !reason.is_empty() && reason != headline {
            Some(reason)
        } else {
            None
        };
        (headline, sub_text)
    });
    let cleaned_doing: Option<String> = if last_response.is_none() {
        let raw = if !person.doing.trim().is_empty() {
            Some(person.doing.trim())
        } else {
            person
                .last_line
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        raw.map(strip_inline_markdown)
            .filter(|s| !s.trim().is_empty())
    } else {
        None
    };
    let cleaned_stance: Option<String> = if last_response.is_none() {
        person
            .stance
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(strip_inline_markdown)
            .filter(|s| !s.trim().is_empty())
    } else {
        None
    };

    // Snap visible scroll viewport height cleanly to whole rendered lines (with 1px safety
    // below the last fitting row when clipped) so zero ascender slivers ever peek out.
    let wrap_w = inner_w.max(110.0_f32);
    let scroll_h = if raw_scroll_h < 6.0_f32 {
        raw_scroll_h
    } else {
        let phase_offset = if is_live {
            person
                .active_phase_detail
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|phase_txt| {
                    let pg = WidgetText::from(
                        RichText::new(phase_txt)
                            .monospace()
                            .size(9.8_f32)
                            .strong(),
                    )
                    .into_galley(ui, Some(TextWrapMode::Wrap), wrap_w, TextStyle::Small);
                    pg.size().y + 3.0_f32
                })
                .unwrap_or(0.0_f32)
        } else {
            0.0_f32
        };

        let rem_after_phase = (raw_scroll_h - phase_offset).max(0.0_f32);
        if let Some((ref headline, ref sub_text)) = cleaned_resp {
            if !headline.is_empty() && rem_after_phase >= 6.0_f32 {
                let hg = WidgetText::from(RichText::new(headline).size(11.2_f32))
                    .into_galley(ui, Some(TextWrapMode::Wrap), wrap_w, TextStyle::Body);
                let h_total = hg.size().y;
                if h_total > rem_after_phase + 0.25_f32 {
                    (phase_offset + whole_lines_height(&hg, rem_after_phase)).min(raw_scroll_h)
                } else if let Some(ref sub) = sub_text {
                    let y_sub = phase_offset + h_total + 3.0_f32;
                    let rem_sub = raw_scroll_h - y_sub;
                    let sg = WidgetText::from(RichText::new(sub).size(10.2_f32))
                        .into_galley(ui, Some(TextWrapMode::Wrap), wrap_w, TextStyle::Body);
                    let first_sub_h = sg.rows.first().map_or(0.0_f32, |r| r.rect().max.y);
                    if first_sub_h > 0.0_f32 && rem_sub + 0.25_f32 >= first_sub_h {
                        (y_sub + whole_lines_height(&sg, rem_sub)).min(raw_scroll_h)
                    } else {
                        (phase_offset + h_total).min(raw_scroll_h)
                    }
                } else {
                    raw_scroll_h
                }
            } else if let Some(sub) = sub_text.as_deref().filter(|_| rem_after_phase >= 6.0_f32) {
                let sg = WidgetText::from(RichText::new(sub).size(10.2_f32))
                    .into_galley(ui, Some(TextWrapMode::Wrap), wrap_w, TextStyle::Body);
                (phase_offset + whole_lines_height(&sg, rem_after_phase)).min(raw_scroll_h)
            } else {
                raw_scroll_h
            }
        } else if let Some(doing) = cleaned_doing.as_deref().filter(|_| rem_after_phase >= 6.0_f32)
        {
            let dg = WidgetText::from(RichText::new(doing).size(11.2_f32))
                .into_galley(ui, Some(TextWrapMode::Wrap), wrap_w, TextStyle::Body);
            let d_total = dg.size().y;
            if d_total > rem_after_phase + 0.25_f32 {
                (phase_offset + whole_lines_height(&dg, rem_after_phase)).min(raw_scroll_h)
            } else if let Some(quote) = cleaned_stance.as_deref() {
                let y_quote = phase_offset + d_total + 3.0_f32;
                let rem_quote = raw_scroll_h - y_quote;
                let quote_w = (wrap_w - 9.0_f32).max(100.0_f32);
                let qg = WidgetText::from(
                    design::display(format!("“{quote}”"), 13.5_f32).italics(),
                )
                .into_galley(ui, Some(TextWrapMode::Wrap), quote_w, TextStyle::Body);
                let first_q_h = qg.rows.first().map_or(0.0_f32, |r| r.rect().max.y);
                if first_q_h > 0.0_f32 && rem_quote + 0.25_f32 >= first_q_h {
                    (y_quote + whole_lines_height(&qg, rem_quote)).min(raw_scroll_h)
                } else {
                    (phase_offset + d_total).min(raw_scroll_h)
                }
            } else {
                raw_scroll_h
            }
        } else if let Some(quote) =
            cleaned_stance.as_deref().filter(|_| rem_after_phase >= 6.0_f32)
        {
            let quote_w = (wrap_w - 9.0_f32).max(100.0_f32);
            let qg = WidgetText::from(design::display(format!("“{quote}”"), 13.5_f32).italics())
                .into_galley(ui, Some(TextWrapMode::Wrap), quote_w, TextStyle::Body);
            if qg.size().y > rem_after_phase + 0.25_f32 {
                (phase_offset + whole_lines_height(&qg, rem_after_phase)).min(raw_scroll_h)
            } else {
                raw_scroll_h
            }
        } else {
            raw_scroll_h
        }
    };

    egui::Frame::new()
        .fill(well_fill)
        .stroke(Stroke::new(well_stroke_w, p.hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(well_margin)
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(inner_w);
                ui.set_min_height(inner_h);
                ui.set_max_height(inner_h);
                ui.spacing_mut().item_spacing.y = hdr_gap;

                if show_hdr {
                    // Lay out `"Details ↗"` FIRST (right-to-left) and strictly clip left header
                    // content to `inner_w - details_w - 8.0` so status pills NEVER collide.
                    ui.allocate_ui_with_layout(
                        vec2(inner_w, hdr_h),
                        egui::Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_width(inner_w);
                            ui.spacing_mut().item_spacing.x = 0.0_f32;
                            let det_btn = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Details ↗")
                                            .monospace()
                                            .size(8.8_f32)
                                            .color(p.muted),
                                    )
                                    .small()
                                    .frame(false),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "Inspect {}'s commands, responses & handoffs in Flow & Outputs",
                                    person.label
                                ));
                            if det_btn.clicked() {
                                details_clicked = true;
                            }
                            ui.add_space(8.0_f32);

                            let left_w = ui.available_width().max(0.0_f32);
                            ui.allocate_ui_with_layout(
                                vec2(left_w, hdr_h),
                                egui::Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_max_width(left_w);
                                    ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;

                                    if let Some(resp) = last_response {
                                        let title_col = p.ink_on(hue, well_fill);
                                        let full_title = if is_live {
                                            "PREVIOUS RESPONSE"
                                        } else {
                                            "LAST RESPONSE"
                                        };
                                        let short_title = if is_live {
                                            "PREVIOUS"
                                        } else {
                                            "RESPONSE"
                                        };
                                        let make_title_galley = |ui: &Ui, txt: &str| {
                                            WidgetText::from(
                                                RichText::new(txt)
                                                    .monospace()
                                                    .size(8.8_f32)
                                                    .strong()
                                                    .extra_letter_spacing(0.5_f32)
                                                    .color(title_col),
                                            )
                                            .into_galley(
                                                ui,
                                                Some(TextWrapMode::Extend),
                                                f32::INFINITY,
                                                TextStyle::Small,
                                            )
                                        };

                                        let ts = if resp.updated > 0 {
                                            resp.updated
                                        } else {
                                            resp.created
                                        };
                                        let ts_galley = (ts > 0).then(|| {
                                            WidgetText::from(
                                                RichText::new(format!("· {}", clock(ts)))
                                                    .monospace()
                                                    .size(8.8_f32)
                                                    .color(p.muted),
                                            )
                                            .into_galley(
                                                ui,
                                                Some(TextWrapMode::Extend),
                                                f32::INFINITY,
                                                TextStyle::Small,
                                            )
                                        });
                                        let ts_slot = ts_galley
                                            .as_ref()
                                            .map_or(0.0_f32, |g| g.size().x.ceil() + 5.0_f32);

                                        let st = resp.work_status.trim();
                                        let st_spec = (!st.is_empty()).then(|| {
                                            let st_label = humanize_work_status(st);
                                            let st_tone = work_status_tone(st, p);
                                            let sf = widgets::dual_wash(p, dark, st_tone);
                                            let si = p.ink_on(st_tone, sf);
                                            let sg = WidgetText::from(
                                                RichText::new(st_label)
                                                    .monospace()
                                                    .size(8.4_f32)
                                                    .strong()
                                                    .color(si),
                                            )
                                            .into_galley(
                                                ui,
                                                Some(TextWrapMode::Extend),
                                                f32::INFINITY,
                                                TextStyle::Small,
                                            );
                                            let pw = sg.size().x.ceil() + 7.0_f32;
                                            (st_label, st_tone, sf, si, sg, pw)
                                        });
                                        let pill_slot = st_spec
                                            .as_ref()
                                            .map_or(0.0_f32, |(_, _, _, _, _, pw)| *pw + 5.0_f32);

                                        let mut title_g = make_title_galley(
                                            ui,
                                            if inner_w < 270.0_f32 {
                                                short_title
                                            } else {
                                                full_title
                                            },
                                        );
                                        if inner_w >= 270.0_f32
                                            && title_g.size().x.ceil() + ts_slot + pill_slot
                                                > left_w + 0.5_f32
                                        {
                                            title_g = make_title_galley(ui, short_title);
                                        }

                                        let title_sz = title_g.size();
                                        let title_w = title_sz.x.ceil();
                                        let show_ts = ts_galley.is_some()
                                            && title_w + ts_slot + pill_slot <= left_w + 0.5_f32;

                                        let title_alloc_w = title_w.min(left_w).max(1.0_f32);
                                        let (tr, _) = ui.allocate_exact_size(
                                            vec2(title_alloc_w, hdr_h),
                                            Sense::hover(),
                                        );
                                        ui.painter().galley(
                                            pos2(
                                                tr.left(),
                                                tr.center().y - title_sz.y * 0.5_f32,
                                            ),
                                            title_g,
                                            title_col,
                                        );

                                        if show_ts {
                                            if let Some(tg) = ts_galley {
                                                let tsz = tg.size();
                                                let (tsr, _) = ui.allocate_exact_size(
                                                    vec2(tsz.x.ceil(), hdr_h),
                                                    Sense::hover(),
                                                );
                                                ui.painter().galley(
                                                    pos2(
                                                        tsr.left(),
                                                        tsr.center().y - tsz.y * 0.5_f32,
                                                    ),
                                                    tg,
                                                    p.muted,
                                                );
                                            }
                                        }

                                        if let Some((st_label, st_tone, sf, si, sg, pw)) = st_spec {
                                            let rem_for_pill = ui.available_width();
                                            if rem_for_pill >= 24.0_f32 {
                                                let (draw_g, draw_pw) =
                                                    if pw <= rem_for_pill + 0.5_f32 {
                                                        (sg, pw)
                                                    } else {
                                                        let max_tw =
                                                            (rem_for_pill - 7.0_f32).max(12.0_f32);
                                                        let tg = WidgetText::from(
                                                            RichText::new(st_label)
                                                                .monospace()
                                                                .size(8.4_f32)
                                                                .strong()
                                                                .color(si),
                                                        )
                                                        .into_galley(
                                                            ui,
                                                            Some(TextWrapMode::Truncate),
                                                            max_tw,
                                                            TextStyle::Small,
                                                        );
                                                        let tw = (tg.size().x.min(max_tw).ceil()
                                                            + 7.0_f32)
                                                            .min(rem_for_pill);
                                                        (tg, tw)
                                                    };
                                                let ssz = draw_g.size();
                                                let (sr, _) = ui.allocate_exact_size(
                                                    vec2(draw_pw, 13.0_f32),
                                                    Sense::hover(),
                                                );
                                                let pill_painter =
                                                    ui.painter().with_clip_rect(sr);
                                                pill_painter.rect(
                                                    sr,
                                                    CornerRadius::same(4),
                                                    sf,
                                                    Stroke::new(
                                                        0.65_f32,
                                                        widgets::dual_border(p, dark, st_tone),
                                                    ),
                                                    StrokeKind::Inside,
                                                );
                                                pill_painter.galley(
                                                    pos2(
                                                        sr.center().x
                                                            - ssz.x
                                                                .min((draw_pw - 6.0_f32).max(0.0_f32))
                                                                * 0.5_f32,
                                                        sr.center().y - ssz.y * 0.5_f32,
                                                    ),
                                                    draw_g,
                                                    si,
                                                );
                                            }
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("STANCE")
                                                    .monospace()
                                                    .size(8.8_f32)
                                                    .strong()
                                                    .extra_letter_spacing(0.5_f32)
                                                    .color(p.ink_on(hue, well_fill)),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                        let (basis_lbl, basis_tone) = match person.eval_basis.as_str()
                                        {
                                            "Contextual" => ("Contextual", TEAL),
                                            "Baseline" => ("Baseline", p.amber),
                                            _ => ("Pending", p.muted),
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("· {basis_lbl}"))
                                                    .monospace()
                                                    .size(8.8_f32)
                                                    .color(p.ink_on(basis_tone, well_fill)),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                    }
                                },
                            );
                        },
                    );
                }

                if scroll_h >= 6.0_f32 {
                    ui.scope(|ui| {
                        ui.visuals_mut().clip_rect_margin = 0.0_f32;
                        let strict_clip_bottom = ui.cursor().min.y + scroll_h;
                        egui::ScrollArea::vertical()
                            .id_salt(("theater-thought", &person.id))
                            .min_scrolled_height(scroll_h)
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let cur_clip = ui.clip_rect();
                                let clamped_bottom =
                                    cur_clip.max.y.min(strict_clip_bottom).max(cur_clip.min.y);
                                ui.set_clip_rect(Rect::from_min_max(
                                    cur_clip.min,
                                    pos2(cur_clip.max.x, clamped_bottom),
                                ));
                                let text_w = wrap_w.min(ui.available_width().max(110.0_f32));
                                ui.set_width(text_w);
                                ui.spacing_mut().item_spacing.y = 3.0_f32;

                                // Active live phase callout when acting/thinking before streaming tokens
                                if is_live {
                                    if let Some(phase_txt) = person
                                        .active_phase_detail
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                    {
                                        let phase_tone =
                                            if person.tool_queued { p.amber } else { TEAL };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(phase_txt)
                                                    .monospace()
                                                    .size(9.8_f32)
                                                    .strong()
                                                    .color(p.ink_on(phase_tone, well_fill)),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                }

                                if let Some((ref headline, ref sub_text)) = cleaned_resp {
                                    if !headline.is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(headline)
                                                    .size(11.2_f32)
                                                    .color(p.text),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                    if let Some(ref sub) = sub_text {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub)
                                                    .size(10.2_f32)
                                                    .color(p.muted),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                } else {
                                    if let Some(doing) = cleaned_doing.as_deref() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(doing).size(11.2_f32).color(p.text),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                    if let Some(quote) = cleaned_stance.as_deref() {
                                        let quote_col = p.text.lerp_to_gamma(
                                            p.muted,
                                            if dark { 0.16_f32 } else { 0.12_f32 },
                                        );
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
                                                            design::display(
                                                                format!("“{quote}”"),
                                                                13.5_f32,
                                                            )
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
                                            Stroke::new(
                                                1.8_f32,
                                                p.ink(hue).gamma_multiply(0.55_f32),
                                            ),
                                        );
                                    } else if cleaned_doing.is_none() && !is_live {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new("Quiet on the Stage")
                                                    .size(11.0_f32)
                                                    .color(p.muted),
                                            )
                                            .wrap()
                                            .selectable(false),
                                        );
                                    }
                                }
                            });
                    });
                }
            });
        });

    details_clicked
}

fn paint_passing_pill(
    ui: &mut Ui,
    view: &View,
    target: &RelayTarget,
    snippet: Option<&str>,
    created: Option<i64>,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let (label, tone) = match target {
        RelayTarget::Peer(peer_id) => {
            let name = clip(view.model.label(peer_id), 14);
            (format!("→ {name}"), view.color(peer_id))
        }
        RelayTarget::SelfLoop { streak, .. } => {
            let lbl = if *streak >= 2 {
                format!("↻ Self ×{streak}")
            } else {
                "↻ Self".to_owned()
            };
            (lbl, p.amber)
        }
        RelayTarget::Team(_) => ("→ Team".to_owned(), p.blue),
        RelayTarget::User | RelayTarget::Operator(_) => ("→ You".to_owned(), p.accent),
        RelayTarget::Runtime => ("→ Runtime".to_owned(), p.muted),
    };

    let fill = widgets::dual_wash(p, dark, tone);
    let border = widgets::dual_border(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let g = WidgetText::from(
        RichText::new(&label)
            .monospace()
            .size(9.2_f32)
            .strong()
            .color(ink),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = g.size();
    let pw = (sz.x.ceil() + 12.0_f32).min(136.0_f32);
    let (r, resp) = ui.allocate_exact_size(vec2(pw, 18.0_f32), Sense::click());
    if ui.is_rect_visible(r) {
        let hovered = resp.hovered();
        let draw_fill = if hovered {
            fill.lerp_to_gamma(tone, if dark { 0.14_f32 } else { 0.08_f32 })
        } else {
            fill
        };
        let painter = ui.painter().with_clip_rect(r);
        painter.rect(
            r,
            CornerRadius::same(9),
            draw_fill,
            Stroke::new(if hovered { 1.1_f32 } else { 0.8_f32 }, border),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(r.center().x - sz.x * 0.5_f32, r.center().y - sz.y * 0.5_f32),
            g,
            ink,
        );
    }

    let mut tip = format!("Passed {label}");
    if let Some(ts) = created.filter(|&t| t > 0) {
        tip.push_str(&format!(" · {} UTC", clock(ts)));
    }
    if let Some(sn) = snippet.map(str::trim).filter(|s| !s.is_empty()) {
        tip.push_str(&format!("\n{}", clip(sn, 140)));
    }
    tip.push_str("\nClick to inspect in Flow & Outputs");

    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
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
        // Reserve a clean 6px trailing buffer before the right-aligned `→ You` passing pill,
        // and only render a second drive chip when comfortable room remains (preventing `"▲ Explo..."`).
        let avail = (ui.available_width() - 6.0_f32).max(0.0_f32);
        let min_w = if idx == 0 { 64.0_f32 } else { 108.0_f32 };
        if avail < min_w {
            break;
        }
        let name = if drive.label.trim().is_empty() {
            drive.id.as_str()
        } else {
            drive.label.as_str()
        };
        let is_shift = has_shifts && drive.delta.is_finite() && drive.delta.abs() >= 0.015_f32;
        let show_bar = avail >= 116.0_f32;
        let bar_slot_w = if show_bar { 26.0_f32 } else { 0.0_f32 };
        let slot_max_w = if idx == 0 && count > 1 && avail >= 220.0_f32 {
            (avail * 0.50_f32).max(96.0_f32)
        } else {
            avail
        };
        let text_max_w = (slot_max_w - bar_slot_w).max(48.0_f32);

        let (prefix, suffix, bar_val, tone, col) = if is_shift {
            let arrow = if drive.delta > 0.0_f32 { "▴ " } else { "▾ " };
            let tone = if drive.delta > 0.0_f32 { TEAL } else { CORAL };
            (
                arrow,
                format!(" {:+.2}", drive.delta),
                (drive.delta * 2.2_f32).clamp(-1.0_f32, 1.0_f32),
                tone,
                p.ink(tone),
            )
        } else {
            (
                "",
                format!(" {:+.2}", drive.value),
                drive.value.clamp(-1.0_f32, 1.0_f32),
                hue,
                p.muted.lerp_to_gamma(p.ink(hue), 0.35_f32),
            )
        };

        // Fit name + optional numeric shift cleanly without ever stacking two ellipses (`… …`).
        let clean_name = name.trim().trim_end_matches(['…', '.', ' ']);
        let full_txt = format!("{prefix}{clean_name}{suffix}");
        let full_g =
            WidgetText::from(RichText::new(&full_txt).monospace().size(9.5_f32).color(col))
                .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);

        let g = if full_g.size().x <= text_max_w {
            full_g
        } else {
            let affix = format!("{prefix}…{suffix}");
            let affix_w =
                WidgetText::from(RichText::new(&affix).monospace().size(9.5_f32).color(col))
                    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
                    .size()
                    .x;
            let name_budget = text_max_w - affix_w;
            let mut fitted_with_suffix: Option<Arc<egui::Galley>> = None;
            if name_budget >= 24.0_f32 {
                for (byte_idx, ch) in clean_name.char_indices() {
                    let end = byte_idx + ch.len_utf8();
                    let cand_prefix =
                        clean_name[..end].trim_end_matches([',', ';', ':', '.', '…', ' ']);
                    if cand_prefix.is_empty() {
                        continue;
                    }
                    let cand = format!("{prefix}{cand_prefix}…{suffix}");
                    let cg =
                        WidgetText::from(RichText::new(&cand).monospace().size(9.5_f32).color(col))
                            .into_galley(
                                ui,
                                Some(TextWrapMode::Extend),
                                f32::INFINITY,
                                TextStyle::Small,
                            );
                    if cg.size().x <= text_max_w {
                        if cand_prefix.chars().count() >= 4 {
                            fitted_with_suffix = Some(cg);
                        }
                    } else {
                        break;
                    }
                }
            }
            if let Some(fg) = fitted_with_suffix {
                fg
            } else {
                let fallback = format!("{prefix}{clean_name}");
                WidgetText::from(RichText::new(&fallback).monospace().size(9.5_f32).color(col))
                    .into_galley(
                        ui,
                        Some(TextWrapMode::Truncate),
                        text_max_w,
                        TextStyle::Small,
                    )
            }
        };
        let gsz = g.size();
        let text_w = gsz.x.min(text_max_w).ceil();
        let total_w = (text_w + bar_slot_w).min(slot_max_w);
        let (r, resp) = ui.allocate_exact_size(vec2(total_w, 15.0_f32), Sense::hover());
        let painter = ui.painter().with_clip_rect(r);
        painter.galley(pos2(r.left(), r.center().y - gsz.y * 0.5_f32), g, col);

        // Crisp 22×3.5px bipolar micro-bar next to top shifted drives.
        if show_bar && r.width() >= text_w + 24.0_f32 {
            let cy = r.center().y;
            let track = Rect::from_min_max(
                pos2(r.left() + text_w + 4.0_f32, cy - 1.75_f32),
                pos2(r.left() + text_w + 26.0_f32, cy + 1.75_f32),
            );
            painter.rect_filled(track, CornerRadius::same(2), p.plinth);
            painter.rect_stroke(
                track,
                CornerRadius::same(2),
                Stroke::new(0.5_f32, p.hairline),
                StrokeKind::Inside,
            );
            let mid_x = track.center().x;
            let half = (track.width() * 0.5_f32 - 0.5_f32).max(1.0_f32);
            if bar_val.abs() > 0.02_f32 {
                let span = (bar_val.abs() * half).max(1.5_f32);
                let fill_r = if bar_val >= 0.0_f32 {
                    Rect::from_min_max(pos2(mid_x, track.top()), pos2(mid_x + span, track.bottom()))
                } else {
                    Rect::from_min_max(pos2(mid_x - span, track.top()), pos2(mid_x, track.bottom()))
                };
                painter.rect_filled(fill_r, CornerRadius::same(1), p.ink(tone));
            }
            painter.line_segment(
                [pos2(mid_x, track.top() - 0.5_f32), pos2(mid_x, track.bottom() + 0.5_f32)],
                Stroke::new(0.75_f32, p.muted.gamma_multiply(0.55_f32)),
            );
        }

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


// ---------------------------------------------------------------------------
// Interactive `Flow & Outputs` Visual Signal-Flow Relay & Terminal Inspector
// ---------------------------------------------------------------------------

fn clock_hms(ts: i64) -> String {
    let day = ts.rem_euclid(86400);
    let h = day / 3600;
    let m = (day % 3600) / 60;
    let s = day % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn format_duration_ms(ms: u64) -> String {
    if ms == 0 {
        "<1s".to_owned()
    } else if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0_f64)
    } else {
        let secs = ms / 1000;
        format!("{}m{:02}s", secs / 60, secs % 60)
    }
}

pub(super) fn humanize_work_status(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("ongoing") {
        "Ongoing"
    } else if trimmed.eq_ignore_ascii_case("partial") {
        "Partial"
    } else if trimmed.eq_ignore_ascii_case("blocked") {
        "Blocked"
    } else if trimmed.eq_ignore_ascii_case("individual_sufficient") {
        "Slice ready"
    } else if trimmed.eq_ignore_ascii_case("shared_sufficient") {
        "Shared sufficient"
    } else {
        trimmed
    }
}

fn work_status_tone(status: &str, p: theme::Palette) -> Color32 {
    let trimmed = status.trim();
    match trimmed {
        "ongoing" => return TEAL,
        "partial" => return p.amber,
        "blocked" => return CORAL,
        "individual_sufficient" => return p.accent,
        "shared_sufficient" => return theme::GREEN,
        _ => {}
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "ongoing" => TEAL,
        "partial" => p.amber,
        "blocked" => CORAL,
        "individual_sufficient" | "slice ready" => p.accent,
        "shared_sufficient" | "shared sufficient" => theme::GREEN,
        _ if lower.contains("ready") || lower.contains("done") || lower.contains("complete") => {
            theme::GREEN
        }
        _ if lower.contains("wait") || lower.contains("pause") || lower.contains("hold") => p.amber,
        _ if lower.contains("block") || lower.contains("fail") || lower.contains("err") => CORAL,
        _ if lower.contains("work") || lower.contains("active") || lower.contains("run") => TEAL,
        _ => p.muted,
    }
}

fn command_status_pill_spec(cmd: &CommandRunSummary, p: theme::Palette) -> (String, Color32) {
    if cmd.is_live {
        if cmd.live_state == "pending" {
            ("QUEUED".to_owned(), p.amber)
        } else {
            ("RUN".to_owned(), TEAL)
        }
    } else if cmd.timed_out {
        ("TIMEOUT".to_owned(), CORAL)
    } else if cmd.cancelled {
        ("CANCEL".to_owned(), CORAL)
    } else if cmd.success && !cmd.problem {
        match cmd.exit_code {
            Some(c) => (format!("✓ {c}"), theme::GREEN),
            None => ("✓ OK".to_owned(), theme::GREEN),
        }
    } else {
        match cmd.exit_code {
            Some(c) => (format!("✗ {c}"), CORAL),
            None => ("✗ ERR".to_owned(), CORAL),
        }
    }
}

fn command_output_preview_line(
    cmd: &CommandRunSummary,
    well_fill: Color32,
    p: theme::Palette,
) -> (String, Color32) {
    let stderr = cmd.stderr_preview.trim();
    let stdout = cmd.stdout_preview.trim();
    if (cmd.problem || !stderr.is_empty()) && !stderr.is_empty() {
        (
            meaningful_output_preview(stderr, 120),
            p.ink_on(CORAL, well_fill),
        )
    } else if !stdout.is_empty() {
        (meaningful_output_preview(stdout, 120), p.muted)
    } else if !cmd.outputs.is_empty() {
        let n = cmd.outputs.len();
        (
            format!("→ {n} output {}", if n == 1 { "file" } else { "files" }),
            p.ink_on(TEAL, well_fill),
        )
    } else if cmd.is_live {
        (
            format!("{} · {}", cmd.live_state, cmd.directory_mode),
            p.ink_on(TEAL, well_fill),
        )
    } else if let Some(err) = cmd.error.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        (clip(err, 96), p.ink_on(CORAL, well_fill))
    } else {
        ("(no output)".to_owned(), p.muted.gamma_multiply(0.72_f32))
    }
}

/// True when a line is empty or contains only structural braces/punctuation/dividers
/// (`{`, `}`, `},`, `[`, `]`, `---`, `===`, etc.).
fn is_boilerplate_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return true;
    }
    t.chars().all(|c| {
        matches!(
            c,
            '{' | '}'
                | '['
                | ']'
                | '('
                | ')'
                | ','
                | ':'
                | ';'
                | '-'
                | '='
                | '_'
                | '*'
                | '~'
                | '#'
                | '|'
                | '+'
                | '/'
                | '\\'
                | '`'
                | '.'
                | ' '
                | '\t'
        )
    })
}

/// Parse a pretty-printed JSON line `"key": <val>` into `(key, value_without_trailing_comma)`.
fn parse_json_key_line(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix('"')?;
    let mut escaped = false;
    let mut key_end = None;
    for (i, ch) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            key_end = Some(i);
            break;
        }
    }
    let key_end = key_end?;
    let key = &rest[..key_end];
    if key.is_empty() {
        return None;
    }
    let after_key = rest[key_end + 1..].trim_start();
    let val = after_key
        .strip_prefix(':')?
        .trim()
        .trim_end_matches(',')
        .trim();
    Some((key, val))
}

/// True when `text` begins as multi-line pretty-printed JSON (`{\n  "key": ...` or `[\n ...`).
fn looks_like_pretty_json(text: &str) -> bool {
    let mut saw_opener = false;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if matches!(line, "{" | "[") {
            saw_opener = true;
            continue;
        }
        if is_boilerplate_line(line) {
            continue;
        }
        if parse_json_key_line(line).is_some() {
            return true;
        }
        return saw_opener && (line.starts_with('"') || line.starts_with('{'));
    }
    false
}

/// Extract a crisp, informative single-line preview from command stdout/stderr:
/// skips empty and pure brace/punctuation lines (`{`, `}`, `},`, `[`, `]`, `---`, `===`)
/// and, for pretty-printed JSON, joins 2–3 informative `"key": value` leaf lines
/// (e.g. `clearance: 74 · silk_over_copper: 1 · lib_footprint_issues: 199`).
fn meaningful_output_preview(text: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(16);
    if looks_like_pretty_json(text) {
        let mut primary_leaves: Vec<String> = Vec::new();
        let mut secondary_leaves: Vec<String> = Vec::new();
        for line in text.lines().map(str::trim) {
            if let Some((key, raw_val)) = parse_json_key_line(line) {
                if raw_val.is_empty() || matches!(raw_val, "{" | "[") {
                    continue;
                }
                let is_empty_val = matches!(raw_val, "{}" | "[]" | "\"\"" | "null");
                let clean_val = if let Some(inner) = raw_val.strip_prefix('"') {
                    inner.strip_suffix('"').unwrap_or(inner).trim()
                } else {
                    raw_val
                };
                if clean_val.is_empty() {
                    continue;
                }
                let entry = format!("{}: {}", clip(key, 32), clip(clean_val, 32));
                if is_empty_val {
                    if secondary_leaves.len() < 3 {
                        secondary_leaves.push(entry);
                    }
                } else {
                    primary_leaves.push(entry);
                    if primary_leaves.len() >= 3 {
                        break;
                    }
                }
            }
        }
        if !primary_leaves.is_empty() {
            return clip(&primary_leaves.join(" · "), max_chars);
        }
        if !secondary_leaves.is_empty() {
            return clip(&secondary_leaves.join(" · "), max_chars);
        }
        let mut scalars: Vec<String> = Vec::new();
        for line in text.lines().map(str::trim) {
            if is_boilerplate_line(line) {
                continue;
            }
            let cleaned = line.trim_end_matches(',').trim();
            let cleaned = cleaned
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(cleaned)
                .trim();
            if !cleaned.is_empty() && !is_boilerplate_line(cleaned) {
                scalars.push(clip(cleaned, 36));
                if scalars.len() >= 3 {
                    break;
                }
            }
        }
        if !scalars.is_empty() {
            return clip(&scalars.join(" · "), max_chars);
        }
    }

    if let Some(line) = text
        .lines()
        .map(str::trim)
        .find(|l| !is_boilerplate_line(l))
    {
        return clip(line, max_chars);
    }

    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| clip(l, max_chars))
        .unwrap_or_default()
}

/// Strip lightweight inline markdown emphasis markers (`**bold**`, `__bold__`, `*italic*`,
/// `` `code` ``, `[label](target)`, `~~strike~~`, and `# ` heading prefixes) so compact
/// snippets read cleanly like `LATEST TEAM DIALOGUE`.
fn strip_inline_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut at_line_start = true;

    while i < len {
        // Strip leading ATX heading markers (`# `, `## `, ...) at line starts.
        if at_line_start && bytes[i] == b'#' {
            let mut j = i;
            while j < len && bytes[j] == b'#' && j - i < 6 {
                j += 1;
            }
            if j < len && bytes[j] == b' ' {
                i = j + 1;
                at_line_start = false;
                continue;
            }
        }

        // Convert `[label](target)` markdown links to plain `label` (preserving `[tag]`).
        if bytes[i] == b'[' {
            if let Some(close_bracket_rel) = text[i + 1..].find("](") {
                let close_bracket = i + 1 + close_bracket_rel;
                let label = &text[i + 1..close_bracket];
                if !label.contains('\n') && !label.contains('[') {
                    let after_open_paren = close_bracket + 2;
                    if let Some(close_paren_rel) = text[after_open_paren..].find(')') {
                        let target = &text[after_open_paren..after_open_paren + close_paren_rel];
                        if !target.contains('\n') {
                            out.push_str(&strip_inline_markdown(label));
                            i = after_open_paren + close_paren_rel + 1;
                            at_line_start = false;
                            continue;
                        }
                    }
                }
            }
        }

        // Strip double-character inline emphasis markers: `**`, `__`, `~~`.
        if i + 1 < len {
            let pair = (bytes[i], bytes[i + 1]);
            if matches!(pair, (b'*', b'*') | (b'_', b'_') | (b'~', b'~')) {
                i += 2;
                continue;
            }
        }

        // Strip inline code backticks (`` ` ``).
        if bytes[i] == b'`' {
            i += 1;
            continue;
        }

        // Strip single `*` emphasis markers while keeping spaced multiplication (`3 * 4`).
        if bytes[i] == b'*' {
            let prev_space = i == 0 || bytes[i - 1].is_ascii_whitespace();
            let next_space = i + 1 >= len || bytes[i + 1].is_ascii_whitespace();
            if !(prev_space && next_space) {
                i += 1;
                continue;
            }
        }

        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        at_line_start = ch == '\n';
        i += ch.len_utf8();
    }

    out
}

/// Return the exact pixel height of the largest prefix of complete wrapped rows
/// in `galley` that fit within `max_h` (minus a 1px safety buffer whenever hidden
/// rows remain below) so bottom lines and next-line ascenders are never half-sliced.
fn whole_lines_height(galley: &egui::Galley, max_h: f32) -> f32 {
    if max_h <= 0.0_f32 || galley.rows.is_empty() {
        return 0.0_f32;
    }
    let mut best = 0.0_f32;
    let mut clipped_any = false;
    for row in &galley.rows {
        let row_bottom = row.rect().max.y;
        if row_bottom <= max_h + 0.25_f32 {
            best = row_bottom;
        } else {
            clipped_any = true;
            break;
        }
    }
    if best > 0.0_f32 {
        let snapped = if clipped_any {
            (best - 1.0_f32).max(1.0_f32).floor()
        } else {
            best
        };
        snapped.min(max_h)
    } else {
        max_h
    }
}

fn relay_badge_spec(relay: &FlowRelay, p: theme::Palette) -> (String, Color32) {
    if relay.kind == FlowRelayKind::Command {
        if let Some(cmd) = &relay.command {
            if cmd.is_live {
                return if cmd.live_state == "pending" {
                    ("QUEUED".to_owned(), p.amber)
                } else {
                    ("RUN".to_owned(), TEAL)
                };
            }
            if cmd.timed_out {
                return ("TIMEOUT".to_owned(), CORAL);
            }
            if cmd.cancelled {
                return ("CANCEL".to_owned(), CORAL);
            }
            if cmd.success && !cmd.problem {
                return (format!("CMD ✓{}", cmd.exit_code.unwrap_or(0)), theme::GREEN);
            }
            return match cmd.exit_code {
                Some(c) => (format!("CMD ✗{c}"), CORAL),
                None => ("CMD ✗".to_owned(), CORAL),
            };
        }
        return if relay.problem {
            ("CMD ✗".to_owned(), CORAL)
        } else {
            ("CMD".to_owned(), theme::GREEN)
        };
    }
    match relay.kind {
        FlowRelayKind::Handoff => ("HANDOFF".to_owned(), p.blue),
        FlowRelayKind::Message => ("MSG".to_owned(), p.blue),
        FlowRelayKind::FileHandoff => ("FILE".to_owned(), p.amber),
        FlowRelayKind::Delivery => ("DELIVERY".to_owned(), theme::GREEN),
        FlowRelayKind::Review => {
            if relay.problem {
                ("REVIEW ✗".to_owned(), CORAL)
            } else {
                ("REVIEW".to_owned(), theme::GREEN)
            }
        }
        FlowRelayKind::Agreement => {
            if relay.problem {
                ("AGREE !".to_owned(), CORAL)
            } else {
                ("AGREE".to_owned(), INDIGO_AGREEMENT)
            }
        }
        FlowRelayKind::Command => ("CMD".to_owned(), theme::GREEN),
    }
}

fn actor_display_name(view: &View, actor: &str, is_operator: bool) -> String {
    if is_operator || actor.eq_ignore_ascii_case("user") || actor.starts_with("operator:") {
        let trimmed = actor.strip_prefix("operator:").unwrap_or(actor).trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("user") {
            "You".to_owned()
        } else {
            trimmed.to_owned()
        }
    } else if actor.is_empty() {
        "System".to_owned()
    } else {
        view.model.label(actor).to_owned()
    }
}

fn actor_tone(view: &View, actor: &str, is_operator: bool, p: theme::Palette) -> Color32 {
    if is_operator || actor.eq_ignore_ascii_case("user") || actor.starts_with("operator:") {
        p.accent
    } else if actor.is_empty() {
        p.muted
    } else {
        view.color(actor)
    }
}

fn paint_actor_avatar(
    ui: &Ui,
    view: &View,
    rect: Rect,
    actor: &str,
    is_operator: bool,
    p: theme::Palette,
    dark: bool,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    if !is_operator && !actor.is_empty() && view.model.persona(actor).is_some() {
        view.paint_sigil(ui, rect, actor);
    } else {
        let tone = actor_tone(view, actor, is_operator, p);
        let fill = widgets::dual_wash(p, dark, tone);
        let ink = p.ink_on(tone, fill);
        let painter = ui.painter();
        let rad = rect.width().min(rect.height()) * 0.46_f32;
        painter.circle_filled(rect.center(), rad, fill);
        painter.circle_stroke(
            rect.center(),
            rad,
            Stroke::new(0.85_f32, widgets::dual_border(p, dark, tone)),
        );
        let initial = actor_display_name(view, actor, is_operator)
            .chars()
            .next()
            .unwrap_or('Y')
            .to_ascii_uppercase()
            .to_string();
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            initial,
            FontId::proportional((rect.height() * 0.54_f32).clamp(8.5_f32, 12.0_f32)),
            ink,
        );
    }
}

/// Paint a crisp vector horizontal arrow using `egui::Painter` geometry.
#[allow(clippy::too_many_arguments)]
fn paint_vector_arrow(
    painter: &egui::Painter,
    x0: f32,
    x1: f32,
    cy: f32,
    color: Color32,
    stroke_w: f32,
    head_len: f32,
    head_half_h: f32,
) {
    if x1 <= x0 + head_len + 2.0_f32 {
        return;
    }
    let shaft_end = (x1 - head_len + 0.8_f32).max(x0);
    painter.line_segment(
        [pos2(x0, cy), pos2(shaft_end, cy)],
        Stroke::new(stroke_w, color),
    );
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(x1, cy),
            pos2(x1 - head_len, cy - head_half_h),
            pos2(x1 - head_len, cy + head_half_h),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Paint a crisp curved amber self-loop return arc using `egui::Painter` geometry.
fn paint_self_loop_arc(
    painter: &egui::Painter,
    x0: f32,
    x1: f32,
    cy: f32,
    color: Color32,
    stroke_w: f32,
) {
    let span = (x1 - x0).max(12.0_f32);
    let mid_x = (x0 + x1) * 0.5_f32;
    let arch_h = (span * 0.34_f32).clamp(4.5_f32, 9.5_f32);
    let steps = 8usize;
    let p0 = pos2(x0, cy + 1.5_f32);
    let p1 = pos2(mid_x, cy - arch_h);
    let p2 = pos2(x1 - 3.6_f32, cy + 1.0_f32);
    let mut pts = Vec::with_capacity(steps.saturating_add(1));
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let inv = 1.0_f32 - t;
        let x = inv * inv * p0.x + 2.0_f32 * inv * t * p1.x + t * t * p2.x;
        let y = inv * inv * p0.y + 2.0_f32 * inv * t * p1.y + t * t * p2.y;
        pts.push(pos2(x, y));
    }
    painter.add(egui::Shape::line(pts, Stroke::new(stroke_w, color)));
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos2(x1, cy + 2.2_f32),
            pos2(x1 - 5.2_f32, cy - 1.5_f32),
            pos2(x1 - 3.8_f32, cy + 3.8_f32),
        ],
        color,
        Stroke::NONE,
    ));
}

fn relays_form_baton_chain(prev: &FlowRelay, next: &FlowRelay) -> bool {
    if prev.is_self_loop {
        !prev.from_actor.is_empty() && prev.from_actor == next.from_actor
    } else if let Some(peer) = prev.to.peer_id() {
        peer == next.from_actor
    } else {
        false
    }
}

fn is_openable_resource(reference: &str) -> bool {
    reference.starts_with("asset:")
        || reference.starts_with("object:")
        || reference.starts_with("delivery:")
        || reference.starts_with("outcome:")
}

fn target_compact_spec(view: &View, target: &RelayTarget, p: theme::Palette) -> (String, Color32) {
    match target {
        RelayTarget::Peer(pid) => (clip(view.model.label(pid), 14), view.color(pid)),
        RelayTarget::SelfLoop { turn, streak } => {
            let lbl = match (*turn > 0, *streak >= 2) {
                (true, true) => format!("↻ Self T{turn} ×{streak}"),
                (true, false) => format!("↻ Self T{turn}"),
                (false, true) => format!("↻ Self ×{streak}"),
                (false, false) => "↻ Self".to_owned(),
            };
            (lbl, p.amber)
        }
        RelayTarget::Team(_) => ("→ Team".to_owned(), p.blue),
        RelayTarget::User | RelayTarget::Operator(_) => ("→ You".to_owned(), p.accent),
        RelayTarget::Runtime => ("→ Runtime".to_owned(), p.muted),
    }
}

fn collect_flow_persona_counts_cached(
    state: &mut StreamMonitorState,
    view: &View,
) -> Arc<Vec<(String, String, usize)>> {
    let flow_gen = view.flow.generation;
    let model_gen = view.model.generation;
    if let Some(cache) = state.flow_counts_cache.as_ref() {
        if cache.flow_gen == flow_gen
            && cache.model_gen == model_gen
            && cache.scope_work.as_deref() == view.scope_work
        {
            return Arc::clone(&cache.items);
        }
    }
    let items: Vec<(String, String, usize)> = match view.scope_work {
        None => view
            .flow
            .relay_indices_by_persona
            .iter()
            .filter(|(pid, idxs)| !pid.is_empty() && !idxs.is_empty())
            .map(|(pid, idxs)| (pid.clone(), view.model.label(pid).to_owned(), idxs.len()))
            .collect(),
        Some(wid) => {
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for &idx in view.flow.work_relay_indices(wid) {
                if let Some(relay) = view.flow.relays.get(idx) {
                    if !relay.from_is_operator && !relay.from_actor.is_empty() {
                        *counts.entry(relay.from_actor.as_str()).or_insert(0) += 1;
                    }
                    if let Some(peer) = relay.to.peer_id() {
                        if !peer.is_empty() && peer != relay.from_actor {
                            *counts.entry(peer).or_insert(0) += 1;
                        }
                    }
                }
            }
            counts
                .into_iter()
                .map(|(pid, cnt)| (pid.to_owned(), view.model.label(pid).to_owned(), cnt))
                .collect()
        }
    };
    let shared = Arc::new(items);
    state.flow_counts_cache = Some(FlowCountsCache {
        flow_gen,
        model_gen,
        scope_work: view.scope_work.map(str::to_owned),
        items: Arc::clone(&shared),
    });
    shared
}

fn collect_filtered_flow_relay_indices_cached(
    state: &mut StreamMonitorState,
    view: &View<'_>,
) -> Arc<Vec<usize>> {
    let flow_gen = view.flow.generation;
    let persona_filter = state.persona_filter.as_deref();
    let kind_filter = state.flow_kind_filter;
    if let Some(cache) = state.flow_relays_cache.as_ref() {
        if cache.flow_gen == flow_gen
            && cache.scope_work.as_deref() == view.scope_work
            && cache.persona_filter.as_deref() == persona_filter
            && cache.kind_filter == kind_filter
        {
            return Arc::clone(&cache.indices);
        }
    }
    let all = view.flow.relays.as_slice();
    let matches_relay = |r: &FlowRelay| -> bool {
        let persona_ok = persona_filter.is_none_or(|pid| {
            r.from_actor == pid || r.to.peer_id() == Some(pid)
        });
        persona_ok && kind_filter.matches(r)
    };
    let indices: Vec<usize> = match (view.scope_work, persona_filter) {
        (Some(wid), _) => view
            .flow
            .work_relay_indices(wid)
            .iter()
            .copied()
            .filter(|&idx| all.get(idx).is_some_and(matches_relay))
            .collect(),
        (None, Some(pid)) => view
            .flow
            .persona_relay_indices(pid)
            .iter()
            .copied()
            .filter(|&idx| all.get(idx).is_some_and(|r| kind_filter.matches(r)))
            .collect(),
        (None, None) => all
            .iter()
            .enumerate()
            .filter_map(|(idx, r)| kind_filter.matches(r).then_some(idx))
            .collect(),
    };
    let shared = Arc::new(indices);
    state.flow_relays_cache = Some(FlowRelaysCache {
        flow_gen,
        scope_work: view.scope_work.map(str::to_owned),
        persona_filter: persona_filter.map(str::to_owned),
        kind_filter,
        indices: Arc::clone(&shared),
    });
    shared
}

#[allow(clippy::too_many_arguments)]
fn show_mode_flow_and_outputs(
    ui: &mut Ui,
    in_central_panel: bool,
    view: &View,
    state: &mut StreamMonitorState,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let scoped_total = scoped_flow_count(view);
    let flow_persona_items = collect_flow_persona_counts_cached(state, view);
    let compact_flow_bar = ui.available_width() < 780.0_f32;

    // Filter bar (strictly 20px fixed horizontal strip — zero vertical inflation)
    let mut next_kind: Option<FlowKindFilter> = None;
    let mut next_persona: Option<Option<String>> = None;
    let mut load_older = false;
    egui::ScrollArea::horizontal()
        .id_salt("stage-flow-filter-bar")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(20.0_f32);
                ui.set_max_height(20.0_f32);
                ui.spacing_mut().item_spacing.x = if compact_flow_bar { 4.0_f32 } else { 5.0_f32 };

                for kind in FlowKindFilter::ALL {
                    let active = state.flow_kind_filter == kind;
                    let tone = match kind {
                        FlowKindFilter::All => p.blue,
                        FlowKindFilter::Commands => TEAL,
                        FlowKindFilter::Passing => p.blue,
                        FlowKindFilter::Responses => p.accent,
                        FlowKindFilter::Reviews => theme::GREEN,
                        FlowKindFilter::Agreements => INDIGO_AGREEMENT,
                    };
                    let lbl = if compact_flow_bar {
                        kind.short_label()
                    } else {
                        kind.label()
                    };
                    if theater_pill_btn(ui, lbl, active, tone, p, dark)
                        .on_hover_text(kind.label())
                        .clicked()
                    {
                        next_kind = Some(kind);
                    }
                }

                if !flow_persona_items.is_empty() {
                    let (sep_r, _) =
                        ui.allocate_exact_size(vec2(1.0_f32, 12.0_f32), Sense::hover());
                    ui.painter().line_segment(
                        [
                            pos2(sep_r.center().x, sep_r.top()),
                            pos2(sep_r.center().x, sep_r.bottom()),
                        ],
                        Stroke::new(1.0_f32, p.hairline),
                    );
                    if let Some(pick) = paint_persona_filter_chips(
                        ui,
                        view,
                        state.persona_filter.as_deref(),
                        scoped_total,
                        flow_persona_items.as_slice(),
                        compact_flow_bar,
                        p,
                        dark,
                    ) {
                        next_persona = Some(pick);
                    }
                }

                if view.flow.has_older {
                    let (sep_r, _) =
                        ui.allocate_exact_size(vec2(1.0_f32, 12.0_f32), Sense::hover());
                    ui.painter().line_segment(
                        [
                            pos2(sep_r.center().x, sep_r.top()),
                            pos2(sep_r.center().x, sep_r.bottom()),
                        ],
                        Stroke::new(1.0_f32, p.hairline),
                    );
                    if theater_pill_btn(ui, "Load older", false, p.muted, p, dark)
                        .on_hover_text("Load older commands, responses, and handoffs")
                        .clicked()
                    {
                        load_older = true;
                    }
                }
            });
        });

    if let Some(k) = next_kind {
        state.flow_kind_filter = k;
        state.last_scrolled_flow_id = None;
    }
    if let Some(pf) = next_persona {
        state.persona_filter = pf;
        state.last_scrolled_flow_id = None;
    }
    if load_older {
        actions.push(Action::LoadOlderFlow);
    }

    ui.add_space(4.0_f32);

    if scoped_total == 0 {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(
                    "No command runs, turn responses, or inter-persona handoffs recorded in this scope yet.",
                )
                .size(12.0_f32)
                .color(p.muted),
            );
            if view.flow.has_older
                && theater_pill_btn(ui, "Load older", true, p.blue, p, dark).clicked()
            {
                actions.push(Action::LoadOlderFlow);
            }
        });
        return;
    }

    let filtered_indices = collect_filtered_flow_relay_indices_cached(state, view);
    let all_relays = view.flow.relays.as_slice();
    let filtered: Vec<&FlowRelay> = filtered_indices
        .iter()
        .filter_map(|&idx| all_relays.get(idx))
        .collect();
    if filtered.is_empty() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("No flow relays match the current filter.")
                    .size(12.0_f32)
                    .color(p.muted),
            );
            if theater_pill_btn(ui, "Reset filters", true, p.blue, p, dark).clicked() {
                state.flow_kind_filter = FlowKindFilter::All;
                state.persona_filter = None;
            }
        });
        return;
    }

    let total = filtered.len();
    let newest_first = state.flow_newest_first;
    let active_flow_id = if state.flow_follow_live {
        filtered.last().map(|r| r.id)
    } else {
        state
            .selected_flow_id
            .filter(|&id| filtered.iter().any(|r| r.id == id))
            .or_else(|| filtered.last().map(|r| r.id))
    };
    if state.selected_flow_id.is_none() || state.flow_follow_live {
        state.selected_flow_id = active_flow_id;
    }

    if !in_central_panel {
        show_flow_docked_ribbon(
            ui,
            view,
            state,
            &filtered,
            active_flow_id,
            newest_first,
            focus,
            p,
            dark,
        );
        return;
    }

    // Posture B: Expanded In-Place Full-Stage Visual Signal-Flow Relay Diagram + Full Terminal Output Inspector
    let total_avail_h = ui.available_height().max(380.0_f32);
    let avail_w = ui.available_width().max(260.0_f32);
    let diagram_h = (total_avail_h * 0.44_f32)
        .clamp(205.0_f32, 320.0_f32)
        .min((total_avail_h - 210.0_f32).max(176.0_f32));

    show_flow_expanded_diagram(
        ui,
        view,
        state,
        &filtered,
        active_flow_id,
        newest_first,
        avail_w,
        diagram_h,
        focus,
        p,
        dark,
    );

    // Hairline divider between Top Diagram Canvas and Bottom Inspector
    let (div_r, _) = ui.allocate_exact_size(vec2(avail_w, 6.0_f32), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(div_r.left(), div_r.center().y),
            pos2(div_r.right(), div_r.center().y),
        ],
        Stroke::new(1.0_f32, p.border),
    );

    let effective_id = state
        .selected_flow_id
        .or(active_flow_id)
        .filter(|&id| filtered.iter().any(|r| r.id == id))
        .or_else(|| filtered.last().map(|r| r.id));

    let Some(chrono_pos) = effective_id.and_then(|id| filtered.iter().position(|r| r.id == id))
    else {
        return;
    };

    let inspector_h = (ui.available_height()).max(200.0_f32);
    show_flow_expanded_inspector(
        ui,
        view,
        state,
        &filtered,
        chrono_pos,
        total,
        avail_w,
        inspector_h,
        focus,
        actions,
        p,
        dark,
    );
}

#[allow(clippy::too_many_arguments)]
fn show_flow_docked_ribbon(
    ui: &mut Ui,
    view: &View,
    state: &mut StreamMonitorState,
    filtered: &[&FlowRelay],
    active_flow_id: Option<u64>,
    newest_first: bool,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    let total = filtered.len();
    let avail_h = ui.available_height().max(1.0_f32);
    let rail_h = 15.0_f32;
    let rail_gap = 3.0_f32;
    let card_h = (avail_h - rail_h - rail_gap - 4.0_f32)
        .max(72.0_f32)
        .min((avail_h - rail_h - rail_gap).max(1.0_f32));
    let slot_h = (rail_h + rail_gap + card_h).min(avail_h);
    let card_w = 290.0_f32;
    let gap = 18.0_f32;
    let stride = card_w + gap;
    let total_w = (total as f32) * card_w + (total.saturating_sub(1) as f32) * gap;

    let display_index_of = |chrono_idx: usize| -> usize {
        if newest_first {
            total.saturating_sub(1).saturating_sub(chrono_idx)
        } else {
            chrono_idx
        }
    };
    let chrono_index_of = |disp_idx: usize| -> usize {
        if newest_first {
            total.saturating_sub(1).saturating_sub(disp_idx)
        } else {
            disp_idx
        }
    };

    let mut picked: Option<(u64, String, bool, bool)> = None;

    egui::ScrollArea::horizontal()
        .id_salt((
            "stage-flow-docked-ribbon",
            state.persona_filter.as_deref(),
            state.flow_kind_filter as u8,
            newest_first,
        ))
        .max_height(avail_h)
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let (content_rect, _) =
                ui.allocate_exact_size(vec2(total_w.max(1.0_f32), slot_h), Sense::hover());

            // One-shot auto-scroll on selection or posture change (strict 0.0 Hz idle)
            if state.last_scrolled_flow_id != active_flow_id || state.last_flow_expanded {
                state.last_scrolled_flow_id = active_flow_id;
                state.last_flow_expanded = false;
                if let Some(sel_disp) = active_flow_id
                    .and_then(|id| filtered.iter().position(|r| r.id == id))
                    .map(display_index_of)
                {
                    let sel_x = content_rect.left() + (sel_disp as f32) * stride;
                    let sel_rect = Rect::from_min_size(
                        pos2(sel_x, content_rect.top()),
                        vec2(card_w, slot_h),
                    );
                    let align = if state.flow_follow_live {
                        Some(if newest_first { Align::Min } else { Align::Max })
                    } else {
                        None
                    };
                    ui.scroll_to_rect(sel_rect.expand2(vec2(16.0_f32, 0.0_f32)), align);
                }
            }

            let vis_start = ((viewport.min.x / stride).floor().max(0.0_f32) as usize)
                .saturating_sub(1)
                .min(total);
            let vis_end = (((viewport.max.x / stride).ceil().max(0.0_f32) as usize)
                .saturating_add(2))
            .max(vis_start)
            .min(total);

            for disp_idx in vis_start..vis_end {
                let chrono_idx = chrono_index_of(disp_idx);
                let relay = filtered[chrono_idx];
                let step_no = chrono_idx.saturating_add(1);
                let is_selected = active_flow_id == Some(relay.id);
                let from_hue = actor_tone(view, &relay.from_actor, relay.from_is_operator, p);
                let slot_x = content_rect.left() + (disp_idx as f32) * stride;

                // Top 15px sequence connector rail painted directly on ScrollArea painter so arrows span the 18px gap
                let rail_rect = Rect::from_min_size(
                    pos2(slot_x, content_rect.top()),
                    vec2(card_w, rail_h),
                );
                {
                    let painter = ui.painter();
                    let cy = rail_rect.center().y;
                    let dot_c = pos2(rail_rect.left() + 5.0_f32, cy);
                    let dot_col = if is_selected {
                        p.ink(from_hue)
                    } else {
                        p.ink(from_hue).gamma_multiply(0.78_f32)
                    };
                    if is_selected {
                        painter.circle_filled(dot_c, 4.4_f32, dot_col.gamma_multiply(0.24_f32));
                    }
                    painter.circle_filled(dot_c, if is_selected { 2.8_f32 } else { 2.2_f32 }, dot_col);
                    let label_txt = if relay.created > 0 {
                        format!("#{step_no} · {}", clock(relay.created))
                    } else {
                        format!("#{step_no}")
                    };
                    let lbl_col = if is_selected { p.text } else { p.muted };
                    let g = painter.layout_no_wrap(label_txt, FontId::monospace(9.0_f32), lbl_col);
                    let gsz = g.size();
                    let txt_x = dot_c.x + 6.5_f32;
                    painter.galley(pos2(txt_x, cy - gsz.y * 0.5_f32), g, lbl_col);

                    if disp_idx.saturating_add(1) < total {
                        let next_relay = filtered[chrono_index_of(disp_idx.saturating_add(1))];
                        let chained = if newest_first {
                            relays_form_baton_chain(next_relay, relay)
                        } else {
                            relays_form_baton_chain(relay, next_relay)
                        };
                        let x0 = txt_x + gsz.x + 7.0_f32;
                        let x1 = rail_rect.right() + gap - 1.5_f32;
                        let (conn_col, sw) = if chained {
                            (p.ink(from_hue), 1.6_f32)
                        } else {
                            (p.hairline, 0.95_f32)
                        };
                        paint_vector_arrow(painter, x0, x1, cy, conn_col, sw, 5.2_f32, 2.8_f32);
                    }
                }

                // Visual Relay Card (`290 × card_h`)
                let card_rect = Rect::from_min_size(
                    pos2(slot_x, content_rect.top() + rail_h + rail_gap),
                    vec2(card_w, card_h),
                );
                let mut card_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("flow-docked-card", relay.id))
                        .max_rect(card_rect)
                        .layout(egui::Layout::top_down(Align::Min)),
                );
                let (clicked, inspect_expand) = paint_docked_flow_relay_card(
                    &mut card_ui,
                    view,
                    relay,
                    is_selected,
                    card_w,
                    card_h,
                    p,
                    dark,
                );
                if inspect_expand {
                    picked = Some((relay.id, relay.from_actor.clone(), relay.from_is_operator, true));
                } else if clicked {
                    picked = Some((relay.id, relay.from_actor.clone(), relay.from_is_operator, false));
                }
            }
        });

    if let Some((rid, actor, is_op, expand)) = picked {
        state.selected_flow_id = Some(rid);
        state.flow_follow_live = false;
        if !is_op && !actor.is_empty() && view.model.persona(&actor).is_some() {
            *focus = Focus::Persona(actor);
        }
        if expand {
            state.set_size(DockSize::Expanded);
            state.last_scrolled_flow_id = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_docked_flow_relay_card(
    ui: &mut Ui,
    view: &View,
    relay: &FlowRelay,
    selected: bool,
    card_w: f32,
    card_h: f32,
    p: theme::Palette,
    dark: bool,
) -> (bool, bool) {
    let from_hue = actor_tone(view, &relay.from_actor, relay.from_is_operator, p);
    let is_live_cmd = relay.command.as_ref().is_some_and(|c| c.is_live);
    let card_tone = if relay.problem {
        CORAL
    } else if is_live_cmd {
        TEAL
    } else if selected {
        p.blue
    } else {
        from_hue
    };
    let fill = if selected {
        p.panel
            .lerp_to_gamma(card_tone, if dark { 0.13_f32 } else { 0.07_f32 })
    } else if relay.problem {
        p.panel
            .lerp_to_gamma(CORAL, if dark { 0.06_f32 } else { 0.035_f32 })
    } else if is_live_cmd {
        p.panel
            .lerp_to_gamma(TEAL, if dark { 0.06_f32 } else { 0.035_f32 })
    } else {
        p.panel
    };
    let border_col = if selected {
        p.ink_on(card_tone, fill)
    } else if relay.problem {
        p.border_for(CORAL)
    } else if is_live_cmd {
        p.border_for(TEAL)
    } else {
        p.border
    };
    let stroke_w = if selected { 1.35_f32 } else { 0.85_f32 };
    let margin = Margin::symmetric(9, 6);
    let inner_w = (card_w - f32::from(margin.left + margin.right) - stroke_w * 2.0_f32).max(120.0_f32);
    let inner_h = (card_h - f32::from(margin.top + margin.bottom) - stroke_w * 2.0_f32).max(40.0_f32);
    let hdr_h = 22.0_f32;
    let foot_h = 16.0_f32;
    let gap_y = 4.0_f32;
    let show_footer = inner_h >= hdr_h + foot_h + gap_y * 2.0_f32 + 24.0_f32;
    let well_h = (inner_h - hdr_h - gap_y - if show_footer { foot_h + gap_y } else { 0.0_f32 })
        .max(18.0_f32);

    let card_hit_rect = Rect::from_min_size(ui.cursor().min, vec2(card_w, card_h));
    let card_resp = ui
        .interact(
            card_hit_rect,
            ui.id().with(("flow-docked-card-click", relay.id)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);

    let mut inspect_clicked = false;
    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(stroke_w, border_col))
        .corner_radius(CornerRadius::same(9))
        .shadow(p.shadow())
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(inner_h);
            ui.set_max_height(inner_h);
            ui.spacing_mut().item_spacing.y = gap_y;

            // Header (22px): [16px From] From ──▶ [16px To] To (or ↻ Self) | Semantic Badge
            egui::Sides::new()
                .height(hdr_h)
                .spacing(4.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0_f32;
                        let (fr, _) =
                            ui.allocate_exact_size(vec2(16.0_f32, 16.0_f32), Sense::hover());
                        paint_actor_avatar(
                            ui,
                            view,
                            fr,
                            &relay.from_actor,
                            relay.from_is_operator,
                            p,
                            dark,
                        );
                        let from_name = clip(
                            &actor_display_name(view, &relay.from_actor, relay.from_is_operator),
                            11,
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(from_name)
                                    .size(11.0_f32)
                                    .strong()
                                    .color(p.text),
                            )
                            .extend()
                            .selectable(false),
                        );

                        // Painted vector arrow / curved self-loop arc
                        let (ar, _) =
                            ui.allocate_exact_size(vec2(18.0_f32, 14.0_f32), Sense::hover());
                        if relay.is_self_loop {
                            paint_self_loop_arc(
                                ui.painter(),
                                ar.left() + 1.0_f32,
                                ar.right() - 1.0_f32,
                                ar.center().y,
                                p.ink(p.amber),
                                1.35_f32,
                            );
                        } else {
                            paint_vector_arrow(
                                ui.painter(),
                                ar.left() + 1.0_f32,
                                ar.right() - 1.0_f32,
                                ar.center().y,
                                p.ink(from_hue).gamma_multiply(0.85_f32),
                                1.25_f32,
                                4.5_f32,
                                2.5_f32,
                            );
                        }

                        match &relay.to {
                            RelayTarget::Peer(pid) => {
                                let (tr, _) = ui.allocate_exact_size(
                                    vec2(16.0_f32, 16.0_f32),
                                    Sense::hover(),
                                );
                                paint_actor_avatar(ui, view, tr, pid, false, p, dark);
                                let to_hue = view.color(pid);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(clip(view.model.label(pid), 11))
                                            .size(11.0_f32)
                                            .strong()
                                            .color(p.ink_on(to_hue, fill)),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            }
                            other => {
                                let (lbl, tone) = target_compact_spec(view, other, p);
                                paint_micro_tag(ui, &lbl, tone, 8.8_f32, p, dark);
                            }
                        }
                    },
                    |ui| {
                        let (badge_txt, badge_tone) = relay_badge_spec(relay, p);
                        paint_micro_tag(ui, &badge_txt, badge_tone, 8.6_f32, p, dark);
                    },
                );

            // Payload Well (flex, recessed, clipped strictly to exact height)
            paint_flow_payload_well(ui, relay, inner_w, well_h, false, p, dark);

            // Footer (16px): bytes / elapsed / file | Inspect ↗
            if show_footer {
                egui::Sides::new()
                    .height(foot_h)
                    .spacing(4.0_f32)
                    .shrink_left()
                    .show(
                        ui,
                        |ui| {
                            let meta = flow_card_footer_meta(view, relay);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(meta)
                                        .monospace()
                                        .size(9.0_f32)
                                        .color(p.muted),
                                )
                                .truncate()
                                .selectable(false),
                            );
                        },
                        |ui| {
                            let btn = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Inspect ↗")
                                            .monospace()
                                            .size(9.0_f32)
                                            .color(if selected {
                                                p.ink_on(p.blue, fill)
                                            } else {
                                                p.muted
                                            }),
                                    )
                                    .small()
                                    .frame(false),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text("Expand in-place Signal-Flow Diagram & Full Output Inspector");
                            if btn.clicked() {
                                inspect_clicked = true;
                            }
                        },
                    );
            }
        })
        .response;

    design::specimen_card_chrome(
        ui.painter(),
        frame_resp.rect,
        9.0_f32,
        (selected || is_live_cmd || relay.problem).then_some(card_tone),
        p,
        dark,
    );

    let expand = inspect_clicked || card_resp.double_clicked();
    let clicked = card_resp.clicked() && !inspect_clicked;
    (clicked, expand)
}

fn paint_micro_tag(
    ui: &mut Ui,
    label: &str,
    tone: Color32,
    font_size: f32,
    p: theme::Palette,
    dark: bool,
) {
    let fill = widgets::dual_wash(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let g = WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(font_size)
            .strong()
            .color(ink),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = g.size();
    let (r, _) = ui.allocate_exact_size(vec2(sz.x.ceil() + 8.0_f32, 15.0_f32), Sense::hover());
    if ui.is_rect_visible(r) {
        ui.painter().rect(
            r,
            CornerRadius::same(5),
            fill,
            Stroke::new(0.7_f32, widgets::dual_border(p, dark, tone)),
            StrokeKind::Inside,
        );
        ui.painter().galley(
            pos2(r.center().x - sz.x * 0.5_f32, r.center().y - sz.y * 0.5_f32),
            g,
            ink,
        );
    }
}

fn flow_card_footer_meta(view: &View, relay: &FlowRelay) -> String {
    if let Some(cmd) = &relay.command {
        let mut parts = Vec::new();
        let total_b = cmd.stdout_bytes.saturating_add(cmd.stderr_bytes);
        if total_b > 0 {
            parts.push(format_bytes(total_b));
        }
        if let Some(ms) = cmd.elapsed_ms {
            parts.push(format_duration_ms(ms));
        }
        if !cmd.outputs.is_empty() {
            parts.push(format!(
                "{} {}",
                cmd.outputs.len(),
                if cmd.outputs.len() == 1 { "file" } else { "files" }
            ));
        }
        if !parts.is_empty() {
            return parts.join(" · ");
        }
        if !cmd.directory_mode.is_empty() {
            return cmd.directory_mode.clone();
        }
    }
    let mut parts = Vec::new();
    if let Some(v) = relay.verdict.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(clip(v, 22));
    }
    if let Some(first_file) = relay.file_paths.first() {
        let leaf = short_target_leaf(first_file);
        if relay.file_paths.len() > 1 {
            parts.push(format!("{leaf} +{}", relay.file_paths.len().saturating_sub(1)));
        } else {
            parts.push(leaf.to_owned());
        }
    }
    if parts.is_empty() && !relay.work_id.is_empty() {
        parts.push(clip(view.model.work_title(&relay.work_id), 24));
    }
    if parts.is_empty() {
        relay.kind_badge.clone()
    } else {
        parts.join(" · ")
    }
}

/// Paint the recessed, strictly height-bounded payload well inside either a Docked
/// Relay Card or an Expanded Tri-Stage Signal-Flow Card.
fn paint_flow_payload_well(
    ui: &mut Ui,
    relay: &FlowRelay,
    well_w: f32,
    well_h: f32,
    expanded_card: bool,
    p: theme::Palette,
    dark: bool,
) {
    let well_fill = if dark { p.plinth } else { p.field };
    let (rect, _) = ui.allocate_exact_size(vec2(well_w, well_h), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(
        rect,
        CornerRadius::same(6),
        well_fill,
        Stroke::new(0.75_f32, p.hairline),
        StrokeKind::Inside,
    );

    if relay.kind == FlowRelayKind::Command {
        if let Some(cmd) = &relay.command {
            let stripe_tone = if cmd.is_live {
                if cmd.live_state == "pending" {
                    p.amber
                } else {
                    TEAL
                }
            } else if cmd.success && !cmd.problem {
                theme::GREEN
            } else {
                CORAL
            };
            painter.rect_filled(
                Rect::from_min_max(
                    pos2(rect.left() + 1.5_f32, rect.top() + 3.0_f32),
                    pos2(rect.left() + 4.0_f32, rect.bottom() - 3.0_f32),
                ),
                CornerRadius::same(2),
                p.ink(stripe_tone),
            );

            let pad_l = rect.left() + 9.0_f32;
            let pad_r = rect.right() - 7.0_f32;
            let text_w = (pad_r - pad_l).max(40.0_f32);
            let mut y = rect.top() + 5.0_f32;

            // Optional right-side `[✓ 0 · 184ms]` badge inside Expanded Card payload capsule
            let cmd_max_w = if expanded_card {
                let (st_txt, st_tone) = command_status_pill_spec(cmd, p);
                let pill_txt = match cmd.elapsed_ms {
                    Some(ms) => format!("{st_txt} · {}", format_duration_ms(ms)),
                    None => st_txt,
                };
                let pill_fill = widgets::dual_wash(p, dark, st_tone);
                let pill_ink = p.ink_on(st_tone, pill_fill);
                let pg = WidgetText::from(
                    RichText::new(&pill_txt)
                        .monospace()
                        .size(8.8_f32)
                        .strong()
                        .color(pill_ink),
                )
                .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
                let psz = pg.size();
                let pw = psz.x + 8.0_f32;
                let pr = Rect::from_min_size(pos2(pad_r - pw, y - 0.5_f32), vec2(pw, 14.0_f32));
                painter.rect(
                    pr,
                    CornerRadius::same(4),
                    pill_fill,
                    Stroke::new(0.7_f32, widgets::dual_border(p, dark, st_tone)),
                    StrokeKind::Inside,
                );
                painter.galley(
                    pos2(pr.center().x - psz.x * 0.5_f32, pr.center().y - psz.y * 0.5_f32),
                    pg,
                    pill_ink,
                );
                (pr.left() - pad_l - 6.0_f32).max(40.0_f32)
            } else {
                text_w
            };

            // Line 1: `$ <command_line>`
            let cmd_g = WidgetText::from(
                RichText::new(format!("$ {}", cmd.command_line))
                    .monospace()
                    .size(10.0_f32)
                    .strong()
                    .color(p.text),
            )
            .into_galley(ui, Some(TextWrapMode::Truncate), cmd_max_w, TextStyle::Small);
            let cmd_h = cmd_g.size().y;
            painter.galley(pos2(pad_l, y), cmd_g, p.text);
            y += cmd_h + 3.0_f32;

            // Reserve bottom 16px if `cmd.next_turn.is_some()` and well is tall enough
            let show_next_turn = cmd.next_turn.is_some() && well_h >= 54.0_f32;
            let body_bottom = if show_next_turn {
                rect.bottom() - 18.0_f32
            } else {
                rect.bottom() - 4.0_f32
            };

            // 2–3 lines of real stderr (coral) or stdout (muted)
            let use_stderr =
                (cmd.problem || !cmd.stderr_preview.trim().is_empty()) && !cmd.stderr_preview.trim().is_empty();
            let raw_stream = if use_stderr {
                cmd.stderr_preview.trim()
            } else {
                cmd.stdout_preview.trim()
            };
            let line_col = if use_stderr {
                p.ink_on(CORAL, well_fill)
            } else {
                p.muted
            };
            if !raw_stream.is_empty() {
                if looks_like_pretty_json(raw_stream) {
                    let preview = meaningful_output_preview(raw_stream, 180);
                    if !preview.is_empty() && y + 11.0_f32 <= body_bottom {
                        let pg = WidgetText::from(
                            RichText::new(&preview)
                                .monospace()
                                .size(9.4_f32)
                                .color(line_col),
                        )
                        .into_galley(ui, Some(TextWrapMode::Wrap), text_w, TextStyle::Small);
                        let avail_body_h = (body_bottom - y).max(0.0_f32);
                        let clip_h = whole_lines_height(&pg, avail_body_h);
                        if clip_h > 0.0_f32 {
                            let clip_r = Rect::from_min_max(
                                pos2(pad_l, y),
                                pos2(pad_r, (y + clip_h).min(body_bottom)),
                            );
                            ui.painter()
                                .with_clip_rect(clip_r.intersect(rect))
                                .galley(pos2(pad_l, y), pg, line_col);
                        }
                    }
                } else {
                    let mut shown = 0usize;
                    let max_lines = 3usize;
                    for line in raw_stream
                        .lines()
                        .map(str::trim)
                        .filter(|l| !is_boilerplate_line(l))
                    {
                        if shown >= max_lines || y + 11.0_f32 > body_bottom {
                            break;
                        }
                        let lg = WidgetText::from(
                            RichText::new(line)
                                .monospace()
                                .size(9.4_f32)
                                .color(line_col),
                        )
                        .into_galley(ui, Some(TextWrapMode::Truncate), text_w, TextStyle::Small);
                        let lh = lg.size().y;
                        if y + lh > body_bottom + 0.5_f32 {
                            break;
                        }
                        painter.galley(pos2(pad_l, y), lg, line_col);
                        y += lh + 1.5_f32;
                        shown = shown.saturating_add(1);
                    }
                    if shown == 0 && y + 11.0_f32 <= body_bottom {
                        let preview = meaningful_output_preview(raw_stream, 120);
                        if !preview.is_empty() {
                            let lg = WidgetText::from(
                                RichText::new(&preview)
                                    .monospace()
                                    .size(9.4_f32)
                                    .color(line_col),
                            )
                            .into_galley(ui, Some(TextWrapMode::Truncate), text_w, TextStyle::Small);
                            painter.galley(pos2(pad_l, y), lg, line_col);
                        }
                    }
                }
            } else if y + 11.0_f32 <= body_bottom {
                let (fallback_txt, fallback_col) = command_output_preview_line(cmd, well_fill, p);
                let fg = WidgetText::from(
                    RichText::new(&fallback_txt)
                        .monospace()
                        .size(9.4_f32)
                        .color(fallback_col),
                )
                .into_galley(ui, Some(TextWrapMode::Truncate), text_w, TextStyle::Small);
                painter.galley(pos2(pad_l, y), fg, fallback_col);
            }

            // Crisp amber 1-line `↻ Next turn: <work_reason>` footer
            if show_next_turn {
                if let Some(nt) = &cmd.next_turn {
                    let foot_r = Rect::from_min_max(
                        pos2(rect.left() + 5.0_f32, rect.bottom() - 17.0_f32),
                        pos2(rect.right() - 4.0_f32, rect.bottom() - 2.0_f32),
                    );
                    let nt_fill = widgets::dual_wash(p, dark, p.amber);
                    let nt_ink = p.ink_on(p.amber, nt_fill);
                    painter.rect_filled(foot_r, CornerRadius::same(4), nt_fill);
                    let reason = if !nt.work_reason.trim().is_empty() {
                        nt.work_reason.trim()
                    } else if !nt.continuation_detail.trim().is_empty() {
                        nt.continuation_detail.trim()
                    } else {
                        humanize_work_status(&nt.work_status)
                    };
                    let nt_txt = format!("↻ Next turn: {}", clip(&strip_inline_markdown(reason), 90));
                    let ng = WidgetText::from(
                        RichText::new(&nt_txt)
                            .monospace()
                            .size(8.9_f32)
                            .strong()
                            .color(nt_ink),
                    )
                    .into_galley(
                        ui,
                        Some(TextWrapMode::Truncate),
                        (foot_r.width() - 8.0_f32).max(32.0_f32),
                        TextStyle::Small,
                    );
                    let nsz = ng.size();
                    painter.galley(
                        pos2(foot_r.left() + 4.0_f32, foot_r.center().y - nsz.y * 0.5_f32),
                        ng,
                        nt_ink,
                    );
                }
            }
            return;
        }
    }

    let pad_l = rect.left() + 8.0_f32;
    let pad_r = rect.right() - 7.0_f32;
    let text_w = (pad_r - pad_l).max(40.0_f32);
    let mut y = rect.top() + 5.0_f32;

    if relay.kind == FlowRelayKind::FileHandoff {
        let primary_path = relay
            .file_paths
            .first()
            .map(String::as_str)
            .unwrap_or(relay.headline.as_str());
        let (fmt_tag, fmt_col) = widgets::format_pill(primary_path);
        let tag_fill = widgets::dual_wash(p, dark, fmt_col);
        let tag_ink = p.ink_on(fmt_col, tag_fill);
        let tg = WidgetText::from(
            RichText::new(fmt_tag)
                .monospace()
                .size(8.6_f32)
                .strong()
                .color(tag_ink),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let tsz = tg.size();
        let tw = tsz.x + 8.0_f32;
        let tr = Rect::from_min_size(pos2(pad_l, y), vec2(tw, 14.0_f32));
        painter.rect(
            tr,
            CornerRadius::same(4),
            tag_fill,
            Stroke::new(0.7_f32, widgets::dual_border(p, dark, fmt_col)),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(tr.center().x - tsz.x * 0.5_f32, tr.center().y - tsz.y * 0.5_f32),
            tg,
            tag_ink,
        );

        let name_x = tr.right() + 5.0_f32;
        let action_txt = relay.kind_badge.trim();
        let ag = WidgetText::from(
            RichText::new(action_txt)
                .monospace()
                .size(8.8_f32)
                .color(p.ink_on(p.amber, well_fill)),
        )
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let asz = ag.size();
        let act_x = (pad_r - asz.x).max(name_x + 24.0_f32);
        painter.galley(
            pos2(act_x, tr.center().y - asz.y * 0.5_f32),
            ag,
            p.ink_on(p.amber, well_fill),
        );

        let leaf = short_target_leaf(primary_path);
        let ng = WidgetText::from(
            RichText::new(leaf)
                .size(10.5_f32)
                .strong()
                .color(p.text),
        )
        .into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (act_x - name_x - 5.0_f32).max(24.0_f32),
            TextStyle::Small,
        );
        painter.galley(
            pos2(name_x, tr.center().y - ng.size().y * 0.5_f32),
            ng,
            p.text,
        );
        y += 18.0_f32;

        let sub_raw = if !relay.body_preview.trim().is_empty() {
            relay.body_preview.trim()
        } else {
            relay.headline.trim()
        };
        let sub = strip_inline_markdown(sub_raw);
        if !sub.is_empty() && y + 11.0_f32 <= rect.bottom() - 4.0_f32 {
            let sg = WidgetText::from(RichText::new(&sub).size(10.0_f32).color(p.muted))
                .into_galley(ui, Some(TextWrapMode::Wrap), text_w, TextStyle::Small);
            let avail_sub_h = (rect.bottom() - 4.0_f32 - y).max(0.0_f32);
            let clip_h = whole_lines_height(&sg, avail_sub_h);
            let sub_clip = Rect::from_min_max(
                pos2(pad_l, y),
                pos2(pad_r, (y + clip_h).min(rect.bottom() - 4.0_f32)),
            );
            ui.painter()
                .with_clip_rect(sub_clip.intersect(rect))
                .galley(pos2(pad_l, y), sg, p.muted);
        }
        return;
    }

    // Message / Handoff / Delivery / Review
    let body_raw = if !relay.body_preview.trim().is_empty() {
        relay.body_preview.trim()
    } else {
        relay.headline.trim()
    };
    let body = strip_inline_markdown(body_raw);
    let has_files = !relay.file_paths.is_empty() && well_h >= 52.0_f32;
    let body_clip = Rect::from_min_max(
        pos2(pad_l, y),
        pos2(
            pad_r,
            if has_files {
                (rect.bottom() - 18.0_f32).max(y + 12.0_f32)
            } else {
                (rect.bottom() - 4.0_f32).max(y + 12.0_f32)
            },
        ),
    );
    if !body.is_empty() {
        let bg = WidgetText::from(
            RichText::new(&body)
                .size(if expanded_card { 11.0_f32 } else { 10.6_f32 })
                .color(p.text),
        )
        .into_galley(ui, Some(TextWrapMode::Wrap), text_w, TextStyle::Body);
        let clip_h = whole_lines_height(&bg, body_clip.height());
        let snapped_clip = Rect::from_min_max(
            body_clip.min,
            pos2(body_clip.max.x, (body_clip.min.y + clip_h).min(body_clip.max.y)),
        );
        ui.painter()
            .with_clip_rect(snapped_clip.intersect(rect))
            .galley(pos2(pad_l, y), bg, p.text);
    }

    if has_files {
        let file_leaf = short_target_leaf(&relay.file_paths[0]);
        let chip_txt = if relay.file_paths.len() > 1 {
            format!("{} +{}", clip(file_leaf, 24), relay.file_paths.len().saturating_sub(1))
        } else {
            clip(file_leaf, 30)
        };
        let chip_fill = widgets::dual_wash(p, dark, p.blue);
        let chip_ink = p.ink_on(p.blue, chip_fill);
        let cg = WidgetText::from(
            RichText::new(&chip_txt)
                .monospace()
                .size(8.8_f32)
                .color(chip_ink),
        )
        .into_galley(ui, Some(TextWrapMode::Truncate), text_w - 8.0_f32, TextStyle::Small);
        let csz = cg.size();
        let cr = Rect::from_min_size(
            pos2(pad_l, rect.bottom() - 16.0_f32),
            vec2((csz.x + 8.0_f32).min(text_w), 13.5_f32),
        );
        painter.rect(
            cr,
            CornerRadius::same(4),
            chip_fill,
            Stroke::new(0.65_f32, widgets::dual_border(p, dark, p.blue)),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(cr.left() + 4.0_f32, cr.center().y - csz.y * 0.5_f32),
            cg,
            chip_ink,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn show_flow_expanded_diagram(
    ui: &mut Ui,
    view: &View,
    state: &mut StreamMonitorState,
    filtered: &[&FlowRelay],
    active_flow_id: Option<u64>,
    newest_first: bool,
    avail_w: f32,
    diagram_h: f32,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    let total = filtered.len();
    let card_w = 348.0_f32;
    let card_h = 162.0_f32;
    let gap = 22.0_f32;
    let stride = card_w + gap;
    let total_w = (total as f32) * card_w + (total.saturating_sub(1) as f32) * gap;

    let display_index_of = |chrono_idx: usize| -> usize {
        if newest_first {
            total.saturating_sub(1).saturating_sub(chrono_idx)
        } else {
            chrono_idx
        }
    };
    let chrono_index_of = |disp_idx: usize| -> usize {
        if newest_first {
            total.saturating_sub(1).saturating_sub(disp_idx)
        } else {
            disp_idx
        }
    };

    let mut picked: Option<(u64, String, bool)> = None;
    let canvas_bg = if dark { p.plinth } else { p.canvas };
    let pad = Margin::symmetric(10, 6);
    let inner_w = (avail_w - f32::from(pad.left + pad.right) - 2.0_f32).max(200.0_f32);
    let inner_h = (diagram_h - f32::from(pad.top + pad.bottom) - 2.0_f32).max(168.0_f32);

    ui.allocate_ui_with_layout(
        vec2(avail_w, diagram_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(avail_w);
            ui.set_min_height(diagram_h);
            ui.set_max_height(diagram_h);

            let frame_r = egui::Frame::new()
                .fill(canvas_bg)
                .stroke(Stroke::new(0.9_f32, p.border))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(pad)
                .show(ui, |ui| {
                    let canvas_rect =
                        Rect::from_min_size(ui.cursor().min, vec2(inner_w, inner_h));
                    design::paint_cached_dot_grid(
                        &ui.painter().with_clip_rect(canvas_rect),
                        canvas_rect,
                        p,
                        22.0_f32,
                        false,
                    );

                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);

                    let top_pad = ((inner_h - card_h - 10.0_f32) * 0.5_f32).max(4.0_f32);
                    let content_h = (top_pad + card_h + 4.0_f32).min(inner_h);

                    egui::ScrollArea::horizontal()
                        .id_salt((
                            "stage-flow-expanded-diagram",
                            state.persona_filter.as_deref(),
                            state.flow_kind_filter as u8,
                            newest_first,
                        ))
                        .max_height(inner_h)
                        .min_scrolled_height(inner_h)
                        .auto_shrink([false, false])
                        .show_viewport(ui, |ui, viewport| {
                            let (content_rect, _) = ui.allocate_exact_size(
                                vec2(total_w.max(1.0_f32), content_h),
                                Sense::hover(),
                            );

                            if state.last_scrolled_flow_id != active_flow_id
                                || !state.last_flow_expanded
                            {
                                state.last_scrolled_flow_id = active_flow_id;
                                state.last_flow_expanded = true;
                                if let Some(sel_disp) = active_flow_id
                                    .and_then(|id| filtered.iter().position(|r| r.id == id))
                                    .map(display_index_of)
                                {
                                    let sel_x = content_rect.left() + (sel_disp as f32) * stride;
                                    let sel_rect = Rect::from_min_size(
                                        pos2(sel_x, content_rect.top() + top_pad),
                                        vec2(card_w, card_h),
                                    );
                                    let align = if state.flow_follow_live {
                                        Some(if newest_first { Align::Min } else { Align::Max })
                                    } else {
                                        Some(Align::Center)
                                    };
                                    ui.scroll_to_rect(
                                        sel_rect.expand2(vec2(24.0_f32, 0.0_f32)),
                                        align,
                                    );
                                }
                            }

                            let vis_start =
                                ((viewport.min.x / stride).floor().max(0.0_f32) as usize)
                                    .saturating_sub(1)
                                    .min(total);
                            let vis_end =
                                (((viewport.max.x / stride).ceil().max(0.0_f32) as usize)
                                    .saturating_add(2))
                                .max(vis_start)
                                .min(total);

                            for disp_idx in vis_start..vis_end {
                                let chrono_idx = chrono_index_of(disp_idx);
                                let relay = filtered[chrono_idx];
                                let step_no = chrono_idx.saturating_add(1);
                                let is_selected = active_flow_id == Some(relay.id);
                                let from_hue =
                                    actor_tone(view, &relay.from_actor, relay.from_is_operator, p);
                                let card_x = content_rect.left() + (disp_idx as f32) * stride;
                                let card_y = content_rect.top() + top_pad;
                                let card_rect = Rect::from_min_size(
                                    pos2(card_x, card_y),
                                    vec2(card_w, card_h),
                                );

                                // Inter-card baton connector across the 22px gap at top bridge level
                                if disp_idx.saturating_add(1) < total {
                                    let next_relay =
                                        filtered[chrono_index_of(disp_idx.saturating_add(1))];
                                    let chained = if newest_first {
                                        relays_form_baton_chain(next_relay, relay)
                                    } else {
                                        relays_form_baton_chain(relay, next_relay)
                                    };
                                    let cy = card_rect.top() + 26.0_f32;
                                    let x0 = card_rect.right() + 1.0_f32;
                                    let x1 = card_rect.right() + gap - 1.0_f32;
                                    let painter = ui.painter();
                                    if chained {
                                        let glow_col = p.ink(from_hue);
                                        painter.line_segment(
                                            [pos2(x0, cy), pos2(x1 - 5.0_f32, cy)],
                                            Stroke::new(5.0_f32, glow_col.gamma_multiply(0.18_f32)),
                                        );
                                        paint_vector_arrow(
                                            painter,
                                            x0,
                                            x1,
                                            cy,
                                            glow_col,
                                            2.0_f32,
                                            6.2_f32,
                                            3.6_f32,
                                        );
                                    } else {
                                        paint_vector_arrow(
                                            painter,
                                            x0,
                                            x1,
                                            cy,
                                            p.border,
                                            1.0_f32,
                                            4.8_f32,
                                            2.6_f32,
                                        );
                                    }
                                }

                                let mut card_ui = ui.new_child(
                                    egui::UiBuilder::new()
                                        .id_salt(("flow-tri-stage-card", relay.id))
                                        .max_rect(card_rect)
                                        .layout(egui::Layout::top_down(Align::Min)),
                                );
                                if paint_expanded_tri_stage_card(
                                    &mut card_ui,
                                    view,
                                    relay,
                                    step_no,
                                    is_selected,
                                    card_w,
                                    card_h,
                                    p,
                                    dark,
                                ) {
                                    picked = Some((
                                        relay.id,
                                        relay.from_actor.clone(),
                                        relay.from_is_operator,
                                    ));
                                }
                            }
                        });
                });
            let _ = frame_r;
        },
    );

    if let Some((rid, actor, is_op)) = picked {
        state.selected_flow_id = Some(rid);
        state.flow_follow_live = false;
        if !is_op && !actor.is_empty() && view.model.persona(&actor).is_some() {
            *focus = Focus::Persona(actor);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_expanded_tri_stage_card(
    ui: &mut Ui,
    view: &View,
    relay: &FlowRelay,
    step_no: usize,
    selected: bool,
    card_w: f32,
    card_h: f32,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let from_hue = actor_tone(view, &relay.from_actor, relay.from_is_operator, p);
    let is_live_cmd = relay.command.as_ref().is_some_and(|c| c.is_live);
    let accent = if relay.problem {
        CORAL
    } else if is_live_cmd {
        TEAL
    } else if selected {
        p.blue
    } else {
        from_hue
    };
    let fill = if selected {
        p.panel
            .lerp_to_gamma(accent, if dark { 0.14_f32 } else { 0.08_f32 })
    } else if relay.problem {
        p.panel
            .lerp_to_gamma(CORAL, if dark { 0.055_f32 } else { 0.03_f32 })
    } else {
        p.panel
    };
    let border = if selected {
        p.ink_on(accent, fill)
    } else if relay.problem {
        p.border_for(CORAL)
    } else if is_live_cmd {
        p.border_for(TEAL)
    } else {
        p.border
    };
    let stroke_w = if selected { 1.5_f32 } else { 0.9_f32 };
    let margin = Margin::symmetric(10, 7);
    let inner_w = (card_w - f32::from(margin.left + margin.right) - stroke_w * 2.0_f32).max(160.0_f32);
    let inner_h = (card_h - f32::from(margin.top + margin.bottom) - stroke_w * 2.0_f32).max(100.0_f32);
    let stage1_h = 38.0_f32;
    let stage3_h = 16.0_f32;
    let gap_y = 4.0_f32;
    let stage2_h = (inner_h - stage1_h - stage3_h - gap_y * 2.0_f32).max(52.0_f32);

    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(stroke_w, border))
        .corner_radius(CornerRadius::same(10))
        .shadow(p.shadow())
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(inner_h);
            ui.set_max_height(inner_h);
            ui.spacing_mut().item_spacing.y = gap_y;

            // Stage 1 (38px): [22px From Sigil + Name] ────▶ [22px To Sigil + Name / ↻ Self (Turn N)]
            let (bridge_rect, _) = ui.allocate_exact_size(vec2(inner_w, stage1_h), Sense::hover());
            if ui.is_rect_visible(bridge_rect) {
                let cy = bridge_rect.center().y;

                // Left node: 22px From Sigil + Name + `#k · HH:MM`
                let from_sigil = Rect::from_min_size(
                    pos2(bridge_rect.left(), cy - 11.0_f32),
                    vec2(22.0_f32, 22.0_f32),
                );
                paint_actor_avatar(
                    ui,
                    view,
                    from_sigil,
                    &relay.from_actor,
                    relay.from_is_operator,
                    p,
                    dark,
                );
                let painter = ui.painter().with_clip_rect(bridge_rect);
                let from_name = clip(
                    &actor_display_name(view, &relay.from_actor, relay.from_is_operator),
                    13,
                );
                let fn_g = WidgetText::from(
                    RichText::new(&from_name)
                        .size(11.5_f32)
                        .strong()
                        .color(p.text),
                )
                .into_galley(ui, Some(TextWrapMode::Truncate), 88.0_f32, TextStyle::Body);
                let fn_w = fn_g.size().x.min(88.0_f32);
                painter.galley(pos2(from_sigil.right() + 6.0_f32, bridge_rect.top() + 3.0_f32), fn_g, p.text);

                let step_sub = if relay.created > 0 {
                    format!("#{step_no} · {}", clock(relay.created))
                } else {
                    format!("#{step_no}")
                };
                let sub_g = WidgetText::from(
                    RichText::new(&step_sub)
                        .monospace()
                        .size(8.6_f32)
                        .color(p.muted),
                )
                .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
                let left_end = (from_sigil.right() + 6.0_f32 + fn_w.max(sub_g.size().x) + 8.0_f32)
                    .min(bridge_rect.left() + inner_w * 0.42_f32);
                painter.galley(
                    pos2(from_sigil.right() + 6.0_f32, bridge_rect.top() + 19.0_f32),
                    sub_g,
                    p.muted,
                );

                // Right node: [22px To Sigil + Name] or Destination Pill
                let right_start = match &relay.to {
                    RelayTarget::Peer(pid) => {
                        let to_hue = view.color(pid);
                        let to_name = clip(view.model.label(pid), 13);
                        let tn_g = WidgetText::from(
                            RichText::new(&to_name)
                                .size(11.5_f32)
                                .strong()
                                .color(p.ink_on(to_hue, fill)),
                        )
                        .into_galley(ui, Some(TextWrapMode::Truncate), 88.0_f32, TextStyle::Body);
                        let tnw = tn_g.size().x.min(88.0_f32);
                        let block_w = 22.0_f32 + 6.0_f32 + tnw;
                        let block_l = (bridge_rect.right() - block_w)
                            .max(bridge_rect.left() + inner_w * 0.58_f32);
                        let to_sigil = Rect::from_min_size(
                            pos2(block_l, cy - 11.0_f32),
                            vec2(22.0_f32, 22.0_f32),
                        );
                        paint_actor_avatar(ui, view, to_sigil, pid, false, p, dark);
                        let painter = ui.painter().with_clip_rect(bridge_rect);
                        painter.galley(
                            pos2(to_sigil.right() + 6.0_f32, cy - tn_g.size().y * 0.5_f32),
                            tn_g,
                            p.ink_on(to_hue, fill),
                        );
                        block_l - 8.0_f32
                    }
                    other => {
                        let (lbl, tone) = target_compact_spec(view, other, p);
                        let dfill = widgets::dual_wash(p, dark, tone);
                        let dink = p.ink_on(tone, dfill);
                        let dg = WidgetText::from(
                            RichText::new(&lbl)
                                .monospace()
                                .size(9.4_f32)
                                .strong()
                                .color(dink),
                        )
                        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
                        let dsz = dg.size();
                        let dw = (dsz.x + 14.0_f32).min(inner_w * 0.36_f32);
                        let dr = Rect::from_min_size(
                            pos2(bridge_rect.right() - dw, cy - 10.5_f32),
                            vec2(dw, 21.0_f32),
                        );
                        painter.rect(
                            dr,
                            CornerRadius::same(10),
                            dfill,
                            Stroke::new(0.85_f32, widgets::dual_border(p, dark, tone)),
                            StrokeKind::Inside,
                        );
                        painter.galley(
                            pos2(dr.center().x - dsz.x * 0.5_f32, dr.center().y - dsz.y * 0.5_f32),
                            dg,
                            dink,
                        );
                        dr.left() - 8.0_f32
                    }
                };

                // Center painted vector signal bridge (straight arrow + badge OR curved amber self-loop arc)
                let painter = ui.painter().with_clip_rect(bridge_rect);
                if right_start > left_end + 14.0_f32 {
                    let (badge_txt, badge_tone) = relay_badge_spec(relay, p);
                    if relay.is_self_loop {
                        paint_self_loop_arc(
                            &painter,
                            left_end,
                            right_start,
                            cy + 5.0_f32,
                            p.ink(p.amber),
                            1.5_f32,
                        );
                        let bf = widgets::dual_wash(p, dark, badge_tone);
                        let bi = p.ink_on(badge_tone, bf);
                        let bg = WidgetText::from(
                            RichText::new(&badge_txt)
                                .monospace()
                                .size(8.2_f32)
                                .strong()
                                .color(bi),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Small,
                        );
                        let bsz = bg.size();
                        let br = Rect::from_center_size(
                            pos2((left_end + right_start) * 0.5_f32, bridge_rect.top() + 8.0_f32),
                            vec2(bsz.x + 8.0_f32, 13.0_f32),
                        );
                        painter.rect(
                            br,
                            CornerRadius::same(4),
                            bf,
                            Stroke::new(0.65_f32, widgets::dual_border(p, dark, badge_tone)),
                            StrokeKind::Inside,
                        );
                        painter.galley(
                            pos2(br.center().x - bsz.x * 0.5_f32, br.center().y - bsz.y * 0.5_f32),
                            bg,
                            bi,
                        );
                    } else {
                        paint_vector_arrow(
                            &painter,
                            left_end,
                            right_start,
                            cy + 6.0_f32,
                            p.ink(from_hue),
                            1.5_f32,
                            5.5_f32,
                            3.0_f32,
                        );
                        let bf = widgets::dual_wash(p, dark, badge_tone);
                        let bi = p.ink_on(badge_tone, bf);
                        let bg = WidgetText::from(
                            RichText::new(&badge_txt)
                                .monospace()
                                .size(8.2_f32)
                                .strong()
                                .color(bi),
                        )
                        .into_galley(
                            ui,
                            Some(TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Small,
                        );
                        let bsz = bg.size();
                        let br = Rect::from_center_size(
                            pos2((left_end + right_start) * 0.5_f32, bridge_rect.top() + 9.0_f32),
                            vec2(bsz.x + 8.0_f32, 13.0_f32),
                        );
                        painter.rect(
                            br,
                            CornerRadius::same(4),
                            bf,
                            Stroke::new(0.65_f32, widgets::dual_border(p, dark, badge_tone)),
                            StrokeKind::Inside,
                        );
                        painter.galley(
                            pos2(br.center().x - bsz.x * 0.5_f32, br.center().y - bsz.y * 0.5_f32),
                            bg,
                            bi,
                        );
                    }
                }
            }

            // Stage 2: Center Recessed Payload Capsule
            paint_flow_payload_well(ui, relay, inner_w, stage2_h, true, p, dark);

            // Stage 3 (16px): Footer metadata + active indicator
            egui::Sides::new()
                .height(stage3_h)
                .spacing(6.0_f32)
                .shrink_left()
                .show(
                    ui,
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(flow_card_footer_meta(view, relay))
                                    .monospace()
                                    .size(9.0_f32)
                                    .color(p.muted),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    },
                    |ui| {
                        let (lbl, col) = if selected {
                            ("• Inspecting", p.ink_on(p.blue, fill))
                        } else {
                            ("Select →", p.muted)
                        };
                        ui.add(
                            egui::Label::new(RichText::new(lbl).monospace().size(9.0_f32).color(col))
                                .extend()
                                .selectable(false),
                        );
                    },
                );
        })
        .response;

    design::specimen_card_chrome(
        ui.painter(),
        frame_resp.rect,
        10.0_f32,
        (selected || is_live_cmd || relay.problem).then_some(accent),
        p,
        dark,
    );

    ui.interact(
        frame_resp.rect,
        ui.id().with(("flow-tri-stage-click", relay.id)),
        Sense::click(),
    )
    .on_hover_cursor(CursorIcon::PointingHand)
    .clicked()
}

#[allow(clippy::too_many_arguments)]
fn show_flow_expanded_inspector(
    ui: &mut Ui,
    view: &View,
    state: &mut StreamMonitorState,
    filtered: &[&FlowRelay],
    chrono_pos: usize,
    total: usize,
    avail_w: f32,
    inspector_h: f32,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let relay = filtered[chrono_pos];
    let has_prev = chrono_pos > 0;
    let has_next = chrono_pos.saturating_add(1) < total;

    // Lazy detail hydration (ZERO blank flash, ZERO spinner, ZERO request_repaint)
    let primary_key = relay.detail_key();
    let primary_detail: Option<Arc<FlowDetail>> = primary_key
        .as_ref()
        .and_then(|k| view.flow_details.peek(k).cloned());
    let primary_loading = primary_key.as_ref().is_some_and(|k| {
        if primary_detail.is_none() && !view.flow_details.is_loading(k) {
            actions.push(Action::RequestFlowDetail(k.clone()));
            true
        } else {
            view.flow_details.is_loading(k)
        }
    });

    // Also lazily hydrate attached TurnResponse detail if distinct from primary key
    let resp_key = relay
        .response
        .as_ref()
        .filter(|r| !r.response_digest.is_empty())
        .map(|r| r.detail_key());
    let resp_detail: Option<Arc<FlowDetail>> = match (&primary_key, &resp_key) {
        (Some(pk), Some(rk)) if pk == rk => primary_detail.clone(),
        (_, Some(rk)) => {
            let cached = view.flow_details.peek(rk).cloned();
            if cached.is_none() && !view.flow_details.is_loading(rk) {
                actions.push(Action::RequestFlowDetail(rk.clone()));
            }
            cached
        }
        _ => None,
    };

    let mut step_delta: i8 = 0;
    let mut copy_clicked = false;
    let mut open_bench_handle: Option<String> = None;
    let mut focus_from = false;

    let pad = Margin::symmetric(12, 8);
    let inner_w = (avail_w - f32::from(pad.left + pad.right) - 2.0_f32).max(200.0_f32);
    let inner_h = (inspector_h - f32::from(pad.top + pad.bottom) - 2.0_f32).max(160.0_f32);

    ui.allocate_ui_with_layout(
        vec2(avail_w, inspector_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(avail_w);
            ui.set_min_height(inspector_h);
            ui.set_max_height(inspector_h);

            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(0.9_f32, p.border))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(pad)
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    ui.spacing_mut().item_spacing.y = 6.0_f32;

                    // Header (24px): Prev/Next + [18px From] From → [To / ↻ Self] + kind + HH:MM:SS UTC + work | Copy · Command Bench ↗ · Focus
                    egui::Sides::new()
                        .height(24.0_f32)
                        .spacing(8.0_f32)
                        .shrink_left()
                        .show(
                            ui,
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0_f32;
                                ui.add_enabled_ui(has_prev, |ui| {
                                    if theater_pill_btn(ui, "‹", false, p.muted, p, dark)
                                        .on_hover_text("Previous relay in sequence")
                                        .clicked()
                                    {
                                        step_delta = -1;
                                    }
                                });
                                ui.add_enabled_ui(has_next, |ui| {
                                    if theater_pill_btn(ui, "›", false, p.muted, p, dark)
                                        .on_hover_text("Next relay in sequence")
                                        .clicked()
                                    {
                                        step_delta = 1;
                                    }
                                });

                                let (fr, _) = ui.allocate_exact_size(
                                    vec2(18.0_f32, 18.0_f32),
                                    Sense::hover(),
                                );
                                paint_actor_avatar(
                                    ui,
                                    view,
                                    fr,
                                    &relay.from_actor,
                                    relay.from_is_operator,
                                    p,
                                    dark,
                                );
                                let from_name = actor_display_name(
                                    view,
                                    &relay.from_actor,
                                    relay.from_is_operator,
                                );
                                let from_hue =
                                    actor_tone(view, &relay.from_actor, relay.from_is_operator, p);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&from_name)
                                            .size(12.5_f32)
                                            .strong()
                                            .color(p.ink(from_hue)),
                                    )
                                    .extend()
                                    .selectable(false),
                                );

                                let arrow_str = if relay.is_self_loop { "↻" } else { "→" };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(arrow_str)
                                            .monospace()
                                            .size(12.0_f32)
                                            .color(if relay.is_self_loop {
                                                p.ink(p.amber)
                                            } else {
                                                p.muted
                                            }),
                                    )
                                    .extend()
                                    .selectable(false),
                                );

                                match &relay.to {
                                    RelayTarget::Peer(pid) => {
                                        let (tr, _) = ui.allocate_exact_size(
                                            vec2(18.0_f32, 18.0_f32),
                                            Sense::hover(),
                                        );
                                        paint_actor_avatar(ui, view, tr, pid, false, p, dark);
                                        let to_hue = view.color(pid);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(view.model.label(pid))
                                                    .size(12.5_f32)
                                                    .strong()
                                                    .color(p.ink(to_hue)),
                                            )
                                            .extend()
                                            .selectable(false),
                                        );
                                    }
                                    other => {
                                        let (lbl, tone) = target_compact_spec(view, other, p);
                                        paint_micro_tag(ui, &lbl, tone, 9.2_f32, p, dark);
                                    }
                                }

                                let (badge_txt, badge_tone) = relay_badge_spec(relay, p);
                                paint_micro_tag(ui, &badge_txt, badge_tone, 9.0_f32, p, dark);

                                if relay.created > 0 {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "{} UTC",
                                                clock_hms(relay.created)
                                            ))
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.muted),
                                        )
                                        .extend()
                                        .selectable(false),
                                    );
                                }
                                if !relay.work_id.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "· {}",
                                                clip(view.model.work_title(&relay.work_id), 28)
                                            ))
                                            .size(11.0_f32)
                                            .color(p.muted),
                                        )
                                        .truncate()
                                        .selectable(false),
                                    );
                                }
                            },
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                if !relay.from_is_operator
                                    && !relay.from_actor.is_empty()
                                    && view.model.persona(&relay.from_actor).is_some()
                                {
                                    let flbl = format!(
                                        "Focus {}",
                                        clip(view.model.label(&relay.from_actor), 12)
                                    );
                                    if theater_pill_btn(
                                        ui,
                                        &flbl,
                                        false,
                                        view.color(&relay.from_actor),
                                        p,
                                        dark,
                                    )
                                    .clicked()
                                    {
                                        focus_from = true;
                                    }
                                }
                                if let Some(cmd) = &relay.command {
                                    if !cmd.receipt_handle.is_empty()
                                        && theater_pill_btn(
                                            ui,
                                            "Command Bench ↗",
                                            false,
                                            TEAL,
                                            p,
                                            dark,
                                        )
                                        .on_hover_text("Open full receipt in Command Bench")
                                        .clicked()
                                    {
                                        open_bench_handle = Some(cmd.receipt_handle.clone());
                                    }
                                }
                                if theater_pill_btn(ui, "Copy", false, p.blue, p, dark)
                                    .on_hover_text("Copy output / content to clipboard")
                                    .clicked()
                                {
                                    copy_clicked = true;
                                }
                            },
                        );

                    let body_h = ui.available_height().max(110.0_f32);
                    if let Some(cmd) = &relay.command {
                        if relay.kind == FlowRelayKind::Command {
                            paint_command_terminal_inspector(
                                ui,
                                cmd,
                                primary_detail.as_deref(),
                                primary_loading,
                                &mut state.cmd_stream_tab,
                                inner_w,
                                body_h,
                                actions,
                                p,
                                dark,
                            );
                        } else {
                            paint_exchange_response_inspector(
                                ui,
                                relay,
                                primary_detail.as_deref(),
                                resp_detail.as_deref(),
                                primary_loading,
                                inner_w,
                                body_h,
                                actions,
                                p,
                                dark,
                            );
                        }
                    } else {
                        paint_exchange_response_inspector(
                            ui,
                            relay,
                            primary_detail.as_deref(),
                            resp_detail.as_deref(),
                            primary_loading,
                            inner_w,
                            body_h,
                            actions,
                            p,
                            dark,
                        );
                    }
                });
        },
    );

    if copy_clicked {
        let clip_text = build_relay_copy_text(
            relay,
            primary_detail.as_deref(),
            resp_detail.as_deref(),
        );
        ui.ctx().copy_text(clip_text);
    }
    if let Some(handle) = open_bench_handle {
        actions.push(Action::OpenCommandReceipt(handle));
    }
    if focus_from {
        *focus = Focus::Persona(relay.from_actor.clone());
    }
    if step_delta < 0 && has_prev {
        let prev = filtered[chrono_pos.saturating_sub(1)];
        state.selected_flow_id = Some(prev.id);
        state.flow_follow_live = false;
        if !prev.from_is_operator && !prev.from_actor.is_empty() && view.model.persona(&prev.from_actor).is_some() {
            *focus = Focus::Persona(prev.from_actor.clone());
        }
    } else if step_delta > 0 && has_next {
        let next = filtered[chrono_pos.saturating_add(1)];
        state.selected_flow_id = Some(next.id);
        state.flow_follow_live = false;
        if !next.from_is_operator && !next.from_actor.is_empty() && view.model.persona(&next.from_actor).is_some() {
            *focus = Focus::Persona(next.from_actor.clone());
        }
    }
}

fn build_relay_copy_text(
    relay: &FlowRelay,
    primary_detail: Option<&FlowDetail>,
    resp_detail: Option<&FlowDetail>,
) -> String {
    if relay.kind == FlowRelayKind::Command {
        if let Some(cmd) = &relay.command {
            let (cmd_line, stdout, stderr) = match primary_detail {
                Some(FlowDetail::CommandStreams {
                    full_command_line,
                    stdout_text,
                    stderr_text,
                    ..
                }) => (
                    if full_command_line.is_empty() {
                        cmd.command_line.as_str()
                    } else {
                        full_command_line.as_str()
                    },
                    stdout_text.as_str(),
                    stderr_text.as_str(),
                ),
                _ => (
                    cmd.command_line.as_str(),
                    cmd.stdout_preview.as_str(),
                    cmd.stderr_preview.as_str(),
                ),
            };
            let mut out = format!("$ {cmd_line}\n");
            if !stdout.is_empty() {
                out.push_str("\n[stdout]\n");
                out.push_str(stdout);
                if !stdout.ends_with('\n') {
                    out.push('\n');
                }
            }
            if !stderr.is_empty() {
                out.push_str("\n[stderr]\n");
                out.push_str(stderr);
                if !stderr.ends_with('\n') {
                    out.push('\n');
                }
            }
            return out;
        }
    }
    let mut parts = Vec::new();
    match primary_detail {
        Some(FlowDetail::PeerExchange { full_text, .. }) if !full_text.trim().is_empty() => {
            parts.push(full_text.clone());
        }
        Some(FlowDetail::TurnResponse {
            headline,
            work_reason,
            continuation_detail,
            ..
        }) => {
            if !headline.trim().is_empty() {
                parts.push(headline.clone());
            }
            if !work_reason.trim().is_empty() && work_reason != headline {
                parts.push(work_reason.clone());
            }
            if !continuation_detail.trim().is_empty() {
                parts.push(format!("Next: {continuation_detail}"));
            }
        }
        _ => {
            if let Some(full) = relay.full_body.as_deref().filter(|s| !s.trim().is_empty()) {
                parts.push(full.to_owned());
            } else if !relay.body_preview.trim().is_empty() {
                parts.push(relay.body_preview.clone());
            } else if !relay.headline.trim().is_empty() {
                parts.push(relay.headline.clone());
            }
        }
    }
    if let Some(FlowDetail::TurnResponse {
        work_reason,
        working_note,
        ..
    }) = resp_detail
    {
        if !work_reason.trim().is_empty() && !parts.iter().any(|p| p.contains(work_reason)) {
            parts.push(format!("Decision: {work_reason}"));
        }
        if let Some(note) = working_note.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(format!("Note: {note}"));
        }
    }
    parts.join("\n\n")
}

enum TermRow<'a> {
    Section { label: String, is_stderr: bool },
    Line { line_no: usize, text: &'a str, is_stderr: bool },
}

#[allow(clippy::too_many_arguments)]
fn paint_command_terminal_inspector(
    ui: &mut Ui,
    cmd: &CommandRunSummary,
    detail: Option<&FlowDetail>,
    is_loading: bool,
    stream_tab: &mut CommandStreamTab,
    avail_w: f32,
    avail_h: f32,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let (
        full_cmd_line,
        stdout_text,
        stdout_total,
        stdout_trunc,
        stderr_text,
        stderr_total,
        stderr_trunc,
        is_hydrated,
    ) = match detail {
        Some(FlowDetail::CommandStreams {
            full_command_line,
            stdout_text,
            stdout_total_bytes,
            stdout_truncated,
            stderr_text,
            stderr_total_bytes,
            stderr_truncated,
            ..
        }) => (
            if full_command_line.is_empty() {
                cmd.command_line.as_str()
            } else {
                full_command_line.as_str()
            },
            stdout_text.as_str(),
            *stdout_total_bytes,
            *stdout_truncated,
            stderr_text.as_str(),
            *stderr_total_bytes,
            *stderr_truncated,
            true,
        ),
        _ => (
            cmd.command_line.as_str(),
            cmd.stdout_preview.as_str(),
            cmd.stdout_bytes,
            !cmd.stdout_complete,
            cmd.stderr_preview.as_str(),
            cmd.stderr_bytes,
            !cmd.stderr_complete,
            false,
        ),
    };

    // 1. Command Banner: `$ <full_command_line>` + exit pill + duration + directory_mode + output file chips
    let banner_fill = if dark { p.plinth } else { p.field };
    egui::Frame::new()
        .fill(banner_fill)
        .stroke(Stroke::new(0.8_f32, p.hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width((avail_w - 22.0_f32).max(160.0_f32));
            ui.spacing_mut().item_spacing.y = 4.0_f32;

            ui.add(
                egui::Label::new(
                    RichText::new(format!("$ {full_cmd_line}"))
                        .monospace()
                        .size(11.2_f32)
                        .strong()
                        .color(p.text),
                )
                .wrap()
                .selectable(true),
            );

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                let (exit_txt, exit_tone) = if cmd.is_live {
                    if cmd.live_state == "pending" {
                        ("Queued".to_owned(), p.amber)
                    } else {
                        ("Running…".to_owned(), TEAL)
                    }
                } else if cmd.timed_out {
                    ("Timed out".to_owned(), CORAL)
                } else if cmd.cancelled {
                    ("Cancelled".to_owned(), CORAL)
                } else if cmd.success && !cmd.problem {
                    match cmd.exit_code {
                        Some(c) => (format!("✓ Exit {c}"), theme::GREEN),
                        None => ("✓ Success".to_owned(), theme::GREEN),
                    }
                } else {
                    match cmd.exit_code {
                        Some(c) => (format!("✗ Exit {c}"), CORAL),
                        None => ("✗ Failed".to_owned(), CORAL),
                    }
                };
                paint_micro_tag(ui, &exit_txt, exit_tone, 9.2_f32, p, dark);

                if let Some(ms) = cmd.elapsed_ms {
                    ui.label(
                        RichText::new(format_duration_ms(ms))
                            .monospace()
                            .size(9.5_f32)
                            .color(p.muted),
                    );
                }
                let dir_mode = cmd.directory_mode.trim();
                let dir_leaf = short_target_leaf(&cmd.working_directory);
                let dir_txt = if !dir_mode.is_empty() {
                    if dir_leaf.is_empty()
                        || dir_leaf == "."
                        || dir_leaf.eq_ignore_ascii_case(dir_mode)
                    {
                        dir_mode.to_owned()
                    } else {
                        format!("{dir_mode} · {dir_leaf}")
                    }
                } else if !dir_leaf.is_empty() && dir_leaf != "." {
                    dir_leaf.to_owned()
                } else {
                    String::new()
                };
                if !dir_txt.is_empty() {
                    ui.label(
                        RichText::new(dir_txt)
                            .monospace()
                            .size(9.5_f32)
                            .color(p.muted),
                    );
                }
                if let Some(err) = cmd.error.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    paint_micro_tag(ui, &clip(err, 48), CORAL, 9.0_f32, p, dark);
                }
                for path in cmd.outputs.iter().take(6) {
                    paint_clickable_file_or_ref_chip(ui, path, p.blue, actions, p, dark);
                }
                for missing in cmd.missing_outputs.iter().take(3) {
                    paint_micro_tag(
                        ui,
                        &format!("missing: {}", short_target_leaf(missing)),
                        CORAL,
                        8.8_f32,
                        p,
                        dark,
                    );
                }
            });
        });

    // 2. Stream toggle sub-bar (22px): Combined | stdout (N B) | stderr (M B)
    let stderr_has_bytes = stderr_total > 0 || !stderr_text.is_empty();
    let stdout_lbl = format!("stdout ({})", format_bytes(stdout_total));
    let stderr_lbl = format!("stderr ({})", format_bytes(stderr_total));
    egui::Sides::new()
        .height(22.0_f32)
        .spacing(8.0_f32)
        .shrink_left()
        .show(
            ui,
            |ui| {
                ui.spacing_mut().item_spacing.x = 5.0_f32;
                if theater_pill_btn(
                    ui,
                    "Combined",
                    *stream_tab == CommandStreamTab::Combined,
                    p.blue,
                    p,
                    dark,
                )
                .clicked()
                {
                    *stream_tab = CommandStreamTab::Combined;
                }
                if theater_pill_btn(
                    ui,
                    &stdout_lbl,
                    *stream_tab == CommandStreamTab::Stdout,
                    TEAL,
                    p,
                    dark,
                )
                .clicked()
                {
                    *stream_tab = CommandStreamTab::Stdout;
                }
                if theater_pill_btn(
                    ui,
                    &stderr_lbl,
                    *stream_tab == CommandStreamTab::Stderr,
                    if stderr_has_bytes { CORAL } else { p.muted },
                    p,
                    dark,
                )
                .clicked()
                {
                    *stream_tab = CommandStreamTab::Stderr;
                }
            },
            |ui| {
                let status_str = if is_loading && !is_hydrated {
                    "Hydrating full output…"
                } else if stdout_trunc || stderr_trunc {
                    "Truncated at 1 MiB cap"
                } else if is_hydrated {
                    "Full stream"
                } else {
                    "Inline preview"
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(status_str)
                            .monospace()
                            .size(9.2_f32)
                            .color(p.muted),
                    )
                    .extend()
                    .selectable(false),
                );
            },
        );

    // 3. Terminal Stream + Dedicated "↻ CONSUMED BY NEXT TURN" Callout Card
    let rem_h = ui.available_height().max(96.0_f32).min(avail_h);
    let side_by_side = cmd.next_turn.is_some() && avail_w >= 860.0_f32;

    if side_by_side {
        let gap_x = 10.0_f32;
        let term_w = ((avail_w - gap_x) * 0.65_f32).floor().max(320.0_f32);
        let rx_w = (avail_w - term_w - gap_x).max(240.0_f32);
        ui.allocate_ui_with_layout(
            vec2(avail_w, rem_h),
            egui::Layout::left_to_right(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.x = gap_x;
                paint_monospace_terminal_box(
                    ui,
                    cmd,
                    *stream_tab,
                    stdout_text,
                    stderr_text,
                    stderr_total,
                    term_w,
                    rem_h,
                    p,
                    dark,
                );
                if let Some(rx) = &cmd.next_turn {
                    paint_next_turn_callout_card(ui, rx, rx_w, rem_h, p, dark);
                }
            },
        );
    } else if let Some(rx) = &cmd.next_turn {
        let rx_h = (rem_h * 0.34_f32).clamp(72.0_f32, 122.0_f32);
        let term_h = (rem_h - rx_h - 6.0_f32).max(76.0_f32);
        paint_monospace_terminal_box(
            ui,
            cmd,
            *stream_tab,
            stdout_text,
            stderr_text,
            stderr_total,
            avail_w,
            term_h,
            p,
            dark,
        );
        paint_next_turn_callout_card(ui, rx, avail_w, rx_h, p, dark);
    } else {
        paint_monospace_terminal_box(
            ui,
            cmd,
            *stream_tab,
            stdout_text,
            stderr_text,
            stderr_total,
            avail_w,
            rem_h,
            p,
            dark,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_monospace_terminal_box<'a>(
    ui: &mut Ui,
    cmd: &CommandRunSummary,
    stream_tab: CommandStreamTab,
    stdout_text: &'a str,
    stderr_text: &'a str,
    stderr_total: u64,
    box_w: f32,
    box_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let mut rows: Vec<TermRow<'a>> = Vec::new();
    match stream_tab {
        CommandStreamTab::Stdout => {
            for (i, line) in stdout_text.lines().enumerate() {
                rows.push(TermRow::Line {
                    line_no: i.saturating_add(1),
                    text: line,
                    is_stderr: false,
                });
            }
        }
        CommandStreamTab::Stderr => {
            for (i, line) in stderr_text.lines().enumerate() {
                rows.push(TermRow::Line {
                    line_no: i.saturating_add(1),
                    text: line,
                    is_stderr: true,
                });
            }
        }
        CommandStreamTab::Combined => {
            if !stdout_text.is_empty() {
                for (i, line) in stdout_text.lines().enumerate() {
                    rows.push(TermRow::Line {
                        line_no: i.saturating_add(1),
                        text: line,
                        is_stderr: false,
                    });
                }
            }
            if !stderr_text.is_empty() {
                if !stdout_text.is_empty() {
                    rows.push(TermRow::Section {
                        label: format!("stderr ({})", format_bytes(stderr_total)),
                        is_stderr: true,
                    });
                }
                for (i, line) in stderr_text.lines().enumerate() {
                    rows.push(TermRow::Line {
                        line_no: i.saturating_add(1),
                        text: line,
                        is_stderr: true,
                    });
                }
            }
        }
    }

    let term_fill = if dark { p.plinth } else { p.field };
    let stderr_wash = p
        .panel
        .lerp_to_gamma(CORAL, if dark { 0.14_f32 } else { 0.09_f32 });
    let stderr_ink = p.ink_on(CORAL, stderr_wash);
    let pad = Margin::symmetric(6, 5);
    let inner_w = (box_w - f32::from(pad.left + pad.right) - 2.0_f32).max(120.0_f32);
    let inner_h = (box_h - f32::from(pad.top + pad.bottom) - 2.0_f32).max(40.0_f32);
    const ROW_H: f32 = 16.5_f32;
    const GUTTER_W: f32 = 38.0_f32;

    ui.allocate_ui_with_layout(
        vec2(box_w, box_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(box_w);
            ui.set_min_height(box_h);
            ui.set_max_height(box_h);

            egui::Frame::new()
                .fill(term_fill)
                .stroke(Stroke::new(0.85_f32, p.hairline))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(pad)
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);

                    if rows.is_empty() {
                        let empty_msg = if cmd.is_live {
                            "Command is currently running — captured streams will hydrate when the receipt completes."
                        } else if stream_tab == CommandStreamTab::Stderr {
                            "No stderr output captured."
                        } else if stream_tab == CommandStreamTab::Stdout {
                            "No stdout output captured."
                        } else if !cmd.outputs.is_empty() {
                            "No stdout/stderr text captured; command produced output files listed above."
                        } else {
                            "(no stdout or stderr captured)"
                        };
                        ui.add_space(6.0_f32);
                        ui.label(
                            RichText::new(empty_msg)
                                .monospace()
                                .size(10.5_f32)
                                .color(p.muted),
                        );
                        return;
                    }

                    // Zero vertical item spacing so `show_rows` pitch matches ROW_H exactly
                    ui.spacing_mut().item_spacing.y = 0.0_f32;
                    egui::ScrollArea::both()
                        .id_salt(("flow-cmd-terminal", cmd.id, stream_tab as u8))
                        .min_scrolled_height(inner_h)
                        .max_height(inner_h)
                        .auto_shrink([false, false])
                        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
                            let row_min_w = ui.available_width().max(inner_w);
                            for idx in range {
                                match &rows[idx] {
                                    TermRow::Section { label, is_stderr } => {
                                        let (r, _) = ui.allocate_exact_size(
                                            vec2(row_min_w, ROW_H),
                                            Sense::hover(),
                                        );
                                        let painter = ui.painter();
                                        let col = if *is_stderr { stderr_ink } else { p.muted };
                                        let cy = r.center().y;
                                        painter.line_segment(
                                            [pos2(r.left() + 4.0_f32, cy), pos2(r.left() + 26.0_f32, cy)],
                                            Stroke::new(1.0_f32, col.gamma_multiply(0.45_f32)),
                                        );
                                        let g = painter.layout_no_wrap(
                                            label.clone(),
                                            FontId::monospace(9.5_f32),
                                            col,
                                        );
                                        let tx = r.left() + 32.0_f32;
                                        let tw = g.size().x;
                                        painter.galley(pos2(tx, cy - g.size().y * 0.5_f32), g, col);
                                        painter.line_segment(
                                            [pos2(tx + tw + 6.0_f32, cy), pos2(r.right() - 4.0_f32, cy)],
                                            Stroke::new(1.0_f32, col.gamma_multiply(0.45_f32)),
                                        );
                                    }
                                    TermRow::Line {
                                        line_no,
                                        text,
                                        is_stderr,
                                    } => {
                                        let row_top = ui.cursor().min;
                                        let bg_rect =
                                            Rect::from_min_size(row_top, vec2(row_min_w, ROW_H));
                                        if *is_stderr {
                                            ui.painter().rect_filled(
                                                bg_rect,
                                                CornerRadius::ZERO,
                                                stderr_wash,
                                            );
                                            ui.painter().rect_filled(
                                                Rect::from_min_size(
                                                    row_top,
                                                    vec2(2.0_f32, ROW_H),
                                                ),
                                                CornerRadius::ZERO,
                                                p.ink(CORAL),
                                            );
                                        }
                                        ui.allocate_ui_with_layout(
                                            vec2(row_min_w, ROW_H),
                                            egui::Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.set_min_height(ROW_H);
                                                ui.set_max_height(ROW_H);
                                                ui.spacing_mut().item_spacing.x = 6.0_f32;

                                                // Subtle line-number gutter
                                                let (gr, _) = ui.allocate_exact_size(
                                                    vec2(GUTTER_W, ROW_H),
                                                    Sense::hover(),
                                                );
                                                let g_col = if *is_stderr {
                                                    stderr_ink.gamma_multiply(0.70_f32)
                                                } else {
                                                    p.muted.gamma_multiply(0.55_f32)
                                                };
                                                ui.painter().text(
                                                    pos2(gr.right() - 5.0_f32, gr.center().y),
                                                    Align2::RIGHT_CENTER,
                                                    format!("{line_no}"),
                                                    FontId::monospace(9.5_f32),
                                                    g_col,
                                                );
                                                ui.painter().line_segment(
                                                    [
                                                        pos2(gr.right(), gr.top()),
                                                        pos2(gr.right(), gr.bottom()),
                                                    ],
                                                    Stroke::new(
                                                        0.7_f32,
                                                        p.hairline.gamma_multiply(0.85_f32),
                                                    ),
                                                );

                                                let text_col = if *is_stderr {
                                                    stderr_ink
                                                } else {
                                                    p.text
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(*text)
                                                            .monospace()
                                                            .size(11.0_f32)
                                                            .color(text_col),
                                                    )
                                                    .extend()
                                                    .selectable(true),
                                                );
                                            },
                                        );
                                    }
                                }
                            }
                        });
                });
        },
    );
}

fn paint_next_turn_callout_card(
    ui: &mut Ui,
    rx: &NextTurnReaction,
    card_w: f32,
    card_h: f32,
    p: theme::Palette,
    dark: bool,
) {
    let fill = p
        .panel
        .lerp_to_gamma(p.amber, if dark { 0.11_f32 } else { 0.065_f32 });
    let ink = p.ink_on(p.amber, fill);
    let pad = Margin::symmetric(10, 7);
    let inner_w = (card_w - f32::from(pad.left + pad.right) - 2.0_f32).max(120.0_f32);
    let inner_h = (card_h - f32::from(pad.top + pad.bottom) - 2.0_f32).max(40.0_f32);

    ui.allocate_ui_with_layout(
        vec2(card_w, card_h),
        egui::Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(card_w);
            ui.set_min_height(card_h);
            ui.set_max_height(card_h);

            let frame_resp = egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(0.95_f32, widgets::dual_border(p, dark, p.amber)))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(pad)
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_min_height(inner_h);
                    ui.set_max_height(inner_h);
                    ui.spacing_mut().item_spacing.y = 5.0_f32;

                    egui::Sides::new()
                        .height(18.0_f32)
                        .spacing(6.0_f32)
                        .shrink_left()
                        .show(
                            ui,
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("↻ CONSUMED BY NEXT TURN")
                                            .monospace()
                                            .size(9.5_f32)
                                            .strong()
                                            .extra_letter_spacing(0.6_f32)
                                            .color(ink),
                                    )
                                    .extend()
                                    .selectable(false),
                                );
                            },
                            |ui| {
                                let st = rx.work_status.trim();
                                let turn_meta = if st.is_empty() {
                                    format!("Turn #{}", rx.turn_no)
                                } else {
                                    format!("Turn #{} · {}", rx.turn_no, humanize_work_status(st))
                                };
                                paint_micro_tag(
                                    ui,
                                    &turn_meta,
                                    work_status_tone(st, p),
                                    8.8_f32,
                                    p,
                                    dark,
                                );
                            },
                        );

                    let scroll_h = ui.available_height().max(24.0_f32);
                    egui::ScrollArea::vertical()
                        .id_salt(("flow-next-turn-rx", &rx.invocation_id, rx.turn_no))
                        .min_scrolled_height(scroll_h)
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().max(110.0_f32));
                            ui.spacing_mut().item_spacing.y = 5.0_f32;

                            let reason = rx.work_reason.trim();
                            if !reason.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(reason).size(11.5_f32).color(p.text),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            }
                            let cont = rx.continuation_detail.trim();
                            if !cont.is_empty() && cont != reason {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("Next: {cont}"))
                                            .size(10.5_f32)
                                            .color(p.muted),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            }
                            if !rx.next_tools.is_empty() {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
                                    ui.label(
                                        RichText::new("Next tools:")
                                            .monospace()
                                            .size(9.2_f32)
                                            .color(ink),
                                    );
                                    for tool in &rx.next_tools {
                                        paint_micro_tag(ui, tool, TEAL, 8.8_f32, p, dark);
                                    }
                                });
                            }
                        });
                })
                .response;

            // Left amber accent stripe inside card
            let r = frame_resp.rect;
            ui.painter().rect_filled(
                Rect::from_min_max(
                    pos2(r.left() + 1.5_f32, r.top() + 5.0_f32),
                    pos2(r.left() + 4.0_f32, r.bottom() - 5.0_f32),
                ),
                CornerRadius::same(2),
                p.ink(p.amber),
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_exchange_response_inspector(
    ui: &mut Ui,
    relay: &FlowRelay,
    primary_detail: Option<&FlowDetail>,
    resp_detail: Option<&FlowDetail>,
    is_loading: bool,
    avail_w: f32,
    avail_h: f32,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let well_fill = if dark { p.plinth } else { p.field };
    let pad = Margin::symmetric(10, 8);
    let inner_w = (avail_w - f32::from(pad.left + pad.right) - 2.0_f32).max(160.0_f32);
    let inner_h = (avail_h - f32::from(pad.top + pad.bottom) - 2.0_f32).max(60.0_f32);

    egui::Frame::new()
        .fill(well_fill)
        .stroke(Stroke::new(0.8_f32, p.hairline))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(inner_h);
            ui.set_max_height(inner_h);

            egui::ScrollArea::vertical()
                .id_salt(("flow-exchange-inspector", relay.id))
                .min_scrolled_height(inner_h)
                .max_height(inner_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let text_w = ui.available_width().max(140.0_f32);
                    ui.set_width(text_w);
                    ui.spacing_mut().item_spacing.y = 7.0_f32;

                    // Verdict / reply-to / hydration meta strip
                    let reply_to = match primary_detail {
                        Some(FlowDetail::PeerExchange { reply_to: Some(rt), .. }) => Some(rt.as_str()),
                        _ => relay.reply_to.as_deref(),
                    };
                    if relay.verdict.is_some() || reply_to.is_some() || is_loading {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                            if let Some(v) = relay.verdict.as_deref().filter(|s| !s.trim().is_empty()) {
                                let v_tone = if relay.problem { CORAL } else { theme::GREEN };
                                paint_micro_tag(ui, v, v_tone, 9.2_f32, p, dark);
                            }
                            if let Some(rt) = reply_to.filter(|s| !s.trim().is_empty()) {
                                ui.label(
                                    RichText::new(format!("In reply to {rt}"))
                                        .monospace()
                                        .size(9.5_f32)
                                        .color(p.muted),
                                );
                            }
                            if is_loading && primary_detail.is_none() {
                                ui.label(
                                    RichText::new("Hydrating full text…")
                                        .monospace()
                                        .size(9.2_f32)
                                        .color(p.muted),
                                );
                            }
                        });
                    }

                    // Main full message / handoff / review text
                    let main_body: &str = match primary_detail {
                        Some(FlowDetail::PeerExchange { full_text, .. })
                            if !full_text.trim().is_empty() =>
                        {
                            full_text.trim()
                        }
                        Some(FlowDetail::TurnResponse { headline, .. })
                            if !headline.trim().is_empty() =>
                        {
                            headline.trim()
                        }
                        _ => relay
                            .full_body
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .or_else(|| {
                                let bp = relay.body_preview.trim();
                                (!bp.is_empty()).then_some(bp)
                            })
                            .unwrap_or(relay.headline.trim()),
                    };

                    if !main_body.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(main_body).size(12.0_f32).color(p.text),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    }

                    // Attached Turn Response details (`work.reason`, `continuation`, `working_note`, `operations`)
                    let turn_info = match resp_detail.or(primary_detail) {
                        Some(FlowDetail::TurnResponse {
                            work_reason,
                            continuation_detail,
                            stance_effect,
                            working_note,
                            operations,
                            ..
                        }) => Some((
                            relay
                                .response
                                .as_ref()
                                .map(|r| r.work_status.as_str())
                                .unwrap_or(""),
                            work_reason.as_str(),
                            continuation_detail.as_str(),
                            stance_effect.as_deref(),
                            working_note.as_deref(),
                            Some(operations.as_slice()),
                        )),
                        _ => relay.response.as_ref().map(|r| {
                            (
                                r.work_status.as_str(),
                                r.work_reason.as_str(),
                                r.continuation_detail.as_str(),
                                r.stance_effect.as_deref(),
                                r.working_note.as_deref(),
                                None,
                            )
                        }),
                    };

                    if let Some((status, reason, cont, stance_eff, note, ops)) = turn_info {
                        let has_turn_content = !reason.trim().is_empty()
                            || !cont.trim().is_empty()
                            || note.is_some_and(|n| !n.trim().is_empty())
                            || ops.is_some_and(|o| !o.is_empty())
                            || relay
                                .response
                                .as_ref()
                                .is_some_and(|r| !r.op_tools.is_empty());
                        if has_turn_content {
                            egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(0.75_f32, p.hairline))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(9, 6))
                                .show(ui, |ui| {
                                    ui.set_width((text_w - 20.0_f32).max(120.0_f32));
                                    ui.spacing_mut().item_spacing.y = 4.0_f32;
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        ui.label(
                                            RichText::new("TURN DECISION & CONTEXT")
                                                .monospace()
                                                .size(9.2_f32)
                                                .strong()
                                                .extra_letter_spacing(0.6_f32)
                                                .color(p.ink(p.blue)),
                                        );
                                        let st = status.trim();
                                        if !st.is_empty() {
                                            paint_micro_tag(
                                                ui,
                                                humanize_work_status(st),
                                                work_status_tone(st, p),
                                                8.6_f32,
                                                p,
                                                dark,
                                            );
                                        }
                                    });
                                    if !reason.trim().is_empty() && reason.trim() != main_body {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(reason.trim())
                                                    .size(11.2_f32)
                                                    .color(p.text),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                    if !cont.trim().is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("Next: {}", cont.trim()))
                                                    .size(10.5_f32)
                                                    .color(p.muted),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                    if let Some(se) =
                                        stance_eff.map(str::trim).filter(|s| !s.is_empty())
                                    {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("Stance: {se}"))
                                                    .italics()
                                                    .size(10.5_f32)
                                                    .color(p.muted),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                    if let Some(wn) = note.map(str::trim).filter(|s| !s.is_empty())
                                    {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!("Working note: {wn}"))
                                                    .monospace()
                                                    .size(10.0_f32)
                                                    .color(p.muted),
                                            )
                                            .wrap()
                                            .selectable(true),
                                        );
                                    }
                                    if let Some(op_list) = ops.filter(|o| !o.is_empty()) {
                                        ui.add_space(2.0_f32);
                                        ui.label(
                                            RichText::new(format!(
                                                "OPERATIONS ({})",
                                                op_list.len()
                                            ))
                                            .monospace()
                                            .size(8.8_f32)
                                            .strong()
                                            .color(p.muted),
                                        );
                                        for (_id, tool, summary) in op_list.iter().take(12) {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                                                paint_micro_tag(ui, tool, TEAL, 8.6_f32, p, dark);
                                                if !summary.trim().is_empty() {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(summary.trim())
                                                                .monospace()
                                                                .size(9.8_f32)
                                                                .color(p.text),
                                                        )
                                                        .wrap()
                                                        .selectable(true),
                                                    );
                                                }
                                            });
                                        }
                                    } else if let Some(resp) = &relay.response {
                                        if !resp.op_tools.is_empty() {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = vec2(4.0_f32, 3.0_f32);
                                                ui.label(
                                                    RichText::new("Tools:")
                                                        .monospace()
                                                        .size(9.0_f32)
                                                        .color(p.muted),
                                                );
                                                for tool in &resp.op_tools {
                                                    paint_micro_tag(ui, tool, TEAL, 8.6_f32, p, dark);
                                                }
                                            });
                                        }
                                    }
                                });
                        }
                    }

                    // Attached file paths & resource reference chips (`asset:`, `object:`, `delivery:`)
                    let mut all_refs: Vec<String> = Vec::new();
                    let mut seen: BTreeSet<String> = BTreeSet::new();
                    for path in &relay.file_paths {
                        if seen.insert(path.clone()) {
                            all_refs.push(path.clone());
                        }
                    }
                    for r in &relay.references {
                        if seen.insert(r.clone()) {
                            all_refs.push(r.clone());
                        }
                    }
                    if let Some(FlowDetail::PeerExchange { references, .. }) = primary_detail {
                        for r in references {
                            if seen.insert(r.clone()) {
                                all_refs.push(r.clone());
                            }
                        }
                    }

                    if !all_refs.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
                            ui.label(
                                RichText::new("FILES & REFS")
                                    .monospace()
                                    .size(9.0_f32)
                                    .strong()
                                    .color(p.muted),
                            );
                            for r in &all_refs {
                                let tone = if is_openable_resource(r) {
                                    p.accent
                                } else {
                                    p.blue
                                };
                                paint_clickable_file_or_ref_chip(ui, r, tone, actions, p, dark);
                            }
                        });
                    }
                });
        });
}

fn paint_clickable_file_or_ref_chip(
    ui: &mut Ui,
    item: &str,
    tone: Color32,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let openable = is_openable_resource(item);
    let label = if openable {
        format!("{} ↗", clip(item, 32))
    } else {
        let (tag, _) = widgets::format_pill(item);
        format!("{tag} · {}", clip(short_target_leaf(item), 28))
    };
    let tip = if openable {
        format!("Open resource: {item}")
    } else {
        format!("Click to copy path: {item}")
    };
    if theater_pill_btn(ui, &label, openable, tone, p, dark)
        .on_hover_text(tip)
        .clicked()
    {
        if openable {
            actions.push(Action::OpenResource(item.to_owned()));
        } else {
            ui.ctx().copy_text(item.to_owned());
        }
    }
}
