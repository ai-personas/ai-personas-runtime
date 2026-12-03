use super::*;
use std::{path::Path, sync::OnceLock};
mod ensemble;

const COMPACT_ARTIFACT_PADDING: i8 = 7;
const ARTIFACT_ROW_GAP: f32 = 4.0_f32;
const ARTIFACT_CAM_COLOR: Color32 = Color32::from_rgb(82, 206, 152);
const ARTIFACT_GERBER_COLOR: Color32 = Color32::from_rgb(94, 214, 178);
const ARTIFACT_EDA_COLOR: Color32 = Color32::from_rgb(238, 178, 88);
const STANCE_RESTRAINED_CORAL: Color32 = Color32::from_rgb(237, 133, 130);

#[derive(Clone, Debug, PartialEq, Eq)]
struct ConversationStance {
    leading_drives: Vec<String>,
    restrained_axes: Vec<String>,
    discretionary_effect: String,
}

impl ConversationStance {
    fn from_value(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let collect = |key: &str| -> Vec<String> {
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
        let leading_drives = collect("leading_drives");
        let restrained_axes = collect("restrained_axes");
        let discretionary_effect = obj
            .get("discretionary_effect")
            .and_then(Value::as_str)
            .map(clean_stance_effect)
            .unwrap_or("")
            .to_owned();
        if leading_drives.is_empty()
            && restrained_axes.is_empty()
            && discretionary_effect.is_empty()
        {
            return None;
        }
        Some(Self {
            leading_drives,
            restrained_axes,
            discretionary_effect,
        })
    }
}

fn clean_stance_axis(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['↑', '↓'])
        .trim()
        .replace('_', " ")
}

fn clean_stance_effect(raw: &str) -> &str {
    raw.trim()
        .trim_matches(|c| matches!(c, '"' | '“' | '”'))
        .trim()
}

fn stance_axis_meaning(raw: &str) -> Option<&'static str> {
    static CONTRACT: OnceLock<FeatureContract> = OnceLock::new();
    let contract = CONTRACT.get_or_init(FeatureContract::standard);
    let token = raw
        .trim()
        .trim_start_matches(['↑', '↓', '+', '-'])
        .trim()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    contract
        .outputs
        .iter()
        .find(|axis| axis.id == token)
        .map(|axis| axis.meaning.as_str())
}

type ConversationStanceSlot = Arc<OnceLock<Option<Arc<ConversationStance>>>>;

fn load_conversation_stance(
    ui: &Ui,
    root: &Path,
    event: &Value,
    decision: Option<&Value>,
) -> Option<Arc<ConversationStance>> {
    if let Some(stance) = event
        .get("character_stance")
        .or_else(|| event["body"].get("character_stance"))
        .and_then(ConversationStance::from_value)
    {
        return Some(Arc::new(stance));
    }
    let invocation = event["invocation"].as_str().filter(|id| !id.is_empty())?;
    if let Some(stance) = decision
        .and_then(|d| d.get("character_stance"))
        .and_then(ConversationStance::from_value)
    {
        return Some(Arc::new(stance));
    }
    let digest = decision
        .and_then(|d| d["response"].as_str())
        .and_then(|r| r.strip_prefix("object:"))
        .filter(|d| !d.is_empty())
        .map(str::to_owned);
    let key = egui::Id::new((
        "conversation-character-stance",
        root,
        invocation,
        digest.as_deref().unwrap_or(""),
    ));
    let slot: ConversationStanceSlot = ui.ctx().data_mut(|cache| {
        cache
            .get_temp_mut_or_insert_with(key, || {
                let slot = ConversationStanceSlot::default();
                let writer = Arc::clone(&slot);
                let root = root.to_path_buf();
                let invocation = invocation.to_owned();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let loaded =
                        read_conversation_stance(&root, &invocation, digest.as_deref())
                            .map(Arc::new);
                    let _ = writer.set(loaded);
                    ctx.request_repaint();
                });
                slot
            })
            .clone()
    });
    slot.get().and_then(|opt| opt.as_ref().map(Arc::clone))
}

fn read_conversation_stance(
    root: &Path,
    invocation: &str,
    digest: Option<&str>,
) -> Option<ConversationStance> {
    let db = data::open(root).ok()?;
    let resolved_digest = match digest {
        Some(d) => d.to_owned(),
        None => db
            .query_row(
                "SELECT response FROM invocations WHERE id = ?1 AND response IS NOT NULL",
                [invocation],
                |row| row.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .filter(|d| !d.is_empty())?,
    };
    let resolved_digest = resolved_digest
        .strip_prefix("object:")
        .unwrap_or(&resolved_digest);
    let response: Value = ai_personas::neural::store::object(&db, resolved_digest).ok()?;
    response
        .get("character_stance")
        .and_then(ConversationStance::from_value)
}

fn conversation_stance_pill(
    ui: &mut Ui,
    text: &str,
    color: Color32,
    emphasized: bool,
    hover: &str,
) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let fill_alpha = if emphasized {
        if dark { 0.14_f32 } else { 0.10_f32 }
    } else if dark {
        0.12_f32
    } else {
        0.08_f32
    };
    let stroke_alpha = if emphasized { 0.38_f32 } else { 0.30_f32 };
    let stroke_width = if emphasized { 0.8_f32 } else { 0.75_f32 };
    let fill = color.gamma_multiply(fill_alpha);
    let ink = p.ink_on(color, fill);
    let mut rich = RichText::new(text).size(11.5_f32).color(ink);
    if emphasized {
        rich = rich.strong();
    }
    let frame = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(stroke_width, color.gamma_multiply(stroke_alpha)))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .corner_radius(10);
    let text_size = egui::WidgetText::from(rich.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
        .size();
    let desired = text_size + frame.total_margin().sum();
    ui.allocate_ui_with_layout(
        desired,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            frame
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(rich)
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(false),
                    );
                })
                .response
                .on_hover_text(hover);
        },
    );
}

fn is_numbered_gerber_ext(ext: &str) -> bool {
    let rest = ext
        .strip_prefix("gp")
        .or_else(|| ext.strip_prefix("gl"))
        .or_else(|| ext.strip_prefix('g'));
    rest.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn artifact_cam_eda_badge(ext_lower: &str) -> Option<(&'static str, Color32)> {
    match ext_lower {
        "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gko" | "gml" | "gm1"
        | "gbrjob" | "gbr" | "ger" | "gerber" => Some(("GERBER", ARTIFACT_GERBER_COLOR)),
        _ if is_numbered_gerber_ext(ext_lower) => Some(("GERBER", ARTIFACT_GERBER_COLOR)),
        "drl" | "xln" | "exc" | "pos" | "cpl" | "ipc" | "gcode" | "nc" | "tap" => {
            Some(("CAM", ARTIFACT_CAM_COLOR))
        }
        "kicad_pcb" | "kicad_sch" | "kicad_pro" | "kicad_prl" | "kicad_mod" | "kicad_sym"
        | "kicad_wks" | "cir" | "spice" | "sp" | "net" | "sch" | "pcb" | "brd" | "dsn" | "ses" => {
            Some(("EDA", ARTIFACT_EDA_COLOR))
        }
        _ => None,
    }
}

fn compact_artifact_badge(ui: &mut Ui, tag: &str, color: Color32, hover: &str) {
    let p = theme::palette(ui);
    let tint = p.ink(color);
    let fill = tint.gamma_multiply(0.14_f32);
    let ink = p.ink_on(color, fill);
    let galley = egui::WidgetText::from(
        RichText::new(tag)
            .monospace()
            .strong()
            .size(9.5_f32),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(5.0_f32, 1.5_f32);
    let size = egui::vec2(
        galley.size().x + pad.x * 2.0_f32,
        galley.size().y + pad.y * 2.0_f32,
    );
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        4,
        fill,
        Stroke::new(0.75_f32, tint.gamma_multiply(0.42_f32)),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + pad.x,
            rect.center().y - galley.size().y * 0.5_f32,
        ),
        galley,
        ink,
    );
    if !hover.is_empty() {
        resp.on_hover_text(hover);
    }
}

fn room_broadcast_badge(ui: &mut Ui) -> egui::Response {
    let p = theme::palette(ui);
    let tint = p.ink(theme::BLUE);
    let dark = ui.visuals().dark_mode;
    let fill = tint.gamma_multiply(if dark { 0.10_f32 } else { 0.14_f32 });
    let ink = p.ink_on(theme::BLUE, fill);
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(0.8_f32, tint.gamma_multiply(0.42_f32)))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.add(
                egui::Label::new(
                    RichText::new("Room broadcast")
                        .size(theme::SMALL_TEXT)
                        .strong()
                        .color(ink),
                )
                .selectable(false),
            );
        })
        .response
        .on_hover_text("Broadcast to all active and invited participants in this activity")
}

fn workspace_display_name(path: &std::path::Path) -> String {
    let basename = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if basename.eq_ignore_ascii_case("state") {
        if let Some(parent_name) = path
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
        {
            return parent_name;
        }
    }
    if basename.trim().is_empty() {
        "Workspace".to_owned()
    } else {
        basename
    }
}

const CADENCE_BINS: usize = 12;

#[derive(Clone)]
struct EnsembleCadence {
    bins: [u32; CADENCE_BINS],
    peak: u32,
    total_turns: u32,
    window_secs: i64,
    is_live_window: bool,
    anchor_end_unix: i64,
}

pub(super) struct CadenceCache {
    cursor: i64,
    events_len: usize,
    streaming: bool,
    time_bucket: i64,
    cadence: EnsembleCadence,
}

fn cadence_window_label(secs: i64) -> String {
    if secs >= 3_600 && secs % 3_600 == 0 {
        format!("{}h", secs / 3_600)
    } else if secs >= 60 {
        format!("{}m", (secs + 30) / 60)
    } else {
        format!("{}s", secs.max(1))
    }
}

fn paint_heartbeat_waveform(
    painter: &egui::Painter,
    rect: egui::Rect,
    cadence: &EnsembleCadence,
    ink: Color32,
    p: theme::Palette,
    dark: bool,
    pulsing: bool,
    pulse_phase: f32,
) {
    if !(rect.width() > 6.0_f32 && rect.height() > 4.0_f32) {
        return;
    }
    let base_y = rect.bottom() - 1.5_f32;
    let top_y = rect.top() + 1.5_f32;
    let usable_h = (base_y - top_y).max(2.0_f32);
    let x0 = rect.left() + 1.0_f32;
    let x1 = (rect.right() - 2.0_f32).max(x0 + 2.0_f32);

    // Subtle calibration baseline hairline.
    painter.line_segment(
        [egui::pos2(x0, base_y), egui::pos2(x1, base_y)],
        Stroke::new(
            0.7_f32,
            p.hairline.gamma_multiply(if dark { 0.80_f32 } else { 0.72_f32 }),
        ),
    );

    if cadence.peak == 0 {
        // Honest flat baseline when no turns have been recorded yet (zero fabricated oscillation).
        painter.line_segment(
            [
                egui::pos2(x0, base_y - 0.5_f32),
                egui::pos2(x1, base_y - 0.5_f32),
            ],
            Stroke::new(1.0_f32, p.muted.gamma_multiply(0.45_f32)),
        );
        return;
    }

    let step = (x1 - x0) / ((CADENCE_BINS - 1) as f32);
    let peak_f = cadence.peak as f32;
    let mut pts = Vec::with_capacity(CADENCE_BINS);
    for (i, &count) in cadence.bins.iter().enumerate() {
        let x = x0 + (i as f32) * step;
        let y = if count == 0 {
            base_y - 0.4_f32
        } else {
            let norm = (count as f32 / peak_f).clamp(0.0_f32, 1.0_f32).powf(0.78_f32);
            base_y - norm * usable_h
        };
        pts.push(egui::pos2(x, y));
    }

    // Translucent under-curve gradient ribbon mesh.
    let fill_top = ink.gamma_multiply(if dark { 0.26_f32 } else { 0.20_f32 });
    let fill_bot = ink.gamma_multiply(0.02_f32);
    let mut mesh = egui::Mesh::default();
    for &pt in &pts {
        mesh.colored_vertex(pt, fill_top);
        mesh.colored_vertex(egui::pos2(pt.x, base_y), fill_bot);
    }
    for i in 0u32..((CADENCE_BINS - 1) as u32) {
        let a = i * 2;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        mesh.add_triangle(a, b, c);
        mesh.add_triangle(b, d, c);
    }
    painter.add(mesh);

    // Crisp anti-aliased cadence waveform polyline.
    painter.add(egui::Shape::line(
        pts.clone(),
        Stroke::new(
            1.3_f32,
            ink.gamma_multiply(if dark { 0.94_f32 } else { 0.88_f32 }),
        ),
    ));

    // Leading sample dot (breathing gently ONLY when already pulsing).
    if let Some(&tip) = pts.last() {
        if pulsing {
            painter.circle_filled(
                tip,
                2.4_f32 + 1.1_f32 * pulse_phase,
                ink.gamma_multiply(0.20_f32 + 0.18_f32 * pulse_phase),
            );
            painter.circle_filled(tip, 1.65_f32, ink);
        } else {
            painter.circle_filled(tip, 1.45_f32, ink.gamma_multiply(0.85_f32));
        }
    }
}

struct EnsemblePulse {
    streaming: usize,
    active_calls: usize,
    active_tools: usize,
    paused: usize,
    waiting: usize,
    stopped: usize,
    ready: usize,
    resumable_work: Option<String>,
    has_open_work: bool,
    paused_scopes: Vec<(String, String, Option<String>)>,
}

fn ribbon_divider(ui: &mut Ui, p: theme::Palette) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(5.0_f32, 18.0_f32), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(r.center().x, r.top() + 2.0_f32),
            egui::pos2(r.center().x, r.bottom() - 2.0_f32),
        ],
        Stroke::new(1.0_f32, p.hairline),
    );
}

impl App {
    fn ensemble_cadence(&self, pulse: &EnsemblePulse) -> EnsembleCadence {
        let mut seen_invocations: BTreeSet<&str> = BTreeSet::new();
        let mut turn_times: Vec<i64> = Vec::with_capacity(64);
        for ev in self.events.iter().rev().take(900) {
            let inv = s(ev, "invocation");
            if inv.is_empty() {
                continue;
            }
            if seen_invocations.insert(inv) {
                let ts = ev["created"].as_i64().unwrap_or(0);
                if ts > 0 {
                    turn_times.push(ts);
                    if turn_times.len() >= 96 {
                        break;
                    }
                }
            }
        }
        // Fallback for bootstrap/operator-only workspaces before first persona invocation.
        if turn_times.is_empty() {
            for ev in self.events.iter().rev().take(64) {
                let ts = ev["created"].as_i64().unwrap_or(0);
                if ts > 0 {
                    turn_times.push(ts);
                }
            }
        }
        if turn_times.is_empty() {
            return EnsembleCadence {
                bins: [0_u32; CADENCE_BINS],
                peak: 0,
                total_turns: 0,
                window_secs: 0,
                is_live_window: false,
                anchor_end_unix: 0,
            };
        }
        let latest_ts = turn_times.iter().copied().max().unwrap_or(0);
        let oldest_ts = turn_times.iter().copied().min().unwrap_or(latest_ts);
        let now = ai_personas::neural::now();
        let is_live_window = pulse.streaming > 0 || now.saturating_sub(latest_ts).abs() <= 1_800;
        let anchor_end = if is_live_window {
            now.max(latest_ts)
        } else {
            latest_ts
        };
        let span = anchor_end.saturating_sub(oldest_ts);
        let window_secs = if is_live_window {
            let recent_12m = turn_times
                .iter()
                .filter(|&&t| anchor_end.saturating_sub(t) <= 720)
                .count();
            if span <= 720 || recent_12m >= 6 {
                720
            } else if span <= 2_160 {
                2_160
            } else {
                3_600
            }
        } else if span <= 720 {
            span.clamp(120, 720)
        } else if span <= 1_800 {
            1_800
        } else if span <= 3_600 {
            3_600
        } else {
            7_200
        }
        .max(12);

        let window_start = anchor_end - window_secs;
        let mut bins = [0_u32; CADENCE_BINS];
        let mut total_turns = 0_u32;
        for &ts in &turn_times {
            if ts < window_start || ts > anchor_end {
                continue;
            }
            let rel = (ts - window_start).clamp(0, window_secs);
            let idx = ((rel * (CADENCE_BINS as i64)) / window_secs)
                .min((CADENCE_BINS - 1) as i64) as usize;
            bins[idx] = bins[idx].saturating_add(1);
            total_turns = total_turns.saturating_add(1);
        }
        let peak = bins.iter().copied().max().unwrap_or(0);
        EnsembleCadence {
            bins,
            peak,
            total_turns,
            window_secs,
            is_live_window,
            anchor_end_unix: anchor_end,
        }
    }

    fn cached_ensemble_cadence(&mut self, pulse: &EnsemblePulse) -> EnsembleCadence {
        let streaming = pulse.streaming > 0;
        let now_bucket = ai_personas::neural::now() / 15;
        if let Some(cache) = &self.cadence_cache {
            let fresh_time = !cache.cadence.is_live_window || cache.time_bucket == now_bucket;
            if cache.cursor == self.cursor
                && cache.events_len == self.events.len()
                && cache.streaming == streaming
                && fresh_time
            {
                return cache.cadence.clone();
            }
        }
        let cadence = self.ensemble_cadence(pulse);
        self.cadence_cache = Some(CadenceCache {
            cursor: self.cursor,
            events_len: self.events.len(),
            streaming,
            time_bucket: now_bucket,
            cadence: cadence.clone(),
        });
        cadence
    }

    fn ensemble_pulse(&self) -> EnsemblePulse {
        let mut streaming_actors: BTreeSet<String> = BTreeSet::new();
        let mut active_calls = 0usize;
        let mut active_tools = 0usize;
        if let ai_personas::neural::live::RunnerObservation::Observed { workers, .. } =
            &self.runner_observation
        {
            for actor in workers.keys() {
                streaming_actors.insert(actor.clone());
            }
        }
        for call in &self.snapshot.active {
            if matches!(
                call["state"].as_str(),
                Some("dispatched" | "probe_dispatched" | "prepared" | "probe_prepared" | "responded")
            ) {
                let actor = s(call, "actor");
                let work = s(call, "work");
                if !actor.is_empty() && self.runner_observation.has_worker(work, actor) {
                    active_calls += 1;
                    streaming_actors.insert(actor.to_owned());
                }
            }
        }
        for effect in &self.snapshot.active_effects {
            if effect["state"] == "dispatched" {
                let actor = s(effect, "actor");
                let work = s(effect, "work");
                if !actor.is_empty() && self.runner_observation.has_worker(work, actor) {
                    active_tools += 1;
                    streaming_actors.insert(actor.to_owned());
                }
            }
        }
        let open_works: BTreeSet<&str> = self
            .records("work")
            .iter()
            .filter(|w| w["body"]["phase"] == "open")
            .map(|w| s(&w["body"], "id"))
            .filter(|id| !id.is_empty())
            .collect();
        let mut waiting_actors: BTreeSet<String> = BTreeSet::new();
        let mut stopped_actors: BTreeSet<String> = BTreeSet::new();
        let mut ready_actors: BTreeSet<String> = BTreeSet::new();
        let mut current_work_resumable = false;
        let mut first_resumable_work: Option<String> = None;
        for record in self.records("participation") {
            let b = &record["body"];
            let work = s(b, "work");
            if !open_works.contains(work) {
                continue;
            }
            if b["declined"] != false
                || !b["departure"].is_null()
                || !b["closed_by_activity"].is_null()
                || !b["pending_resume"].is_null()
                || b["accepted"] != true
            {
                continue;
            }
            let actor = s(b, "persona");
            if actor.is_empty() || streaming_actors.contains(actor) {
                continue;
            }
            match s(&b["continuation"], "kind") {
                "wait" | "waiting" => {
                    waiting_actors.insert(actor.to_owned());
                    if work == self.work {
                        current_work_resumable = true;
                    } else if first_resumable_work.is_none() {
                        first_resumable_work = Some(work.to_owned());
                    }
                }
                "stop" | "stopped" => {
                    stopped_actors.insert(actor.to_owned());
                    if work == self.work {
                        current_work_resumable = true;
                    } else if first_resumable_work.is_none() {
                        first_resumable_work = Some(work.to_owned());
                    }
                }
                "ready" => {
                    ready_actors.insert(actor.to_owned());
                }
                _ => {}
            }
        }
        let mut paused_scopes: Vec<(String, String, Option<String>)> = Vec::new();
        for control in self
            .records("controls")
            .iter()
            .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
        {
            let scope = s(control, "scope").to_owned();
            let last = &control["last_failed_call"];
            let summary = last["summary"]
                .as_str()
                .map(|t| format!("{scope} · {t}"))
                .unwrap_or_else(|| format!("{scope} · {}", s(control, "reason")));
            let receipt = last["receipt"].as_str().map(str::to_owned);
            paused_scopes.push((scope, summary, receipt));
        }
        let resumable_work = if current_work_resumable && !self.work.is_empty() {
            Some(self.work.clone())
        } else {
            first_resumable_work
        };
        EnsemblePulse {
            streaming: streaming_actors.len(),
            active_calls,
            active_tools,
            paused: paused_scopes.len(),
            waiting: waiting_actors.len(),
            stopped: stopped_actors.len(),
            ready: ready_actors.len(),
            resumable_work,
            has_open_work: !open_works.is_empty(),
            paused_scopes,
        }
    }

    fn unreviewed_deliveries_count(&self) -> usize {
        self.records("deliveries")
            .iter()
            .filter(|d| {
                let href = inbox::handle(d);
                let review = &self.snapshot.status["delivery_reviews"][&href];
                review["decision_count"].as_u64().unwrap_or(0) == 0
                    && review["accepted"].as_bool().is_none()
            })
            .count()
    }

    fn activity_scope_switcher(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let ended = self
            .home_index
            .activity(&self.work)
            .is_some_and(|a| a.phase == "dissolved");
        let label_raw = if self.work.is_empty() {
            "Select activity".to_owned()
        } else {
            home::short_text(self.task_title(), 28)
        };
        let pill_text = if ended {
            format!("{label_raw} (ended) ▼")
        } else {
            format!("{label_raw} ▼")
        };
        let mut selected: Option<String> = None;
        let mut jump_agreements = false;
        let mut jump_roles = false;
        let mut open_requested = false;
        let fill = p.field.lerp_to_gamma(p.header, if dark { 0.45_f32 } else { 0.35_f32 });
        let button_ui = egui::containers::menu::MenuButton::new(
            RichText::new(pill_text).size(12.5_f32).color(p.text),
        )
        .config(
            egui::containers::menu::MenuConfig::new()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
        );
        let scope_hover = format!("Active scope: {}\nClick to switch activity", self.task_title());
        ui.scope(|ui| {
            let v = &mut ui.visuals_mut().widgets;
            v.inactive.weak_bg_fill = fill;
            v.inactive.bg_stroke = Stroke::new(0.85_f32, p.border);
            v.hovered.weak_bg_fill = p.hover;
            v.hovered.bg_stroke = Stroke::new(0.85_f32, p.accent.gamma_multiply(0.65_f32));
            ui.spacing_mut().button_padding = egui::vec2(8.0_f32, 3.0_f32);
            let (resp, _) = button_ui.ui(ui, |ui| {
                ui.set_min_width(280.0_f32);
                ui.set_max_width(360.0_f32);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("ACTIVITIES")
                            .monospace()
                            .size(10.0_f32)
                            .extra_letter_spacing(1.0_f32)
                            .color(p.muted),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small(counted(
                            self.home_index.activities.len() as u64,
                            "activity",
                            "activities",
                        ));
                    });
                });
                ui.add_space(3.0_f32);
                ui.add(
                    egui::TextEdit::singleline(&mut self.activity_filter_text)
                        .hint_text("Filter activities…")
                        .desired_width(f32::INFINITY),
                );
                let query = self.activity_filter_text.trim().to_lowercase();
                ui.add_space(4.0_f32);
                egui::ScrollArea::vertical()
                    .id_salt("ribbon-activity-switcher")
                    .max_height(240.0_f32)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let mut shown = 0usize;
                        for activity in self
                            .home_index
                            .activities
                            .iter()
                            .filter(|a| query.is_empty() || a.title.to_lowercase().contains(&query))
                        {
                            shown += 1;
                            let is_current = activity.id == self.work;
                            let suffix = if activity.phase == "dissolved" {
                                "  ·  ended"
                            } else {
                                ""
                            };
                            let text = format!("{}{suffix}", excerpt(&activity.title, 44));
                            if ui
                                .add_sized(
                                    [ui.available_width(), 26.0_f32],
                                    egui::Button::new(text).selected(is_current).truncate(),
                                )
                                .on_hover_text(&activity.title)
                                .clicked()
                            {
                                selected = Some(activity.id.clone());
                                ui.close_kind(egui::UiKind::Menu);
                            }
                        }
                        if shown == 0 {
                            ui.weak("No matching activities.");
                        }
                    });
                if !self.work.is_empty() {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Agreement book").clicked() {
                            jump_agreements = true;
                            ui.close_kind(egui::UiKind::Menu);
                        }
                        if ui.small_button("Responsibility board").clicked() {
                            jump_roles = true;
                            ui.close_kind(egui::UiKind::Menu);
                        }
                        if ui.small_button("Requested…").clicked() {
                            open_requested = true;
                            ui.close_kind(egui::UiKind::Menu);
                        }
                    });
                }
            });
            resp.on_hover_text(scope_hover);
        });
        if let Some(id) = selected {
            if matches!(
                self.layout.editor,
                Editor::Inbox | Editor::Delivery | Editor::Responsibilities
            ) {
                self.open_home_activity(&id);
            } else {
                self.select_activity(&id);
            }
        }
        if jump_agreements {
            self.show_agreements(None);
        } else if jump_roles {
            self.layout.editor = Editor::Responsibilities;
        } else if open_requested {
            self.requested_activities
                .open(ui.ctx(), &self.root, &self.work, self.cursor);
        }
    }

    fn ribbon_heartbeat_and_actions(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let pulse = self.ensemble_pulse();

        // 1. Primary 1-click Wake / Resume / Run pill (right-most in this group under RTL).
        let mut enable_scope: Option<String> = None;
        let mut open_inbox_triage = false;
        let mut open_receipt: Option<String> = None;
        let mut trigger_resume_all: Option<String> = None;
        let mut start_workspace_run = false;

        if pulse.paused > 0 {
            let raw_coral = Color32::from_rgb(237, 133, 130);
            let coral_tint = p.ink(raw_coral);
            let fill = coral_tint.gamma_multiply(if dark { 0.14_f32 } else { 0.10_f32 });
            let coral = p.ink_on(raw_coral, fill);
            if pulse.paused == 1 {
                let (scope, summary, _) = &pulse.paused_scopes[0];
                let btn_label = scope
                    .strip_prefix("persona:")
                    .map(|id| format!("Resume {}", self.label(id)))
                    .unwrap_or_else(|| "Resume paused".to_owned());
                let btn = egui::Button::new(
                    RichText::new(btn_label).size(12.0_f32).strong().color(coral),
                )
                .fill(fill)
                .stroke(Stroke::new(0.9_f32, coral_tint.gamma_multiply(0.55_f32)))
                .corner_radius(6)
                .small()
                .wrap_mode(egui::TextWrapMode::Extend);
                if ui
                    .add_enabled(!self.busy, btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{summary}\nClick to re-enable scheduling"))
                    .clicked()
                {
                    enable_scope = Some(scope.clone());
                }
            } else {
                ui.scope(|ui| {
                    let v = &mut ui.visuals_mut().widgets;
                    v.inactive.weak_bg_fill = fill;
                    v.inactive.bg_stroke =
                        Stroke::new(0.9_f32, coral_tint.gamma_multiply(0.55_f32));
                    v.inactive.fg_stroke.color = coral;
                    ui.spacing_mut().button_padding = egui::vec2(8.0_f32, 3.0_f32);
                    ui.menu_button(
                        RichText::new(format!("Resume ({}) ▼", pulse.paused))
                            .size(12.0_f32)
                            .strong()
                            .color(coral),
                        |ui| {
                            ui.set_min_width(240.0_f32);
                            if ui.button("Open Needs you triage…").clicked() {
                                open_inbox_triage = true;
                                ui.close_kind(egui::UiKind::Menu);
                            }
                            ui.separator();
                            for (scope, summary, receipt) in &pulse.paused_scopes {
                                ui.horizontal(|ui| {
                                    let name = scope
                                        .strip_prefix("persona:")
                                        .map(|id| format!("Enable {}", self.label(id)))
                                        .unwrap_or_else(|| format!("Enable {scope}"));
                                    if ui
                                        .add_enabled(!self.busy, egui::Button::new(name).small())
                                        .on_hover_text(summary)
                                        .clicked()
                                    {
                                        enable_scope = Some(scope.clone());
                                        ui.close_kind(egui::UiKind::Menu);
                                    }
                                    if let Some(r) = receipt {
                                        if ui.small_button("Receipt").on_hover_text(r).clicked() {
                                            open_receipt = Some(r.clone());
                                            ui.close_kind(egui::UiKind::Menu);
                                        }
                                    }
                                });
                            }
                        },
                    );
                });
            }
        } else if let Some(res_work) = pulse.resumable_work.clone() {
            let amber_tint = p.ink(p.amber);
            let fill = amber_tint.gamma_multiply(if dark { 0.13_f32 } else { 0.10_f32 });
            let amber = p.ink_on(p.amber, fill);
            let label = if pulse.waiting > 0 {
                "Wake / Resume"
            } else {
                "Resume"
            };
            let btn = egui::Button::new(RichText::new(label).size(12.0_f32).strong().color(amber))
                .fill(fill)
                .stroke(Stroke::new(0.9_f32, amber_tint.gamma_multiply(0.55_f32)))
                .corner_radius(6)
                .small()
                .wrap_mode(egui::TextWrapMode::Extend);
            let enabled = !self.busy && self.dialog.is_none();
            if ui
                .add_enabled(enabled, btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(
                    "Review waiting or stopped personas and request fresh decisions (Wake / Resume All)",
                )
                .clicked()
            {
                trigger_resume_all = Some(res_work);
            }
        } else if self.can_start_run() && pulse.ready > 0 {
            let teal_tint = p.ink(TEAL);
            let fill = teal_tint.gamma_multiply(if dark { 0.13_f32 } else { 0.10_f32 });
            let teal = p.ink_on(TEAL, fill);
            let btn = egui::Button::new(RichText::new("Run").size(12.0_f32).strong().color(teal))
                .fill(fill)
                .stroke(Stroke::new(0.9_f32, teal_tint.gamma_multiply(0.50_f32)))
                .corner_radius(6)
                .small()
                .wrap_mode(egui::TextWrapMode::Extend);
            if ui
                .add(btn)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Start following and scheduling eligible workspace work")
                .clicked()
            {
                start_workspace_run = true;
            }
        }

        // 2. Painted Live Ensemble Heartbeat Capsule.
        let (capsule_text, tone, pulsing, hollow_beacon) = if pulse.streaming > 0 {
            let text = if pulse.active_tools > 0 {
                format!(
                    "Streaming · {} active · {} tool",
                    pulse.streaming, pulse.active_tools
                )
            } else {
                format!("Streaming · {} active", pulse.streaming)
            };
            (text, TEAL, true, false)
        } else if pulse.paused > 0 {
            (
                format!("Paused · {} blocked", pulse.paused),
                Color32::from_rgb(237, 133, 130),
                false,
                false,
            )
        } else if pulse.waiting > 0 {
            (
                format!("Quiescent · {} waiting", pulse.waiting),
                p.amber,
                false,
                true,
            )
        } else if pulse.ready > 0 {
            (format!("Ready · {}", pulse.ready), TEAL, false, false)
        } else if self.running {
            ("Starting…".to_owned(), p.amber, true, false)
        } else if pulse.stopped > 0 && pulse.has_open_work {
            (
                format!("Stopped · {}", pulse.stopped),
                p.muted,
                false,
                true,
            )
        } else {
            ("Connected".to_owned(), p.muted, false, false)
        };

        let bg = if tone == p.muted {
            p.field
        } else {
            p.panel
                .lerp_to_gamma(tone, if dark { 0.11_f32 } else { 0.08_f32 })
        };
        let ink = p.ink_on(tone, bg);
        let cadence = self.cached_ensemble_cadence(&pulse);
        let text_galley = ui.painter().layout_no_wrap(
            capsule_text,
            FontId::monospace(10.8_f32),
            ink,
        );
        let text_w = text_galley.size().x;
        let wave_w = 42.0_f32;
        let base_capsule_w = text_w + 28.0_f32;
        let full_capsule_w = base_capsule_w + wave_w + 11.0_f32;
        let show_waveform = ui.available_width() >= full_capsule_w + 6.0_f32;
        let capsule_w = if show_waveform {
            full_capsule_w
        } else {
            base_capsule_w
        };
        let capsule_h = 22.0_f32;
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(capsule_w, capsule_h), egui::Sense::hover());
        let border = if tone == p.muted {
            p.border
        } else {
            ink.gamma_multiply(if dark { 0.42_f32 } else { 0.34_f32 })
        };
        ui.painter().rect_filled(rect, 11, bg);
        ui.painter()
            .rect_stroke(rect, 11, Stroke::new(0.85_f32, border), egui::StrokeKind::Inside);

        let beacon = egui::pos2(rect.left() + 11.0_f32, rect.center().y);
        let mut pulse_phase = 0.0_f32;
        if pulsing {
            // Calm breathing pulse ONLY while genuinely streaming (strict 0Hz when static).
            pulse_phase = ((ui.input(|i| i.time) * 2.4_f64).sin() as f32) * 0.5_f32 + 0.5_f32;
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
            ui.painter().circle_filled(
                beacon,
                4.2_f32 + 1.8_f32 * pulse_phase,
                ink.gamma_multiply(0.16_f32 + 0.16_f32 * pulse_phase),
            );
            ui.painter().circle_filled(beacon, 3.0_f32, ink);
        } else if hollow_beacon {
            ui.painter()
                .circle_stroke(beacon, 3.0_f32, Stroke::new(1.3_f32, ink));
        } else {
            ui.painter().circle_filled(beacon, 3.0_f32, ink);
        }
        let text_left = rect.left() + 19.0_f32;
        ui.painter().galley(
            egui::pos2(
                text_left,
                rect.center().y - text_galley.size().y * 0.5_f32,
            ),
            text_galley,
            ink,
        );

        if show_waveform {
            let sep_x = text_left + text_w + 6.5_f32;
            ui.painter().line_segment(
                [
                    egui::pos2(sep_x, rect.top() + 5.0_f32),
                    egui::pos2(sep_x, rect.bottom() - 5.0_f32),
                ],
                Stroke::new(0.85_f32, p.hairline),
            );
            let wave_rect = egui::Rect::from_min_size(
                egui::pos2(sep_x + 4.5_f32, rect.center().y - 7.0_f32),
                egui::vec2(wave_w, 14.0_f32),
            );
            paint_heartbeat_waveform(
                ui.painter(),
                wave_rect,
                &cadence,
                ink,
                p,
                dark,
                pulsing,
                pulse_phase,
            );
        }

        let cadence_note = if cadence.total_turns > 0 && cadence.window_secs > 0 {
            let win_label = cadence_window_label(cadence.window_secs);
            let per_min = (cadence.total_turns as f64) / ((cadence.window_secs as f64) / 60.0_f64);
            if cadence.is_live_window {
                format!(
                    "Recent turn cadence: {} / {} (peak {}/bin · {:.1}/min)",
                    counted(u64::from(cadence.total_turns), "turn", "turns"),
                    win_label,
                    cadence.peak,
                    per_min,
                )
            } else {
                let end_stamp = time_label(cadence.anchor_end_unix);
                let hhmm = end_stamp.get(..5).unwrap_or(end_stamp.as_str());
                format!(
                    "Last session cadence: {} / {} ending {hhmm} UTC (peak {}/bin)",
                    counted(u64::from(cadence.total_turns), "turn", "turns"),
                    win_label,
                    cadence.peak,
                )
            }
        } else {
            "Turn cadence: no recorded turns yet".to_owned()
        };

        let runner_note = self.runner_status_text();
        let hover = format!(
            "Live Ensemble Heartbeat\n{runner_note}\n{cadence_note}\nStreaming: {} (calls {}, tools {})\nWaiting: {} · Ready: {} · Stopped: {} · Paused: {}",
            pulse.streaming,
            pulse.active_calls,
            pulse.active_tools,
            pulse.waiting,
            pulse.ready,
            pulse.stopped,
            pulse.paused,
        );
        resp.on_hover_text(hover);

        if open_inbox_triage {
            self.layout.editor = Editor::Inbox;
            self.inbox.active_list();
        }
        if let Some(receipt) = open_receipt {
            self.open_resource(ctx, receipt);
        }
        if let Some(scope) = enable_scope {
            self.command(
                ctx,
                Command::Control {
                    reason: format!("Operator enabled scheduling for {scope} from Studio header"),
                    scope,
                    state: "running".into(),
                },
            );
        } else if let Some(res_work) = trigger_resume_all {
            if self.work != res_work {
                self.select_activity(&res_work);
            }
            self.review_resume_all();
        } else if start_workspace_run {
            self.start_follow(ctx, None);
        }
    }

    pub(super) fn header(&mut self, ctx: &egui::Context) {
        let p = theme::Palette::new(self.layout.dark);
        let tight = ctx.content_rect().width() < 340.0_f32;
        let short_toolbar = tight && ctx.content_rect().height() < 260.0_f32;
        let workspace = self.layout.editor.is_workspace_view();
        if self.wide_navigation(ctx) {
            let topbar = egui::TopBottomPanel::top("studio-topbar")
                .min_height(38.0_f32)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(p.panel)
                        .inner_margin(egui::Margin::symmetric(14, 5)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        let parent = workspace_display_name(&self.root);
                        let crumb_w = if workspace {
                            (ui.available_width() * 0.22_f32).clamp(140.0_f32, 235.0_f32)
                        } else {
                            (ui.available_width() * 0.19_f32).clamp(132.0_f32, 204.0_f32)
                        };
                        ui.allocate_ui(egui::vec2(crumb_w, 26.0_f32), |ui| {
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                design::breadcrumb(ui, &parent, self.editor_name());
                            });
                        });
                        if !workspace && !self.home_index.activities.is_empty() {
                            ribbon_divider(ui, p);
                            self.activity_scope_switcher(ui);
                        }
                        if !workspace {
                            let ended = self
                                .home_index
                                .activity(&self.work)
                                .is_some_and(|a| a.phase == "dissolved");
                            ribbon_divider(ui, p);
                            ui.add_enabled_ui(!self.work.is_empty(), |ui| {
                                ui.menu_button("Participate", |ui| {
                                    self.activity_participation_options(ui, ended);
                                });
                            });
                            ui.menu_button("Run", |ui| {
                                self.activity_run_options(ui, ctx);
                            });
                            if theme::icon_button(ui, Icon::People, "Toggle inspector").clicked() {
                                if ctx.content_rect().width() > 1100.0_f32 {
                                    self.layout.inspector = !self.layout.inspector;
                                } else {
                                    self.inspector_window = !self.inspector_window;
                                }
                            }
                        }
                        design::action_at_right(ui, |ui| {
                            // Inside right_to_left: Find… (rightmost), + New, Settings gear (left of + New),
                            // Theme pill, Wake/Resume pill, Live Heartbeat capsule.
                            self.header_actions(ui, ctx, false, false);
                            let theme_label = if self.layout.dark { "Graphite" } else { "Paper" };
                            let theme_btn = egui::Button::new(
                                RichText::new(theme_label)
                                    .monospace()
                                    .size(10.8_f32)
                                    .color(p.muted),
                            )
                            .fill(p.field)
                            .stroke(Stroke::new(0.8_f32, p.border))
                            .corner_radius(6)
                            .small()
                            .wrap_mode(egui::TextWrapMode::Extend);
                            if ui
                                .add(theme_btn)
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(if self.layout.dark {
                                    "Switch appearance to Paper (light)"
                                } else {
                                    "Switch appearance to Graphite (dark)"
                                })
                                .clicked()
                            {
                                self.layout.dark = !self.layout.dark;
                                theme::apply(ctx, self.layout.dark, self.layout.scale);
                                self.save_layout();
                            }
                            if !self.snapshot.status.is_null() {
                                ribbon_divider(ui, p);
                                self.ribbon_heartbeat_and_actions(ui, ctx);
                            }
                        });
                    });
                });
            let r = topbar.response.rect;
            ctx.layer_painter(topbar.response.layer_id).line_segment(
                [egui::pos2(r.left(), r.bottom() - 0.5_f32), egui::pos2(r.right(), r.bottom() - 0.5_f32)],
                Stroke::new(1.0_f32, p.border),
            );
            // Only show a slim notice strip when an explicit transient error or notice exists.
            // Paused controls are surfaced directly inside the 38px Top Ribbon (zero stolen vertical space).
            if self.error.is_some() || !self.notice.is_empty() {
                egui::TopBottomPanel::top("studio-notice")
                    .frame(
                        egui::Frame::new()
                            .fill(p.header)
                            .inner_margin(egui::Margin::symmetric(14, 3)),
                    )
                    .show(ctx, |ui| {
                        if let Some(error) = self.error.clone() {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(ui.visuals().error_fg_color, error);
                                if ui.small_button("Dismiss").clicked() {
                                    self.error = None;
                                }
                            });
                        }
                        if !self.notice.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(p.ink(TEAL), &self.notice);
                                if ui.small_button("×").clicked() {
                                    self.notice.clear();
                                }
                            });
                        }
                    });
            }
            return;
        } else {
        egui::TopBottomPanel::top("studio-menu")
            .frame(egui::Frame::new().fill(p.field).inner_margin(if tight {
                egui::Margin::symmetric(5, 5)
            } else {
                egui::Margin::symmetric(14, 9)
            }))
            .show(ctx, |ui| {
                let width = ui.available_width();
                if tight {
                    ui.spacing_mut().item_spacing.x = 4.0_f32;
                    ui.spacing_mut().button_padding.x = 5.0_f32;
                }
                ui.horizontal_wrapped(|ui| {
                    if theme::icon_button(ui, Icon::Workspaces, "Open workspace library").clicked()
                    {
                        self.open_library();
                    }
                    let paused = self.paused_control_count();
                    let requests = self.home_index.requests.len();
                    let waiting = requests + paused;
                    let inbox_label = if waiting == 0 {
                        "Needs you".to_owned()
                    } else {
                        format!("Needs you · {waiting}")
                    };
                    let deliv_count = self.home_index.deliveries.len();
                    let deliv_label = if deliv_count == 0 {
                        "Deliveries".to_owned()
                    } else {
                        format!("Deliveries · {deliv_count}")
                    };
                    let pages = [
                        (Editor::Home, "Overview"),
                        (Editor::Studio, "Activity"),
                        (Editor::Deliveries, deliv_label.as_str()),
                        (Editor::People, "Personas"),
                        (Editor::Inbox, inbox_label.as_str()),
                        (Editor::Conversations, "Conversations"),
                        (Editor::Artifacts, "Artifacts"),
                        (Editor::Character, "Character Lab"),
                        (Editor::Atlas, "Character Atlas"),
                        (Editor::Usage, "Usage"),
                    ];
                    let active = match self.layout.editor {
                        Editor::Responsibilities | Editor::Agreements => Editor::Studio,
                        Editor::Delivery => Editor::Deliveries,
                        other => other,
                    };
                    let current = match self.layout.editor {
                        Editor::Responsibilities => "Responsibility board",
                        Editor::Agreements => "Agreement book",
                        Editor::Delivery => "Delivery",
                        _ => pages.iter().find(|(page, _)| *page == active).unwrap().1,
                    };
                    let short = match self.layout.editor {
                        Editor::Responsibilities => "Duties",
                        Editor::Agreements => "Agreements",
                        Editor::Character => "Character",
                        Editor::Atlas => "Atlas",
                        Editor::Inbox => "Needs you",
                        _ => current,
                    };
                    let selector = format!("{} ↓", if short_toolbar { short } else { current });
                    let show_request = waiting > 0 && active != Editor::Inbox && !short_toolbar;
                    let request_label = if tight {
                        if paused > 0 && requests == 0 {
                            format!("{waiting} paused")
                        } else if paused > 0 {
                            format!("Needs you · {waiting}")
                        } else {
                            counted(waiting as u64, "request", "requests")
                        }
                    } else {
                        inbox_label.clone()
                    };
                    let wordmark = RichText::new("Persona Studio").size(16.0_f32).strong().color(p.text);
                    let measure = |text: egui::WidgetText, style| {
                        text.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style)
                            .size()
                            .x
                            .ceil()
                    };
                    let gap = ui.spacing().item_spacing.x;
                    let padding = 2.0_f32 * ui.spacing().button_padding.x;
                    let button_width =
                        |text: &str| measure(text.into(), egui::TextStyle::Button) + padding;
                    let brand_width = measure(wordmark.clone().into(), egui::TextStyle::Body)
                        + gap;
                    let actions_width = (if tight { 28.0_f32 } else { button_width("Find…") })
                        + button_width("+ New")
                        + 28.0_f32
                        + 2.0_f32 * gap;
                    let tab_width: f32 =
                        pages.iter().map(|(_, name)| button_width(name) + gap).sum();
                    let selector_width = button_width(&selector);
                    let request_width = button_width(&request_label);
                    let compact_width = selector_width
                        + gap
                        + if show_request {
                            request_width + gap
                        } else {
                            0.0_f32
                        };
                    let remaining = ui.available_size_before_wrap().x;
                    let request_first =
                        show_request && selector_width > remaining && request_width <= remaining;
                    let tabs = brand_width + tab_width + actions_width <= remaining;
                    if tabs || brand_width + compact_width + actions_width <= remaining {
                        ui.label(wordmark);
                    }
                    let mut go_to = None;
                    if tabs {
                        for (page, name) in pages {
                            if ui.selectable_label(active == page, name).clicked() {
                                go_to = Some(page);
                            }
                        }
                    } else {
                        let request_button = |ui: &mut Ui| {
                            ui.button(&request_label)
                                .on_hover_text(&inbox_label)
                                .clicked()
                        };
                        if request_first && request_button(ui) {
                            go_to = Some(Editor::Inbox);
                        }
                        let page_menu = ui.menu_button(&selector, |ui| {
                            ui.set_max_width((width - 10.0_f32).clamp(1.0_f32, 180.0_f32));
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                for (page, name) in pages {
                                    if ui.selectable_label(active == page, name).clicked() {
                                        go_to = Some(page);
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                if ui.button("File viewer").clicked() {
                                    file_desk::request(ctx, false);
                                    ui.close();
                                }
                                self.ensemble_shortcuts(ui, true);
                            });
                        })
                        .response;
                        if !self.workspace_find.open {
                            page_menu.on_hover_text(if width < 180.0_f32 {
                                "Pages"
                            } else {
                                "Choose a Studio page"
                            });
                        }
                        if show_request && !request_first && request_button(ui) {
                            go_to = Some(Editor::Inbox);
                        }
                    }
                    if let Some(page) = go_to {
                        self.layout.editor = page;
                        if page == Editor::Inbox {
                            self.inbox.active_list();
                        }
                    }
                    if short_toolbar {
                        ui.menu_button("More", |ui| {
                            self.header_actions(ui, ctx, false, true);
                        })
                        .response
                        .on_hover_text("Find, create and configure");
                    } else {
                        let remaining = ui.available_size_before_wrap().x;
                        if actions_width <= remaining {
                            ui.add_space(remaining - actions_width);
                        } else {
                            ui.end_row();
                        }
                        self.header_actions(ui, ctx, tight, false);
                    }
                });
            });
        }
        let compact = Self::constrained_activity_layout(ctx);
        if workspace && (compact || !self.has_workspace_notices()) {
            return;
        }
        egui::TopBottomPanel::top("studio-context")
            .frame(egui::Frame::new().fill(p.header).inner_margin(if compact {
                egui::Margin::symmetric(5, 2)
            } else {
                egui::Margin::symmetric(14, 5)
            }))
            .show(ctx, |ui| {
                if !workspace {
                    let ended = self
                        .home_index
                        .activity(&self.work)
                        .is_some_and(|a| a.phase == "dissolved");
                    let mut inspector = false;
                    if compact {
                        let screen = ctx.content_rect().size();
                        ui.horizontal(|ui| {
                            let menu = egui::containers::menu::MenuButton::new("Activity tools")
                                .config(
                                    egui::containers::menu::MenuConfig::new().close_behavior(
                                        egui::PopupCloseBehavior::CloseOnClickOutside,
                                    ),
                                );
                            let (response, _) = menu.ui(ui, |ui| {
                                ui.set_max_width((screen.x - 16.0_f32).clamp(1.0_f32, 300.0_f32));
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                egui::ScrollArea::vertical()
                                    .id_salt("activity-tools")
                                    .max_height((screen.y - 18.0_f32).max(1.0_f32))
                                    .show(ui, |ui| {
                                        ui.with_layout(
                                            egui::Layout::top_down(egui::Align::Min),
                                            |ui| {
                                                self.context_title(ui, ended, true);
                                                ui.separator();
                                                ui.add_enabled_ui(!self.work.is_empty(), |ui| {
                                                    egui::CollapsingHeader::new("Participate")
                                                        .show_unindented(ui, |ui| {
                                                            self.activity_participation_options(
                                                                ui, ended,
                                                            );
                                                        });
                                                });
                                                egui::CollapsingHeader::new("Run controls")
                                                    .show_unindented(ui, |ui| {
                                                        self.activity_run_options(ui, ctx);
                                                    });
                                                if ui.button("Inspector").clicked() {
                                                    inspector = true;
                                                    ui.close_kind(egui::UiKind::Menu);
                                                }
                                            },
                                        );
                                    });
                            });
                            response.on_hover_text(self.task_title());
                            if ui.available_width() > 70.0_f32 {
                                ui.add(egui::Label::new(self.task_title()).truncate())
                                    .on_hover_text(self.task_title());
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if !self.home_index.activities.is_empty() {
                                self.activity_scope_switcher(ui);
                            } else {
                                self.context_title(ui, ended, false);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.menu_button("Run", |ui| {
                                    self.activity_run_options(ui, ctx)
                                });
                                ui.add_enabled_ui(!self.work.is_empty(), |ui| {
                                    ui.menu_button("Participate", |ui| {
                                        self.activity_participation_options(ui, ended)
                                    });
                                });
                                inspector =
                                    theme::icon_button(ui, Icon::People, "Toggle inspector")
                                        .clicked();
                                if !self.snapshot.status.is_null() {
                                    self.ribbon_heartbeat_and_actions(ui, ctx);
                                }
                            });
                        });
                    }
                    if inspector {
                        if ctx.content_rect().width() > 1100.0_f32 {
                            self.layout.inspector = !self.layout.inspector;
                        } else {
                            self.inspector_window = !self.inspector_window;
                        }
                    }
                }
                if !compact {
                    self.workspace_notices(ui);
                }
            });
    }

    pub(super) fn wide_navigation(&self, ctx: &egui::Context) -> bool {
        ctx.content_rect().width() >= 1180.0_f32
    }

    fn editor_name(&self) -> &'static str {
        match self.layout.editor {
            Editor::Home => "Overview", Editor::Studio => "Activity", Editor::Deliveries => "Deliveries",
            Editor::Delivery => "Delivery",
            Editor::People => "Personas", Editor::Inbox => "Needs you", Editor::Conversations => "Conversations",
            Editor::Artifacts => "Artifacts", Editor::Character => "Character Lab", Editor::Atlas => "Character Atlas",
            Editor::Usage => "Usage", Editor::Responsibilities => "Responsibility board", Editor::Agreements => "Agreement book",
        }
    }

    fn paused_control_count(&self) -> usize {
        self.records("controls")
            .iter()
            .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
            .count()
    }

    pub(super) fn navigation_rail(&mut self, ctx: &egui::Context) {
        let operator = self.operator.clone();
        design::rail(ctx, "workspace-rail", &operator, "Workspace operator", |ui| {
            design::rail_group(ui, "Studio");
            if design::rail_link(ui, Icon::Folder, "Workspace library", false).clicked() {
                self.open_library();
            }
            let paused = self.paused_control_count();
            let requests = self.home_index.requests.len();
            let urgent = requests + paused;
            let unreviewed = self.unreviewed_deliveries_count();
            let inbox = if urgent == 0 {
                "Needs you".into()
            } else {
                format!("Needs you  ·  {urgent}")
            };
            let inbox_hover = match (urgent, unreviewed) {
                (0, 0) => "No paused personas, open operator requests, or unreviewed deliveries"
                    .to_owned(),
                (0, r) => format!(
                    "No urgent blockers · {} awaiting review",
                    counted(r as u64, "delivery", "deliveries")
                ),
                (u, 0) => format!(
                    "{} action required ({} paused · {})",
                    u,
                    paused,
                    counted(requests as u64, "open request", "open requests")
                ),
                (u, r) => format!(
                    "{} action required ({} paused · {})\n+ {} awaiting review",
                    u,
                    paused,
                    counted(requests as u64, "open request", "open requests"),
                    counted(r as u64, "delivery", "deliveries")
                ),
            };
            let deliv = self.home_index.deliveries.len();
            let deliveries = if deliv == 0 {
                "Deliveries".into()
            } else {
                format!("Deliveries  ·  {deliv}")
            };
            for (group, pages) in [
                (
                    "Workspace",
                    &[
                        (Editor::Home, Icon::Workspaces, "Overview"),
                        (Editor::Deliveries, Icon::Files, deliveries.as_str()),
                        (Editor::People, Icon::People, "Personas"),
                        (Editor::Studio, Icon::Activity, "Activity"),
                        (Editor::Conversations, Icon::Conversation, "Conversations"),
                        (Editor::Inbox, Icon::Questions, inbox.as_str()),
                    ][..],
                ),
                (
                    "Explore",
                    &[
                        (Editor::Artifacts, Icon::Folder, "Artifacts"),
                        (Editor::Character, Icon::Settings, "Character Lab"),
                        (Editor::Atlas, Icon::Map, "Character Atlas"),
                        (Editor::Usage, Icon::Sessions, "Usage"),
                    ][..],
                ),
            ] {
                design::rail_group(ui, group);
                for &(page, icon, label) in pages {
                    let selected = self.layout.editor == page
                        || (page == Editor::Studio
                            && matches!(
                                self.layout.editor,
                                Editor::Responsibilities | Editor::Agreements
                            ))
                        || (page == Editor::Deliveries && self.layout.editor == Editor::Delivery);
                    let mut resp = design::rail_link(ui, icon, label, selected);
                    if page == Editor::Inbox {
                        resp = resp.on_hover_text(&inbox_hover);
                    }
                    if resp.clicked() {
                        self.layout.editor = page;
                        if page == Editor::Inbox {
                            self.inbox.active_list();
                        }
                    }
                }
            }
            if design::rail_link(ui, Icon::Files, "File viewer", false).clicked() {
                file_desk::request(ctx, false);
            }
            self.ensemble_shortcuts(ui, false);
        });
    }

    fn open_library(&mut self) {
        if self.running {
            if let Err(error) = operator_desk::open_window(None, &self.operator) {
                self.error = Some(error.to_string());
            }
        } else if !self.busy {
            self.show_library = true;
        }
    }

    fn header_actions(&mut self, ui: &mut Ui, ctx: &egui::Context, tight: bool, in_menu: bool) {
        let find = if tight {
            theme::icon_button(ui, Icon::Search, &self.find_hint(ctx))
        } else {
            ui.button("Find…").on_hover_text(self.find_hint(ctx))
        };
        if find.clicked() {
            self.open_workspace_find(ctx);
            if in_menu {
                ui.close();
            }
        }
        ui.menu_button("+ New", |ui| {
            for (social, label) in [(false, "Task"), (true, "Social conversation")] {
                if ui.button(label).clicked() {
                    self.dialog = Some(Dialog::activity(social));
                    ui.close();
                }
            }
            if ui.button("File viewer…").clicked() { file_desk::request(ctx, false); ui.close(); }
            if ui.button("Persona").clicked() {
                self.dialog = Some(Dialog::persona(&self.persona));
                ui.close();
            }
            ui.separator();
            if ui.button("Operator desk…").clicked() {
                self.operator_desk.open();
                ui.close();
            }
        });
        let settings = if in_menu {
            ui.button("Settings")
        } else {
            theme::icon_button(ui, Icon::Settings, "Workspace settings")
        };
        if settings.clicked() {
            if in_menu {
                ui.close();
            }
            self.open_workspace_settings();
        }
    }

    pub(super) fn constrained_activity_layout(ctx: &egui::Context) -> bool {
        let size = ctx.content_rect().size();
        size.x < 320.0_f32 || (size.x < 720.0_f32 && size.y < 360.0_f32)
    }

    fn activity_run_options(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        self.finish_run_button(ui);
        if self
            .records("controls")
            .iter()
            .any(|c| c["scope"] == "admission" && c["state"] != "running")
            && ui
                .add_enabled(!self.busy, egui::Button::new("Enable new calls"))
                .clicked()
        {
            self.command(
                ctx,
                Command::Control {
                    scope: "admission".into(),
                    state: "running".into(),
                    reason: "User enabled new calls from Studio".into(),
                },
            );
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui
            .add_enabled(!self.busy, egui::Button::new("Enable scheduling"))
            .clicked()
        {
            self.command(
                ctx,
                Command::Control {
                    scope: "global".into(),
                    state: "running".into(),
                    reason: "User enabled scheduling from desktop".into(),
                },
            );
            ui.close_kind(egui::UiKind::Menu);
        }
        if !self.work.is_empty()
            && ui
                .add_enabled(
                    self.can_start_run(),
                    egui::Button::new("Run once until waiting"),
                )
                .clicked()
        {
            self.command(
                ctx,
                Command::Run {
                    watch: false,
                    work: None,
                    persona: None,
                    from_activity: Some(self.work.clone()),
                },
            );
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui
            .add_enabled(
                self.can_start_run(),
                egui::Button::new("Continue all eligible work"),
            )
            .clicked()
        {
            self.command(
                ctx,
                Command::Run {
                    watch: false,
                    work: None,
                    persona: None,
                    from_activity: None,
                },
            );
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui
            .add_enabled(!self.busy, egui::Button::new("Pause all work"))
            .clicked()
        {
            self.command(
                ctx,
                Command::Control {
                    scope: "global".into(),
                    state: "paused".into(),
                    reason: "User paused the desktop workspace".into(),
                },
            );
            ui.close_kind(egui::UiKind::Menu);
        }
        ui.weak("Explicitly stopped participants stay stopped until resumed.");
        for (scope, label) in [
            (format!("work:{}", self.work), "This activity"),
            (
                format!("persona:{}", self.persona),
                "Selected persona across activities",
            ),
        ] {
            if scope.ends_with(':') {
                continue;
            }
            ui.separator();
            ui.small(label);
            ui.horizontal_wrapped(|ui| {
                for (state, action) in [
                    ("running", "Enable"),
                    ("paused", "Pause"),
                    ("canceled", "Cancel"),
                ] {
                    if ui
                        .add_enabled(!self.busy, egui::Button::new(action))
                        .clicked()
                    {
                        self.command(
                            ctx,
                            Command::Control {
                                scope: scope.clone(),
                                state: state.into(),
                                reason: format!(
                                    "Operator selected {action} for {scope} in the desktop"
                                ),
                            },
                        );
                        ui.close_kind(egui::UiKind::Menu);
                    }
                }
            });
        }
    }

    fn activity_participation_options(&mut self, ui: &mut Ui, ended: bool) {
        if ui.button("Agreement book").clicked() {
            self.show_agreements(None);
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui.button("Responsibility board").clicked() {
            self.layout.editor = Editor::Responsibilities;
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui.button("Requested activities").clicked() {
            self.requested_activities
                .open(ui.ctx(), &self.root, &self.work, self.cursor);
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui.button("Write message").clicked() {
            self.dialog = Some(self.participation_dialog(dialogs::Action::Message));
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui.add_enabled(!ended, egui::Button::new("Amend brief")).clicked() {
            self.amend_brief();
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui.add_enabled(!ended, egui::Button::new("Invite a persona")).clicked() {
            self.dialog = Some(self.participation_dialog(dialogs::Action::Invite));
            ui.close_kind(egui::UiKind::Menu);
        }
        if self.resume_all_button(ui) {
            self.review_resume_all();
            ui.close_kind(egui::UiKind::Menu);
        }
        if ui.add_enabled(!ended && !self.busy && self.dialog.is_none(), egui::Button::new("Resume participant")).clicked() {
            self.dialog = Some(self.resume_dialog());
            ui.close_kind(egui::UiKind::Menu);
        }
    }

    fn has_workspace_notices(&self) -> bool {
        self.error.is_some()
            || !self.notice.is_empty()
            || self
                .records("controls")
                .iter()
                .any(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
    }

    fn workspace_notices(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        let mut enable = None;
        let mut receipt = None;
        for control in self
            .records("controls")
            .iter()
            .filter(|c| c["state"] != "running" && !s(c, "scope").starts_with("job:"))
        {
            let scope = s(control, "scope");
            ui.horizontal_wrapped(|ui| {
                if let Some(id) = scope.strip_prefix("persona:").filter(|_| control["state"] == "paused") {
                    if ui.add_enabled(!self.busy, egui::Button::new(format!("Enable {}", self.label(id))).small())
                        .on_hover_text("Allow this persona’s eligible work to be scheduled again.").clicked() {
                        enable = Some(scope.to_owned());
                    }
                }
                let last = &control["last_failed_call"];
                if let Some(summary) = last["summary"].as_str() {
                    ui.colored_label(p.ink(theme::ACCENT), format!("Scheduling paused · Last call: {summary}"))
                        .on_hover_text(s(control, "reason"));
                } else {
                    ui.colored_label(p.ink(theme::ACCENT), format!("{scope} · {} — {}", s(control, "state"), s(control, "reason")));
                }
                if let Some(reference) = last["receipt"].as_str() {
                    if ui.small_button("Receipt").on_hover_text(reference).clicked() {
                        receipt = Some(reference.to_owned());
                    }
                }
            });
        }
        if let Some(reference) = receipt {
            self.open_resource(ui.ctx(), reference);
        }
        if let Some(scope) = enable {
            self.command(ui.ctx(), Command::Control { reason: format!("Operator enabled scheduling for {scope} in Studio"), scope, state: "running".into() });
        }
        if let Some(error) = self.error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui.small_button("Dismiss").clicked() {
                    self.error = None;
                }
            });
        }
        if !self.notice.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(p.ink(TEAL), &self.notice);
                if ui.small_button("×").clicked() {
                    self.notice.clear();
                }
            });
        }
    }

    fn context_title(&self, ui: &mut Ui, ended: bool, full: bool) {
        let p = theme::palette(ui);
        if !full {
            theme::glyph(ui, Icon::Task, p.muted);
        }
        if ended {
            theme::badge(ui, "Activity ended", theme::ACCENT);
        }
        let worker = |e: &Value| {
            e["work"] == self.work
                && self
                    .runner_observation
                    .has_worker(&self.work, s(e, "actor"))
        };
        let calls = self.snapshot.active.iter().filter(|e| worker(e)).count() as u64;
        let tools = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["state"] == "dispatched" && worker(e))
            .count() as u64;
        if calls > 0 {
            theme::badge(ui, &counted(calls, "model call", "model calls"), TEAL);
        }
        if tools > 0 {
            theme::badge(
                ui,
                &counted(tools, "tool running", "tools running"),
                theme::ACCENT,
            );
        }
        let title = egui::Label::new(RichText::new(self.task_title()).strong());
        if full {
            ui.add(title.wrap());
        } else {
            ui.add(title.truncate()).on_hover_text(self.task_title());
        }
    }
    fn strip_markdown_links(raw: &str) -> String {
        let bytes = raw.as_bytes();
        let len = bytes.len();
        let mut out = String::with_capacity(len);
        let mut i = 0usize;
        while i < len {
            let is_image = bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[');
            let is_link = bytes[i] == b'[';
            if is_image || is_link {
                let bracket_start = if is_image { i + 1 } else { i };
                let mut j = bracket_start + 1;
                let mut depth = 1usize;
                let mut bracket_end = None;
                while j < len {
                    match bytes[j] {
                        b'\n' | b'\r' => break,
                        b'\\' => {
                            j += 1;
                            if j < len {
                                j += raw[j..].chars().next().map_or(0, char::len_utf8);
                            }
                        }
                        b'[' => {
                            depth += 1;
                            j += 1;
                        }
                        b']' => {
                            depth -= 1;
                            if depth == 0 {
                                bracket_end = Some(j);
                                break;
                            }
                            j += 1;
                        }
                        _ => {
                            j += raw[j..].chars().next().map_or(1, char::len_utf8);
                        }
                    }
                }
                if let Some(b_end) = bracket_end {
                    if bytes.get(b_end + 1) == Some(&b'(') {
                        let mut k = b_end + 2;
                        let mut pdepth = 1usize;
                        let mut paren_end = None;
                        while k < len {
                            match bytes[k] {
                                b'\n' | b'\r' => break,
                                b'\\' => {
                                    k += 1;
                                    if k < len {
                                        k += raw[k..].chars().next().map_or(0, char::len_utf8);
                                    }
                                }
                                b'(' => {
                                    pdepth += 1;
                                    k += 1;
                                }
                                b')' => {
                                    pdepth -= 1;
                                    if pdepth == 0 {
                                        paren_end = Some(k);
                                        break;
                                    }
                                    k += 1;
                                }
                                _ => {
                                    k += raw[k..].chars().next().map_or(1, char::len_utf8);
                                }
                            }
                        }
                        if let Some(p_end) = paren_end {
                            let target = raw[b_end + 2..p_end].trim();
                            let prev_is_ident = !is_image
                                && raw[..i]
                                    .chars()
                                    .next_back()
                                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
                            let target_is_explicit_url = target.starts_with("http://")
                                || target.starts_with("https://")
                                || target.starts_with("file://")
                                || target.starts_with('/')
                                || target.starts_with("./")
                                || target.starts_with("../")
                                || target.starts_with('#');
                            if !prev_is_ident || target_is_explicit_url {
                                let label = &raw[bracket_start + 1..b_end];
                                out.push_str(&Self::strip_markdown_links(label));
                                i = p_end + 1;
                                continue;
                            }
                        }
                    }
                }
            }
            if let Some(ch) = raw[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        out
    }

    fn strip_inline_ticker_markdown(raw: &str) -> String {
        let mut lines = String::with_capacity(raw.len());
        for line in raw.lines() {
            let mut trimmed = line.trim_start();
            // Strip leading blockquote markers (`> `) and ATX heading prefixes (`# `..`###### `),
            // preserving numeric issue/event references like `#123`.
            while let Some(rest) = trimmed.strip_prefix('>') {
                trimmed = rest.trim_start();
            }
            let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&hashes) {
                let after = &trimmed[hashes..];
                if after.starts_with(' ') || after.starts_with('\t') {
                    trimmed = after.trim_start();
                }
            }
            if !trimmed.is_empty() {
                let de_linked = Self::strip_markdown_links(trimmed);
                if !de_linked.is_empty() {
                    if !lines.is_empty() {
                        lines.push(' ');
                    }
                    lines.push_str(&de_linked);
                }
            }
        }
        let cleaned = lines
            .replace("**", "")
            .replace("__", "")
            .replace("~~", "")
            .replace('`', "");
        cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn latest_ticker_event(&self) -> Option<(String, Color32, String, String)> {
        let ev = self
            .events
            .iter()
            .rev()
            .find(|e| !self.work.is_empty() && e["work"] == self.work)
            .or_else(|| self.events.last())?;
        let actor = s(ev, "actor");
        let actor_label = if let Some(op) = operator_desk::author(ev) {
            op.to_owned()
        } else if actor == "runtime" || actor.is_empty() {
            "Runtime".to_owned()
        } else {
            self.label(actor).to_owned()
        };
        let actor_color = if self.is_persona(actor) {
            self.color(actor)
        } else if operator_desk::author(ev).is_some() {
            theme::ACCENT
        } else {
            TEAL
        };
        let stamp = time_label(ev["created"].as_i64().unwrap_or(0));
        let hhmm = stamp.get(..5).unwrap_or(stamp.as_str());
        let kind = s(ev, "kind");
        let target = Self::message_recipient(ev);
        let headline = if kind == "tool_result" {
            let tool = s(&ev["body"], "tool");
            let outcome = Self::strip_inline_ticker_markdown(s(&ev["tool_outcome"], "label"));
            if outcome.is_empty() {
                format!("{tool} completed")
            } else {
                format!("{tool} · {}", excerpt(&outcome, 72))
            }
        } else if kind == "delivery" {
            let title_str = Self::strip_inline_ticker_markdown(s(&ev["body"]["record"], "title"));
            format!("Issued delivery · {}", excerpt(&title_str, 72))
        } else if let Some(text) = ev["body"]["text"]
            .as_str()
            .or_else(|| ev["body"]["reason"].as_str())
            .or_else(|| ev["body"]["contribution"].as_str())
            .filter(|t| !t.trim().is_empty())
        {
            let clean = Self::strip_inline_ticker_markdown(text);
            let dir = if Self::is_room_broadcast(ev) {
                "→ room".to_owned()
            } else if target == "user" {
                "→ you".to_owned()
            } else if !target.is_empty() && target != actor {
                format!("→ {}", self.label(target))
            } else {
                String::new()
            };
            if dir.is_empty() {
                excerpt(&clean, 84)
            } else {
                format!("{dir} · {}", excerpt(&clean, 84))
            }
        } else {
            title(kind)
        };
        let seq = ev["event"].as_i64().unwrap_or(0);
        let full_hover = format!(
            "Latest event #{seq} · {stamp}\n{actor_label}: {headline}\nClick to toggle Event log dock"
        );
        Some((
            actor_label,
            actor_color,
            format!("{hhmm} UTC · {headline}"),
            full_hover,
        ))
    }

    pub(super) fn status_bar(&mut self, ctx: &egui::Context) {
        let p = theme::Palette::new(self.layout.dark);
        let compact = Self::constrained_activity_layout(ctx);
        let bar = egui::TopBottomPanel::bottom("studio-status")
            .min_height(if compact { 24.0_f32 } else { 26.0_f32 })
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.field).inner_margin(if compact {
                egui::Margin::symmetric(5, 2)
            } else {
                egui::Margin::symmetric(12, 3)
            }))
            .show(ctx, |ui| {
                let status = self.runner_status_text();
                let counts = self.snapshot.status.is_object().then(|| {
                    let accepted = self.snapshot.status["invocations"]["accepted"]
                        .as_u64()
                        .unwrap_or(0);
                    [
                        counted(accepted, "decision", "decisions"),
                        counted(self.records("personas").len() as u64, "persona", "personas"),
                        counted(self.snapshot.assets.len() as u64, "artifact", "artifacts"),
                    ]
                });
                if compact {
                    let state = match status.as_str() {
                        "Workspace connected" => "Connected",
                        "Opening workspace…" => "Opening…",
                        "Waiting for owned work to settle" => "Closing…",
                        "Starting or settling run…" => "Run status",
                        "Runner observation unavailable" => "Status unknown",
                        other => other.split(" · ").next().unwrap_or(other),
                    };
                    let notices = self.has_workspace_notices();
                    let label = if notices {
                        format!("{state} !")
                    } else {
                        format!("{state} ↓")
                    };
                    let screen = ctx.content_rect().size();
                    ui.menu_button(label, |ui| {
                        ui.set_max_width((screen.x - 16.0_f32).clamp(1.0_f32, 260.0_f32));
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        egui::ScrollArea::vertical()
                            .id_salt("compact-workspace-status")
                            .max_height((screen.y - 18.0_f32).max(1.0_f32))
                            .show(ui, |ui| {
                                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                    ui.label(&status);
                                    if ui
                                        .selectable_label(self.layout.activity, "Event log")
                                        .clicked()
                                    {
                                        self.layout.activity = !self.layout.activity;
                                        ui.close();
                                    }
                                    if notices {
                                        self.workspace_notices(ui);
                                    }
                                    if let Some(counts) = &counts {
                                        ui.separator();
                                        for value in counts {
                                            ui.label(value);
                                        }
                                    }
                                });
                            });
                    })
                    .response
                    .on_hover_text(&status);
                    return;
                }
                let ticker = self.latest_ticker_event();
                let working = matches!(
                    &self.runner_observation,
                    ai_personas::neural::live::RunnerObservation::Observed { workers, .. }
                        if !workers.is_empty()
                );
                let mut toggle_log = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0_f32, 8.0_f32), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot_rect.center(),
                        3.0_f32,
                        if working { p.ink(TEAL) } else { p.muted },
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&status)
                                .size(11.5_f32)
                                .color(if working { p.text } else { p.muted }),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_hover_text(&status);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .selectable_label(
                                self.layout.activity,
                                RichText::new("Event log").size(11.5_f32),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            toggle_log = true;
                        }
                        if let Some(items) = &counts {
                            let summary = items.join("  ·  ");
                            if ui.available_width() > 260.0_f32 {
                                ui.label(
                                    RichText::new(summary)
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(p.muted),
                                );
                            }
                        }
                        // Center single-line Live Activity Ticker (click to expand Event log dock).
                        let ticker_w = (ui.available_width() - 12.0_f32).max(0.0_f32);
                        if ticker_w >= 160.0_f32 {
                            if let Some((actor_label, actor_color, line_text, full_hover)) = ticker {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ticker_w, 20.0_f32),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ribbon_divider(ui, p);
                                        let pill_ink = p.ink(if working { TEAL } else { p.muted });
                                        let mut job = egui::text::LayoutJob::default();
                                        job.append(
                                            if working { "LIVE " } else { "LAST " },
                                            0.0_f32,
                                            egui::TextFormat::simple(
                                                FontId::monospace(9.5_f32),
                                                pill_ink,
                                            ),
                                        );
                                        job.append(
                                            &actor_label,
                                            0.0_f32,
                                            egui::TextFormat::simple(
                                                FontId::proportional(11.5_f32),
                                                p.ink(actor_color),
                                            ),
                                        );
                                        job.append(
                                            &format!("  {line_text}"),
                                            0.0_f32,
                                            egui::TextFormat::simple(
                                                FontId::proportional(11.5_f32),
                                                p.muted,
                                            ),
                                        );
                                        let resp = ui
                                            .add(
                                                egui::Label::new(job)
                                                    .truncate()
                                                    .sense(egui::Sense::click()),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(full_hover);
                                        if resp.clicked() {
                                            toggle_log = true;
                                        }
                                    },
                                );
                            }
                        }
                    });
                });
                if toggle_log {
                    self.layout.activity = !self.layout.activity;
                }
            });
        let r = bar.response.rect;
        ctx.layer_painter(bar.response.layer_id).line_segment(
            [egui::pos2(r.left(), r.top() + 0.5_f32), egui::pos2(r.right(), r.top() + 0.5_f32)],
            Stroke::new(1.0_f32, p.border),
        );
    }
    pub(super) fn persona_state(&self, id: &str) -> String {
        self.persona_state_in(id, &self.work)
    }

    pub(super) fn persona_state_in(&self, id: &str, work: &str) -> String {
        if let Some(active) = self.snapshot.active.iter().find(|a| a["actor"] == id && a["work"] == work) {
            return live_board::call_stage(active, ai_personas::neural::now(), self.runner_observation.has_worker(work,id)).into();
        }
        if let Some(effect) = self
            .snapshot
            .active_effects
            .iter()
            .filter(|e| e["actor"] == id && e["work"] == work)
            .min_by_key(|e| match s(e, "state") { "dispatched" => 0, "uncertain" => 1, _ => 2 })
        {
            return live_board::effect_stage(effect,self.runner_observation.has_worker(work,id)).into();
        }
        let participation = self.records("participation").iter()
            .map(|r| &r["body"]).find(|p| p["persona"] == id && p["work"] == work);
        if let Some(p) = participation {
            if p["closed_by_activity"].is_string() || self.records("work").iter()
                .any(|w| w["body"]["id"] == work && w["body"]["phase"] == "dissolved") {
                return "Activity ended".into();
            }
            if p["departure"].is_string() { return "Left this activity".into(); }
            if p["declined"] == true { return "Declined invitation".into(); }
        }
        if self.snapshot.active.iter().any(|a| a["actor"] == id && self.runner_observation.has_worker(s(a,"work"),id)) {
            return "Model call on another activity".into();
        }
        if self.snapshot.active_effects.iter().any(|e| e["actor"] == id && e["state"] == "dispatched" && self.runner_observation.has_worker(s(e,"work"),id)) {
            return "Running a tool on another activity".into();
        }
        let Some(p) = participation else { return "No task participation".into(); };
        let resuming = p["pending_resume"].is_object();
        let invited = !resuming && p["accepted"] != true;
        if resuming || !matches!(s(&p["continuation"], "kind"), "stop" | "stopped") {
            if let Some(control) = self.records("controls").iter().find(|c| {
                let scope = s(c, "scope");
                c["state"] != "running" && (matches!(scope, "global" | "admission")
                    || scope.strip_prefix("persona:") == Some(id)
                    || scope.strip_prefix("work:") == Some(work))
            }) {
                return if invited { format!("Invited · scheduling {}", s(control, "state")) }
                    else { format!("Scheduling {}", s(control, "state")) };
            }
            if let Some(recovery) = self.snapshot.inference_recovery.get(id).filter(|_| !invited) {
                let seconds = recovery["not_before_unix"].as_i64().unwrap_or(0)
                    .saturating_sub(ai_personas::neural::now());
                if recovery["cause"] == "provider_overload" && seconds > 0 {
                    return format!("Provider busy · retry in {seconds}s");
                }
                return if seconds > 0 { format!("Inference recovery · {seconds}s") }
                    else { "Inference recovery eligible".into() };
            }
        }
        if invited { return "Invited".into(); }
        if resuming { return "Resume requested".into(); }
        match s(&p["continuation"], "kind") {
            "ready" => "Ready to continue",
            "wait" | "waiting" => "Chose to wait",
            "stop" | "stopped" => "Stopped on this task",
            _ => "Participating",
        }
        .into()
    }
    fn message_recipient(event: &Value) -> &str {
        if matches!(
            s(event, "kind"),
            "request_message_sent" | "request_review_sent"
        ) {
            s(&event["body"], "to")
        } else {
            s(event, "target")
        }
    }

    fn is_room_broadcast(event: &Value) -> bool {
        let published_to_operator =
            event["kind"] == "asset_feedback" && event["body"]["recipient_kind"] == "operator";
        !published_to_operator && Self::message_recipient(event) == "*"
    }

    fn peer_exchange(event: &Value) -> bool {
        let kind = s(event, "kind");
        let actor = s(event, "actor");
        let recipient = Self::message_recipient(event);
        if event["invocation"].is_null() || actor == recipient {
            return false;
        }
        match kind {
            "message" | "reply" | "delivery" => recipient != "user" && recipient != "*",
            "asset_feedback" => {
                event["body"]["author_kind"] == "persona"
                    && event["body"]["recipient_kind"] == "persona"
            }
            "invitation" | "contribution_proposal" => recipient != "*",
            _ => requested_activities::label(kind).is_some() && recipient != "*",
        }
    }
    pub(super) fn studio(&mut self, ui: &mut Ui) {
        if self.show_activity_view(ui) {
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt(("studio-overview",self.work.clone()))
            .show(ui, |ui| {
                self.activity_overview(ui);
                if self.work.is_empty() { return; }
                ui.add_space(12.0_f32);
                ui.collapsing("Collaboration map",|ui| self.collaboration_map(ui));
                ui.add_space(14.0_f32);
                let messages: Vec<Value> = self
                    .events
                    .iter()
                    .rev()
                    .filter(|e| {
                        e["work"] == self.work && matches!(s(e, "kind"), "message" | "reply" | "request_reply" | "requester_message" | "requester_review")
                    })
                    .take(3)
                    .cloned()
                    .collect();
                let assets: Vec<Value> = self
                    .snapshot
                    .assets
                    .iter()
                    .filter(|a| a["body"]["work"] == self.work && a["body"]["retired"] != true && a["current"] != false)
                    .take(6)
                    .cloned()
                    .collect();
                if ui.available_width() >= 680.0_f32 {
                    let column_gap = ui.spacing().item_spacing.x;
                    ui.spacing_mut().item_spacing.x = 18.0_f32;
                    ui.columns(2, |cols| {
                        cols[0].spacing_mut().item_spacing.x = column_gap;
                        cols[1].spacing_mut().item_spacing.x = column_gap;
                        self.studio_recent_conversations(&mut cols[0], &messages);
                        self.studio_created_here(&mut cols[1], &assets);
                    });
                    ui.spacing_mut().item_spacing.x = column_gap;
                } else {
                    self.studio_recent_conversations(ui, &messages);
                    ui.add_space(14.0_f32);
                    self.studio_created_here(ui, &assets);
                }
                ui.add_space(16.0_f32);
                section(ui, "Intended outcomes", "Authored by the personas");
                let outcomes:Vec<_>=self.records("outcomes").iter().filter(|o|o["body"]["work"]==self.work).cloned().collect();
                for outcome in outcomes {
                    let b = &outcome["body"];
                    let reference=format!("outcome:{}@{}",s(&outcome["reference"],"id"),outcome["reference"]["revision"]);
                    let ownership=self.snapshot.status["outcome_ownership"][&reference].clone();
                    let gap=ownership["state"]=="follow_through_gap";
                    let unowned=ownership["state"]=="unowned";
                    ui.collapsing(
                        format!(
                            "{}{} · {}",
                            if gap{"Follow-through gap · "}else{""},
                            if unowned{"Unowned"}else{self.label(s(b, "owner"))},
                            excerpt(s(b, "description"), 55)
                        ),
                        |ui| {
                            ui.label(s(b, "description"));
                            if unowned{ui.label("The former participant released this duty. A volunteer can explicitly accept it.");}
                            if gap{ui.label("The named owner stopped or has no accepted participation. This outcome remains unfinished.");}
                            if let Some(accepted)=ownership["accepted_handoff"].as_str(){
                                if ui.small_button("Accepted handoff ↗").clicked(){self.open_resource(ui.ctx(),accepted.into());}
                            }
                            for item in b["remaining"].as_array().into_iter().flatten() {
                                ui.label(format!("• {}", item.as_str().unwrap_or("")));
                            }
                        },
                    );
                }
                let offers:Vec<_>=self.records("handoffs").iter().filter(|h|h["work"]==self.work).cloned().collect();
                if !offers.is_empty(){
                    ui.add_space(12.0_f32);section(ui,"Responsibility handoffs",&offers.len().to_string());
                    for h in offers{
                        ui.horizontal_wrapped(|ui|{
                            ui.strong(format!("{} → {}",self.label(s(&h,"from")),self.label(s(&h,"to"))));
                            theme::badge(ui,if h["basis_current"]==false{"Original scope changed"}else{s(&h,"state")},PURPLE);
                            if ui.small_button("Inspect handoff ↗").clicked(){self.open_resource(ui.ctx(),s(&h,"reference").into());}
                        });
                        ui.label(h["answer"]["reason"].as_str().unwrap_or(s(&h,"reason")));
                    }
                }
            });
    }
    fn studio_recent_conversations(&mut self, ui: &mut Ui, messages: &[Value]) {
        section(ui, "Recent conversations", "");
        for message in messages {
            card(ui).show(ui, |ui| {
                self.message_heading(ui, message);
                ui.add_space(6.0_f32);
                let text = s(&message["body"], "text");
                ui.add(egui::Label::new(document::excerpt(text, 230)).wrap());
                if let Some(reference) = self.message_editions(ui, text) {
                    self.open_message_edition(ui.ctx(), reference);
                }
                if ui.small_button("Open conversation →").clicked() {
                    self.layout.editor = Editor::Conversations;
                    self.conversation_persona = s(message, "actor").into();
                    self.conversation_page = 0;
                }
            });
            ui.add_space(8.0_f32);
        }
        if messages.is_empty() {
            ui.weak("Messages will appear as personas exchange ideas and results.");
        }
    }
    fn studio_created_here(&mut self, ui: &mut Ui, assets: &[Value]) {
        section(ui, "Created here", "Recent files");
        if assets.is_empty() {
            ui.weak("Files created in this activity will appear here.");
        }
        for asset in assets {
            self.artifact_row(ui, asset, false);
            ui.add_space(5.0_f32);
        }
        if ui.button("Browse all artifacts →").clicked() {
            self.layout.editor = Editor::Artifacts;
            self.artifact_mode = ArtifactView::Retained;
        }
    }
    fn collaboration_map(&mut self, ui: &mut Ui) {
        let people: Vec<Value> = self.records("personas").iter()
            .filter(|p| self.work.is_empty() || !self.participation(s(&p["body"], "id")).is_null()).cloned().collect();
        let n = people.len();
        if n == 0 {
            ui.weak("Personas appear here after the workspace loads.");
            return;
        }
        let height = if n <= 6 {
            230.0_f32
        } else {
            (n as f32 * 35.0_f32).max(230.0_f32)
        };
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let p = ui.painter_at(rect);
        let colors = theme::palette(ui);
        p.rect_filled(rect, 6, colors.field);
        p.rect_stroke(
            rect,
            6,
            Stroke::new(1.0_f32, colors.border),
            egui::StrokeKind::Inside,
        );
        for x in (0..rect.width() as i32).step_by(24) {
            for y in (0..height as i32).step_by(24) {
                p.circle_filled(
                    rect.min + egui::vec2(x as f32, y as f32),
                    0.7_f32,
                    colors.muted.gamma_multiply(0.13_f32),
                );
            }
        }
        let radius_x = (rect.width() / 2.0_f32 - 80.0_f32).max(10.0_f32);
        let center = rect.center() - egui::vec2(0.0_f32, 3.0_f32);
        let positions: Vec<_> = (0..n)
            .map(|i| {
                let angle =
                    std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
                center
                    + egui::vec2(
                        angle.cos() * radius_x,
                        angle.sin() * (height / 2.0_f32 - 42.0_f32),
                    )
            })
            .collect();
        let mut links = std::collections::BTreeMap::<(usize, usize), usize>::new();
        for e in self
            .events
            .iter()
            .filter(|e| e["work"] == self.work && e["kind"] == "message")
        {
            if let (Some(a), Some(b)) = (
                people.iter().position(|v| v["body"]["id"] == e["actor"]),
                people.iter().position(|v| v["body"]["id"] == e["target"]),
            ) {
                if a != b {
                    *links.entry((a, b)).or_default() += 1;
                }
            }
        }
        for ((a, b), count) in links {
            let direction = (positions[b] - positions[a]).normalized();
            let start = positions[a] + direction * 38.0_f32;
            let end = positions[b] - direction * 43.0_f32;
            let selected =
                people[a]["body"]["id"] == self.persona || people[b]["body"]["id"] == self.persona;
            let color = if selected {
                colors.ink(TEAL).gamma_multiply(0.42_f32)
            } else {
                colors.muted.gamma_multiply(0.17_f32)
            };
            p.line_segment(
                [start, end],
                Stroke::new(0.8_f32 + (count as f32).ln_1p() / 4.0_f32, color),
            );
            let normal = egui::vec2(-direction.y, direction.x);
            p.add(egui::Shape::convex_polygon(
                vec![
                    end,
                    end - direction * 7.0_f32 + normal * 3.0_f32,
                    end - direction * 7.0_f32 - normal * 3.0_f32,
                ],
                color,
                Stroke::NONE,
            ));
        }
        for (i, person) in people.iter().enumerate() {
            let b = &person["body"];
            let id = s(b, "id");
            let label = s(b, "label");
            let color = colors.ink(self.color(id));
            let box_rect =
                egui::Rect::from_center_size(positions[i], egui::vec2(138.0_f32, 50.0_f32));
            let response = ui.interact(
                box_rect,
                ui.id().with(("persona-node", id)),
                egui::Sense::click(),
            );
            p.rect_filled(
                box_rect,
                6,
                if response.hovered() {
                    colors.hover
                } else {
                    colors.panel
                },
            );
            p.rect_stroke(
                box_rect,
                6,
                Stroke::new(
                    if self.persona == id { 2.0_f32 } else { 1.0_f32 },
                    if self.persona == id {
                        color
                    } else {
                        colors.border
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let sigil_rect = egui::Rect::from_center_size(
                box_rect.left_center() + egui::vec2(21.0_f32, 0.0_f32),
                egui::Vec2::splat(28.0_f32),
            );
            let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
            self.paint_persona_sigil(ui, sigil_rect, id, work_filter);
            p.text(
                box_rect.min + egui::vec2(42.0_f32, 10.0_f32),
                egui::Align2::LEFT_TOP,
                label,
                FontId::proportional(14.5_f32),
                colors.text,
            );
            p.text(
                box_rect.min + egui::vec2(42.0_f32, 30.0_f32),
                egui::Align2::LEFT_TOP,
                if self.snapshot.active.iter().any(|a| a["actor"] == id && a["work"] == self.work) {
                    "INFERENCE"
                } else if self
                    .snapshot
                    .active_effects
                    .iter()
                    .any(|a| a["actor"] == id && a["work"] == self.work)
                {
                    "TOOL"
                } else {
                    "PERSONA"
                },
                FontId::proportional(9.0_f32),
                colors.muted,
            );
            if response.clicked() {
                self.persona = id.into();
            }
            if response.double_clicked() {
                self.layout.editor = Editor::Character;
            }
            response.on_hover_text(format!(
                "{}\n{}\nArrows show actual saved peer messages.",
                label,
                self.persona_state(id)
            ));
        }
    }
    pub(super) fn message_heading(&mut self, ui: &mut Ui, event: &Value) {
        let palette = theme::palette(ui);
        let actor = s(event, "actor");
        let target = Self::message_recipient(event);
        let published = event["kind"] == "asset_feedback";
        let published_to_operator = published && event["body"]["recipient_kind"] == "operator";
        let operator = operator_desk::author(event);
        let broadcast = Self::is_room_broadcast(event);
        let from = operator.map_or_else(
            || self.label(actor).to_owned(),
            |name| format!("Operator · {name}"),
        );
        let to = if published_to_operator {
            let recipient = s(&event["body"], "recipient");
            if recipient.is_empty() {
                "Operator".to_owned()
            } else {
                format!("Operator · {recipient}")
            }
        } else if broadcast || target.is_empty() {
            String::new()
        } else if target == "user" {
            "Workspace inbox".to_owned()
        } else {
            self.label(target).to_owned()
        };
        let actor_color = self.color(actor);
        let target_color = (!broadcast
            && !published_to_operator
            && target != "user"
            && !target.is_empty())
        .then(|| palette.ink(self.color(target)));
        let mut select_actor = false;
        let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
        let actor_is_persona = operator.is_none() && self.is_persona(actor);
        let target_is_persona = !broadcast
            && !published_to_operator
            && target != "user"
            && self.is_persona(target);
        ui.horizontal_wrapped(|ui| {
            let ink = if operator.is_some() {
                let ink = palette.ink(theme::ACCENT);
                theme::glyph(ui, Icon::People, ink);
                ink
            } else if actor_is_persona {
                let (av_rect, av_resp) =
                    ui.allocate_exact_size(egui::Vec2::splat(30.0_f32), egui::Sense::click());
                self.paint_persona_sigil(ui, av_rect, actor, work_filter);
                if av_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{from} · {}", self.persona_state(actor)))
                    .clicked()
                {
                    select_actor = true;
                }
                palette.ink(actor_color)
            } else {
                let (av_rect, av_resp) =
                    ui.allocate_exact_size(egui::Vec2::splat(26.0_f32), egui::Sense::click());
                design::persona_mark(ui, av_rect, &from, actor_color);
                if av_resp.clicked() {
                    select_actor = true;
                }
                palette.ink(actor_color)
            };
            if operator.is_some() {
                ui.label(RichText::new(&from).size(15.5_f32).strong().color(ink));
            } else {
                ui.label(design::display(&from, 20.0_f32).color(ink));
            }
            if broadcast || to == "*" {
                ui.weak("→");
                room_broadcast_badge(ui);
            } else if !to.is_empty() {
                ui.weak("→");
                if target == "user" || published_to_operator {
                    ui.label(
                        RichText::new(&to)
                            .strong()
                            .color(palette.ink(theme::ACCENT)),
                    );
                } else if target_is_persona {
                    let (t_rect, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(18.0_f32), egui::Sense::hover());
                    self.paint_persona_sigil(ui, t_rect, target, work_filter);
                    ui.label(
                        RichText::new(&to)
                            .strong()
                            .color(target_color.unwrap_or(palette.text)),
                    );
                } else if let Some(color) = target_color {
                    ui.label(RichText::new(&to).strong().color(color));
                } else {
                    ui.strong(&to);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let seq = event["event"].as_i64().unwrap_or(0);
                let stamp = time_label(event["created"].as_i64().unwrap_or(0));
                let created_utc = s(event, "created_utc");
                let meta = if seq > 0 {
                    format!("{}  ·  #{seq}", stamp.trim_end_matches(" UTC"))
                } else {
                    stamp.trim_end_matches(" UTC").to_owned()
                };
                let hover = if seq > 0 && !created_utc.is_empty() {
                    format!("Event #{seq} · {created_utc}")
                } else if seq > 0 {
                    format!("Event #{seq} · {stamp}")
                } else {
                    stamp
                };
                ui.label(
                    RichText::new(meta)
                        .monospace()
                        .size(11.0_f32)
                        .color(palette.muted),
                )
                .on_hover_text(hover);
            });
        });
        if select_actor {
            self.persona = actor.into();
        }
    }
    pub(super) fn conversations(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0_f32;
                eyebrow(ui, "Ensemble discourse studio");
                ui.label(design::display("Conversations", 26.0_f32).color(p.text));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.work.is_empty() {
                    let teal_tint = p.ink(TEAL);
                    let msg_fill = teal_tint.gamma_multiply(if ui.visuals().dark_mode {
                        0.12_f32
                    } else {
                        0.09_f32
                    });
                    let msg_ink = p.ink_on(TEAL, msg_fill);
                    let msg_btn = egui::Button::new(
                        RichText::new("Write message")
                            .size(12.5_f32)
                            .strong()
                            .color(msg_ink),
                    )
                    .fill(msg_fill)
                    .stroke(Stroke::new(0.9_f32, teal_tint.gamma_multiply(0.45_f32)))
                    .corner_radius(6)
                    .wrap_mode(egui::TextWrapMode::Extend);
                    if ui
                        .add(msg_btn)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("Send a message to the room or a specific persona")
                        .clicked()
                    {
                        self.dialog = Some(self.participation_dialog(dialogs::Action::Message));
                    }
                }
            });
        });
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.conversation_filter)
                        .hint_text("Search conversations…")
                        .desired_width(230.0_f32),
                )
                .changed()
            {
                self.conversation_page = 0;
            }
            for (i, label) in [
                "All exchanges",
                "Direct peer",
                "Room broadcasts",
                "With you",
                "Deliveries",
            ]
            .iter()
            .enumerate()
            {
                if ui
                    .selectable_value(&mut self.conversation_channel, i, *label)
                    .changed()
                {
                    self.conversation_page = 0;
                }
            }
            if (!self.conversation_filter.is_empty()
                || !self.conversation_persona.is_empty()
                || self.conversation_channel != 0)
                && ui.small_button("Clear").clicked()
            {
                self.conversation_filter.clear();
                self.conversation_persona.clear();
                self.conversation_channel = 0;
                self.conversation_page = 0;
            }
        });
        let query = self.conversation_filter.trim().to_lowercase();
        let mut base_indices: Vec<usize> = Vec::new();
        let mut speaker_counts: BTreeMap<String, usize> = BTreeMap::new();
        for (idx, e) in self.events.iter().enumerate().rev() {
            let kind = s(e, "kind");
            let actor = s(e, "actor");
            let target = Self::message_recipient(e);
            let broadcast = Self::is_room_broadcast(e);
            if e["work"] != self.work
                || !matches!(
                    kind,
                    "message"
                        | "reply"
                        | "user_message"
                        | "delivery"
                        | "initialization_note"
                        | "invitation"
                        | "contribution_proposal"
                        | "asset_feedback"
                        | "request_reply"
                        | "request_delivery"
                        | "request_message_sent"
                        | "request_review_sent"
                        | "requester_message"
                        | "requester_review"
                        | "request_joined"
                        | "request_declined"
                        | "request_left"
                )
                || (kind == "delivery" && target == "*")
            {
                continue;
            }
            let channel_match = match self.conversation_channel {
                1 => Self::peer_exchange(e),
                2 => broadcast,
                3 => {
                    kind == "user_message"
                        || target == "user"
                        || (kind == "asset_feedback"
                            && (e["body"]["author_kind"] == "operator"
                                || e["body"]["recipient_kind"] == "operator"))
                        || (kind == "invitation" && e["invocation"].is_null())
                }
                4 => matches!(
                    kind,
                    "delivery"
                        | "request_delivery"
                        | "requester_review"
                        | "request_review_sent"
                ),
                _ => true,
            };
            if !channel_match {
                continue;
            }
            let query_match = query.is_empty()
                || e["body"].to_string().to_lowercase().contains(&query)
                || self.label(actor).to_lowercase().contains(&query)
                || (broadcast
                    && ("room broadcast".contains(&query)
                        || "all participants".contains(&query)))
                || (!broadcast
                    && target == "user"
                    && ("workspace inbox".contains(&query)
                        || "reply to you".contains(&query)
                        || "with you".contains(&query)))
                || (!broadcast
                    && target != "user"
                    && self.label(target).to_lowercase().contains(&query));
            if !query_match {
                continue;
            }
            base_indices.push(idx);
            let raw_target = s(e, "target");
            let body_to = s(&e["body"], "to");
            let mut counted_here = [""; 4];
            let mut n_here = 0usize;
            for who in [actor, target, raw_target, body_to] {
                if who.is_empty()
                    || who == "*"
                    || who == "user"
                    || counted_here[..n_here].contains(&who)
                {
                    continue;
                }
                counted_here[n_here] = who;
                n_here += 1;
                *speaker_counts.entry(who.to_owned()).or_default() += 1;
            }
        }

        // Compact Speaker Filter Bar: All + 16px Optical Astrolabe persona chips.
        let people: Vec<(String, String)> = self
            .records("personas")
            .iter()
            .filter_map(|rec| {
                let id = s(&rec["body"], "id");
                if id.is_empty() {
                    None
                } else {
                    Some((id.to_owned(), self.label(id).to_owned()))
                }
            })
            .collect();
        if !people.is_empty() {
            let dark = ui.visuals().dark_mode;
            let work_filter = (!self.work.is_empty()).then_some(self.work.as_str());
            let mut next_speaker: Option<String> = None;
            ui.add_space(5.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0_f32, 4.0_f32);
                ui.label(
                    RichText::new("SPEAKERS")
                        .monospace()
                        .size(9.5_f32)
                        .extra_letter_spacing(0.8_f32)
                        .color(p.muted),
                );
                // "All" speaker chip
                {
                    let selected = self.conversation_persona.is_empty();
                    let accent_tint = p.ink(p.accent);
                    let selected_fill =
                        accent_tint.gamma_multiply(if dark { 0.15_f32 } else { 0.10_f32 });
                    let accent = p.ink_on(p.accent, selected_fill);
                    let lbl_galley = ui.painter().layout_no_wrap(
                        "All".to_owned(),
                        FontId::proportional(12.0_f32),
                        if selected { accent } else { p.text },
                    );
                    let cnt_galley = ui.painter().layout_no_wrap(
                        base_indices.len().to_string(),
                        FontId::monospace(10.0_f32),
                        if selected { accent } else { p.muted },
                    );
                    let chip_w = 9.0_f32 + lbl_galley.size().x + 5.0_f32 + cnt_galley.size().x + 9.0_f32;
                    let chip_h = 24.0_f32;
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(chip_w, chip_h), egui::Sense::click());
                    let fill = if selected {
                        selected_fill
                    } else if resp.hovered() {
                        p.hover
                    } else {
                        p.field
                    };
                    let stroke = if selected {
                        Stroke::new(1.0_f32, accent_tint.gamma_multiply(0.65_f32))
                    } else if resp.hovered() {
                        Stroke::new(0.85_f32, p.border.lerp_to_gamma(accent_tint, 0.35_f32))
                    } else {
                        Stroke::new(0.75_f32, p.border)
                    };
                    ui.painter().rect_filled(rect, 12, fill);
                    ui.painter()
                        .rect_stroke(rect, 12, stroke, egui::StrokeKind::Inside);
                    let lbl_x = rect.left() + 9.0_f32;
                    let lbl_w = lbl_galley.size().x;
                    ui.painter().galley(
                        egui::pos2(lbl_x, rect.center().y - lbl_galley.size().y * 0.5_f32),
                        lbl_galley,
                        if selected { accent } else { p.text },
                    );
                    ui.painter().galley(
                        egui::pos2(
                            lbl_x + lbl_w + 5.0_f32,
                            rect.center().y - cnt_galley.size().y * 0.5_f32,
                        ),
                        cnt_galley,
                        if selected { accent } else { p.muted },
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "Show exchanges from all speakers ({})",
                            counted(base_indices.len() as u64, "exchange", "exchanges")
                        ))
                        .clicked()
                    {
                        next_speaker = Some(String::new());
                    }
                }

                let chip_limit = people.len().min(8);
                for (pid, pname) in &people[..chip_limit] {
                    let selected = self.conversation_persona == *pid;
                    let count = speaker_counts.get(pid).copied().unwrap_or(0);
                    let hue = persona_color(pid);
                    let hue_tint = p.ink(hue);
                    let selected_fill =
                        hue_tint.gamma_multiply(if dark { 0.16_f32 } else { 0.10_f32 });
                    let ink = p.ink_on(hue, selected_fill);
                    let name_col = if selected { ink } else { p.text };
                    let count_col = if selected { ink } else { p.muted };
                    let name_galley = ui.painter().layout_no_wrap(
                        pname.clone(),
                        FontId::proportional(12.0_f32),
                        name_col,
                    );
                    let count_galley = ui.painter().layout_no_wrap(
                        count.to_string(),
                        FontId::monospace(10.0_f32),
                        count_col,
                    );
                    let name_w = name_galley.size().x;
                    let chip_w =
                        4.0_f32 + 16.0_f32 + 5.0_f32 + name_w + 5.0_f32 + count_galley.size().x + 8.0_f32;
                    let chip_h = 24.0_f32;
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(chip_w, chip_h), egui::Sense::click());
                    let fill = if selected {
                        selected_fill
                    } else if resp.hovered() {
                        p.hover
                    } else {
                        p.field
                    };
                    let stroke = if selected {
                        Stroke::new(1.0_f32, hue_tint.gamma_multiply(0.68_f32))
                    } else if resp.hovered() {
                        Stroke::new(0.85_f32, hue_tint.gamma_multiply(0.45_f32))
                    } else {
                        Stroke::new(0.75_f32, p.border)
                    };
                    ui.painter().rect_filled(rect, 12, fill);
                    ui.painter()
                        .rect_stroke(rect, 12, stroke, egui::StrokeKind::Inside);
                    let sig_rect = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + 12.0_f32, rect.center().y),
                        egui::Vec2::splat(16.0_f32),
                    );
                    self.paint_persona_sigil(ui, sig_rect, pid, work_filter);
                    let text_x = rect.left() + 25.0_f32;
                    ui.painter().galley(
                        egui::pos2(text_x, rect.center().y - name_galley.size().y * 0.5_f32),
                        name_galley,
                        name_col,
                    );
                    ui.painter().galley(
                        egui::pos2(
                            text_x + name_w + 5.0_f32,
                            rect.center().y - count_galley.size().y * 0.5_f32,
                        ),
                        count_galley,
                        count_col,
                    );
                    if resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{pname} ({pid}) · {}\nClick to isolate discourse (click again for all)",
                            counted(count as u64, "matching exchange", "matching exchanges")
                        ))
                        .clicked()
                    {
                        next_speaker = Some(if selected {
                            String::new()
                        } else {
                            pid.clone()
                        });
                    }
                }
                if people.len() > chip_limit {
                    let overflow_label = format!("+{} more ▼", people.len() - chip_limit);
                    ui.menu_button(overflow_label, |ui| {
                        for (pid, pname) in &people[chip_limit..] {
                            let count = speaker_counts.get(pid).copied().unwrap_or(0);
                            let selected = self.conversation_persona == *pid;
                            if ui
                                .selectable_label(selected, format!("{pname}  ·  {count}"))
                                .clicked()
                            {
                                next_speaker = Some(if selected {
                                    String::new()
                                } else {
                                    pid.clone()
                                });
                                ui.close_kind(egui::UiKind::Menu);
                            }
                        }
                    });
                }
            });
            if let Some(speaker) = next_speaker {
                self.conversation_persona = speaker;
                self.conversation_page = 0;
            }
        }
        ui.add_space(8.0_f32);
        let filtered_indices: Vec<usize> = if self.conversation_persona.is_empty() {
            base_indices
        } else {
            let wanted = self.conversation_persona.as_str();
            base_indices
                .into_iter()
                .filter(|&idx| {
                    let e = &self.events[idx];
                    s(e, "actor") == wanted
                        || Self::message_recipient(e) == wanted
                        || s(e, "target") == wanted
                        || e["body"]["to"] == wanted
                })
                .collect()
        };
        let total_matches = filtered_indices.len();
        let pages = total_matches.div_ceil(40).max(1);
        self.conversation_page = self.conversation_page.min(pages - 1);
        ui.horizontal(|ui| {
            ui.small(format!(
                "{} · newest first",
                counted(total_matches as u64, "exchange", "exchanges")
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        self.conversation_page + 1 < pages,
                        egui::Button::new("Older →"),
                    )
                    .clicked()
                {
                    self.conversation_page += 1;
                }
                ui.small(format!("{} / {pages}", self.conversation_page + 1));
                if ui
                    .add_enabled(self.conversation_page > 0, egui::Button::new("← Newer"))
                    .clicked()
                {
                    self.conversation_page -= 1;
                }
            });
        });
        ui.separator();
        let page_events: Vec<Value> = filtered_indices
            .into_iter()
            .skip(self.conversation_page * 40)
            .take(40)
            .map(|idx| self.events[idx].clone())
            .collect();
        let page_stances: Vec<Option<Arc<ConversationStance>>> = {
            let page_invocations: BTreeSet<&str> = page_events
                .iter()
                .filter_map(|e| e["invocation"].as_str().filter(|v| !v.is_empty()))
                .collect();
            let page_decisions: BTreeMap<&str, &Value> = if page_invocations.is_empty() {
                BTreeMap::new()
            } else {
                self.character_decisions
                    .iter()
                    .filter_map(|d| {
                        let inv = d["invocation"].as_str()?;
                        page_invocations.contains(inv).then_some((inv, d))
                    })
                    .collect()
            };
            page_events
                .iter()
                .map(|event| {
                    let decision = event["invocation"]
                        .as_str()
                        .and_then(|inv| page_decisions.get(inv).copied());
                    load_conversation_stance(ui, &self.root, event, decision)
                })
                .collect()
        };
        egui::ScrollArea::vertical()
            .id_salt((
                "peer-conversations",
                self.work.clone(),
                self.conversation_page,
                self.conversation_persona.clone(),
                self.conversation_channel,
            ))
            .show(ui, |ui| {
                if page_events.is_empty() {
                    ui.add_space(40.0_f32);
                    ui.heading("No exchanges match this view");
                    ui.weak("Choose another persona, channel or search term.");
                }
                for (event, stance) in page_events.iter().zip(page_stances.iter()) {
                    ui.push_id(event["event"].as_i64().unwrap_or(0), |ui| {
                        let palette = theme::palette(ui);
                        let dark = ui.visuals().dark_mode;
                        let actor = s(event, "actor");
                        let kind = s(event, "kind");
                        let target = Self::message_recipient(event);
                        let is_broadcast = Self::is_room_broadcast(event);
                        let is_peer = Self::peer_exchange(event);
                        let is_operator =
                            operator_desk::author(event).is_some() || kind == "user_message";
                        let is_delivery = matches!(kind, "delivery" | "request_delivery");
                        let published_to_operator = kind == "asset_feedback"
                            && event["body"]["recipient_kind"] == "operator";
                        let is_to_user = !is_operator
                            && !is_delivery
                            && !is_broadcast
                            && (target == "user" || published_to_operator);
                        let has_reply_to = event["body"]["reply_to"].as_str().is_some();
                        let accent_color = if is_delivery {
                            PURPLE
                        } else if is_operator {
                            theme::ACCENT
                        } else if is_broadcast {
                            theme::BLUE
                        } else if is_to_user && kind != "initialization_note" {
                            theme::ACCENT
                        } else {
                            self.color(actor)
                        };
                        let card_margin = egui::Margin {
                            left: 17,
                            right: 13,
                            top: 12,
                            bottom: 12,
                        };
                        let card_frame = if is_broadcast && !is_operator {
                            let tint = palette.ink(theme::BLUE);
                            card(ui)
                                .inner_margin(card_margin)
                                .fill(palette.panel.lerp_to_gamma(
                                    theme::BLUE,
                                    if dark { 0.06_f32 } else { 0.04_f32 },
                                ))
                                .stroke(Stroke::new(1.0_f32, tint.gamma_multiply(0.28_f32)))
                        } else if is_operator {
                            let tint = palette.ink(theme::ACCENT);
                            card(ui)
                                .inner_margin(card_margin)
                                .fill(palette.panel.lerp_to_gamma(
                                    theme::ACCENT,
                                    if dark { 0.05_f32 } else { 0.035_f32 },
                                ))
                                .stroke(Stroke::new(1.0_f32, tint.gamma_multiply(0.26_f32)))
                        } else {
                            card(ui).inner_margin(card_margin)
                        };
                        let mut aura_painter = None;
                        let mut wash_slot = None;
                        let frame = card_frame.show(ui, |ui| {
                            let inner_painter = ui.painter().clone();
                            wash_slot = Some(inner_painter.add(egui::Shape::Noop));
                            aura_painter = Some(inner_painter);
                            ui.set_width(ui.available_width());
                            self.message_heading(ui, event);
                            let has_kind_badge = matches!(
                                kind,
                                "invitation" | "contribution_proposal" | "asset_feedback"
                            ) || requested_activities::label(kind).is_some();
                            let has_primary_meta = is_delivery
                                || is_broadcast
                                || is_peer
                                || is_operator
                                || is_to_user;
                            if has_primary_meta || has_kind_badge || has_reply_to {
                                ui.add_space(4.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    if is_delivery {
                                        theme::badge(ui, "Delivery", PURPLE);
                                    } else if is_broadcast {
                                        if is_operator {
                                            theme::badge(
                                                ui,
                                                if has_reply_to {
                                                    "Your reply"
                                                } else {
                                                    "Your message"
                                                },
                                                theme::ACCENT,
                                            );
                                        }
                                        ui.label(
                                            RichText::new("Shared with all participants")
                                                .small()
                                                .weak(),
                                        );
                                    } else if is_peer {
                                        theme::badge(
                                            ui,
                                            if kind == "reply" {
                                                "Peer reply"
                                            } else {
                                                "Direct peer"
                                            },
                                            TEAL,
                                        );
                                    } else if is_operator {
                                        let label = if has_reply_to {
                                            "Your reply"
                                        } else if kind == "user_message" {
                                            "Your message"
                                        } else {
                                            "From you"
                                        };
                                        theme::badge(ui, label, theme::ACCENT);
                                    } else if is_to_user {
                                        if kind == "initialization_note" {
                                            theme::badge(
                                                ui,
                                                "Initialization note",
                                                palette.muted,
                                            );
                                        } else if kind == "reply" || has_reply_to {
                                            theme::badge(ui, "Reply to you", theme::ACCENT);
                                        } else {
                                            theme::badge(ui, "To you", theme::ACCENT);
                                        }
                                    }
                                    match event["kind"].as_str() {
                                        Some("invitation") => {
                                            theme::badge(ui, "Invitation", TEAL);
                                        }
                                        Some("contribution_proposal") => {
                                            theme::badge(ui, "Contribution proposal", PURPLE);
                                        }
                                        Some("asset_feedback") => {
                                            theme::badge(ui, "File feedback", PURPLE);
                                        }
                                        Some(kind) if requested_activities::label(kind).is_some() => {
                                            let (name, color) =
                                                requested_activities::label(kind).unwrap();
                                            theme::badge(ui, name, color);
                                            if ui
                                                .small_button("Follow requested activity →")
                                                .clicked()
                                            {
                                                self.requested_activities.open_request(
                                                    ui.ctx(),
                                                    &self.root,
                                                    &self.work,
                                                    event["body"]["request"].as_str(),
                                                    self.cursor,
                                                );
                                            }
                                        }
                                        _ => {}
                                    }
                                    if let Some(parent) = event["body"]["reply_to"].as_str() {
                                        if ui
                                            .small_button("In reply to ↗")
                                            .on_hover_text(parent)
                                            .clicked()
                                        {
                                            self.open_resource(ui.ctx(), parent.into());
                                        }
                                    }
                                });
                            }
                            if !is_operator && actor != "runtime" && !actor.is_empty() {
                                if let Some(stance) = stance {
                                    ui.add_space(6.0_f32);
                                    let leading_ink = palette.ink(TEAL);
                                    let restrained_ink = palette.ink(
                                        theme::ACCENT.lerp_to_gamma(STANCE_RESTRAINED_CORAL, 0.45_f32),
                                    );
                                    let quote_rule_ink = palette.ink(self.color(actor));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing =
                                            egui::vec2(6.0_f32, 4.0_f32);
                                        ui.label(
                                            RichText::new("STANCE")
                                                .monospace()
                                                .size(10.0_f32)
                                                .extra_letter_spacing(1.0_f32)
                                                .color(palette.muted),
                                        )
                                        .on_hover_text(
                                            "Active character drives and restrained axes shaping this turn.",
                                        );
                                        for axis in stance.leading_drives.iter().take(3) {
                                            let clean = clean_stance_axis(axis);
                                            if clean.is_empty() {
                                                continue;
                                            }
                                            let hover = match stance_axis_meaning(axis) {
                                                Some(meaning) => format!("Leading drive · {meaning}"),
                                                None => "Leading drive on this turn".to_owned(),
                                            };
                                            conversation_stance_pill(
                                                ui,
                                                &format!("↑ {clean}"),
                                                leading_ink,
                                                true,
                                                &hover,
                                            );
                                        }
                                        for axis in stance.restrained_axes.iter().take(2) {
                                            let clean = clean_stance_axis(axis);
                                            if clean.is_empty() {
                                                continue;
                                            }
                                            let hover = match stance_axis_meaning(axis) {
                                                Some(meaning) => {
                                                    format!("Restrained axis · {meaning}")
                                                }
                                                None => "Restrained axis on this turn".to_owned(),
                                            };
                                            conversation_stance_pill(
                                                ui,
                                                &format!("↓ {clean}"),
                                                restrained_ink,
                                                false,
                                                &hover,
                                            );
                                        }
                                        if ui
                                            .link(RichText::new("Mind →").size(11.5_f32))
                                            .on_hover_text(format!(
                                                "Inspect {}’s live character network in Character Lab",
                                                self.label(actor)
                                            ))
                                            .clicked()
                                        {
                                            self.persona = actor.to_owned();
                                            self.character_tab = 0;
                                            self.layout.editor = Editor::Character;
                                        }
                                    });
                                    let effect = clean_stance_effect(&stance.discretionary_effect);
                                    if !effect.is_empty() {
                                        ui.add_space(5.0_f32);
                                        let effect_display = excerpt(effect, 180);
                                        let quote_color = palette.text.lerp_to_gamma(
                                            palette.muted,
                                            if dark { 0.14_f32 } else { 0.10_f32 },
                                        );
                                        let quote = egui::Frame::new()
                                            .inner_margin(egui::Margin {
                                                left: 11,
                                                right: 4,
                                                top: 1,
                                                bottom: 2,
                                            })
                                            .show(ui, |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        design::display(
                                                            format!("“{effect_display}”"),
                                                            16.5_f32,
                                                        )
                                                        .color(quote_color),
                                                    )
                                                    .wrap(),
                                                )
                                                .on_hover_text(effect);
                                            });
                                        let qrect = quote.response.rect;
                                        let rule_bottom =
                                            (qrect.bottom() - 2.0_f32).max(qrect.top() + 6.0_f32);
                                        ui.painter().rect_filled(
                                            egui::Rect::from_min_max(
                                                egui::pos2(qrect.left() + 1.0_f32, qrect.top() + 2.0_f32),
                                                egui::pos2(qrect.left() + 3.0_f32, rule_bottom),
                                            ),
                                            1.0_f32,
                                            quote_rule_ink.gamma_multiply(if dark {
                                                0.62_f32
                                            } else {
                                                0.50_f32
                                            }),
                                        );
                                    }
                                }
                            }
                            ui.add_space(8.0_f32);
                            if let Some(text) = event["body"]["text"].as_str().or_else(|| event["body"]["contribution"].as_str()).or_else(||event["body"]["reason"].as_str()) {
                                if !text.trim().is_empty() {
                                    document::message_markdown(ui, text);
                                    if let Some(reference) = self.message_editions(ui, text) {
                                        self.open_message_edition(ui.ctx(), reference);
                                    }
                                }
                                if event["kind"] == "user_message" && event["invocation"].is_null() {
                                    if let Some(sequence) = event["event"].as_i64() {
                                        self.source_file_links(ui, &event["body"]["attachments"], &format!("experience:event-{sequence}@1"));
                                    }
                                }
                                ui.horizontal_wrapped(|ui| {
                                if event["kind"]=="asset_feedback" && ui.small_button("View revision feedback…").clicked() {
                                    self.asset_feedback.open(ui.ctx(), &self.root, s(&event["body"],"asset"), &self.work);
                                }
                                if !text.is_empty() && ui.small_button("Copy message").clicked() {
                                    ui.ctx().copy_text(text.to_owned());
                                    self.notice="Original message copied".into();
                                }
                                let peer = message_receipt::is_peer_message(event);
                                if (peer || (event["kind"]=="user_message" && event["invocation"].is_null()))
                                    && ui.small_button(if peer { "Peer exchange" } else { "Delivery status" }).clicked() {
                                    self.open_message_receipt(ui.ctx(), event["event"].as_i64().unwrap_or_default());
                                }
                                if event["target"]=="user" && matches!(event["kind"].as_str(),Some("reply"|"message"))
                                    && ui.small_button("Reply to this message").clicked() {
                                    self.dialog=Some(dialogs::Dialog::Participation {
                                        work:self.work.clone(),title:self.task_title().into(),action:dialogs::Action::Message,
                                        person:s(event,"actor").into(),text:String::new(),
                                        sources:Default::default(),
                                        reply_to:Some((format!("experience:event-{}@1",event["event"]),excerpt(text,180))),
                                    });
                                }
                                });
                            } else if event["kind"] == "request_delivery" {
                                ui.strong(s(&event["body"],"title"));
                                ui.label(s(&event["body"],"supported_use"));
                                if ui.small_button("Open exact delivery ↗").clicked(){self.open_issued_package(ui.ctx(),s(&event["body"],"delivery"));}
                            } else if event["kind"] == "delivery" {
                                let body = &event["body"]["record"];
                                ui.heading(s(body, "title"));
                                ui.label(s(body, "supported_use"));
                                theme::badge(ui, s(body, "scope"), theme::ACCENT);
                                if let Some(reference) = event["body"]["reference"].as_str() {
                                    if ui.link("Open delivery ↗").clicked() { self.open_issued_package(ui.ctx(), reference); }
                                    self.review_controls(ui, reference, s(body, "title"));
                                }
                                for gap in body["remaining"].as_array().into_iter().flatten() {
                                    ui.label(format!("• {}", gap.as_str().unwrap_or("")));
                                }
                            }
                            let mut refs: Vec<String> = event["body"]["references"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect();
                            refs.extend(
                                event["body"]["record"]["artifacts"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|v| v.as_str().map(String::from)),
                            );
                            if !refs.is_empty() {
                                let p = theme::palette(ui);
                                ui.add_space(7.0_f32);
                                ui.horizontal_wrapped(|ui| {
                                    for reference in refs {
                                        let asset_path = self
                                            .snapshot
                                            .assets
                                            .iter()
                                            .find(|a| a["reference"] == reference)
                                            .map(|a| s(&a["body"], "path").to_owned());
                                        let name = asset_path
                                            .as_deref()
                                            .map(|path| {
                                                path.rsplit('/')
                                                    .next()
                                                    .unwrap_or("Resource")
                                                    .to_owned()
                                            })
                                            .unwrap_or_else(|| excerpt(&reference, 35));
                                        let (tag, col) = ecosystem::format_pill(&name);
                                        let ink = p.ink(col);
                                        let mut job = egui::text::LayoutJob::default();
                                        job.append(
                                            tag,
                                            0.0_f32,
                                            egui::TextFormat::simple(
                                                FontId::monospace(10.5_f32),
                                                ink,
                                            ),
                                        );
                                        job.append(
                                            " · ",
                                            0.0_f32,
                                            egui::TextFormat::simple(
                                                FontId::proportional(11.5_f32),
                                                p.muted,
                                            ),
                                        );
                                        job.append(
                                            &name,
                                            0.0_f32,
                                            egui::TextFormat::simple(
                                                FontId::proportional(12.0_f32),
                                                p.text,
                                            ),
                                        );
                                        let hover = match asset_path {
                                            Some(path) => format!("{path}\n{reference}"),
                                            None => reference.clone(),
                                        };
                                        let chip = egui::Button::new(job)
                                            .fill(p.field)
                                            .stroke(Stroke::new(0.8_f32, ink.gamma_multiply(0.45_f32)))
                                            .corner_radius(5)
                                            .small();
                                        if ui
                                            .add(chip)
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(hover)
                                            .clicked()
                                        {
                                            self.open_resource(ui.ctx(), reference);
                                        }
                                    }
                                });
                            }
                        });
                        let rect = frame.response.rect.shrink(1.0_f32);
                        let accent_ink = palette.ink(accent_color);
                        if let (Some(painter), Some(slot)) = (aura_painter, wash_slot) {
                            let wash_alpha = if dark { 0.06_f32 } else { 0.04_f32 };
                            let wash_rect = egui::Rect::from_min_max(
                                rect.left_top(),
                                egui::pos2(
                                    (rect.left() + 14.0_f32).min(rect.right()),
                                    rect.bottom(),
                                ),
                            );
                            painter.set(
                                slot,
                                egui::Shape::Rect(egui::epaint::RectShape::filled(
                                    wash_rect,
                                    egui::CornerRadius {
                                        nw: 5,
                                        sw: 5,
                                        ..Default::default()
                                    },
                                    accent_ink.gamma_multiply(wash_alpha),
                                )),
                            );
                        }
                        let bar_bottom = (rect.bottom() - 8.0_f32).max(rect.top() + 12.0_f32);
                        let bar_rect = egui::Rect::from_min_max(
                            egui::pos2(rect.left() + 3.0_f32, rect.top() + 8.0_f32),
                            egui::pos2(rect.left() + 6.0_f32, bar_bottom),
                        );
                        ui.painter().rect_filled(bar_rect, 1.5_f32, accent_ink);
                        design::specimen_card_chrome(
                            ui.painter(),
                            frame.response.rect,
                            6.0_f32,
                            None,
                            palette,
                            dark,
                        );
                    });
                    ui.add_space(12.0_f32);
                }
            });
    }
    fn artifact_line_height(ui: &Ui) -> f32 {
        ui.spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&egui::TextStyle::Body))
            .max(ui.text_style_height(&egui::TextStyle::Small))
            .max(16.0_f32)
    }
    pub(super) fn compact_artifact_height(&self, ui: &Ui, show_path: bool) -> f32 {
        let lines = if show_path { 3.0_f32 } else { 2.0_f32 };
        lines * Self::artifact_line_height(ui) + (lines - 1.0_f32) * ui.spacing().item_spacing.y
            + 2.0_f32 * f32::from(COMPACT_ARTIFACT_PADDING) + ARTIFACT_ROW_GAP
    }
    pub(super) fn artifact_row(&mut self, ui: &mut Ui, asset: &Value, compact: bool) {
        let line_height = Self::artifact_line_height(ui);
        let b = &asset["body"];
        let path = s(b, "path");
        let (folder, filename) = ai_personas::library_folders::split(path);
        let ext_lower = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let extension = ext_lower.to_ascii_uppercase();
        let cam_eda_badge = artifact_cam_eda_badge(&ext_lower);
        let (pill_tag, pill_color) = match cam_eda_badge {
            Some(badge) => badge,
            None => ecosystem::format_pill(path),
        };
        let palette = theme::palette(ui);
        let show_work = compact && self.home_index.activities.len() > 1 && self.asset_work.is_empty();
        let selected = asset["reference"] == self.selected_reference;
        let row_fill = if selected {
            palette.selection.gamma_multiply(0.7_f32)
        } else {
            palette.header
        };
        let pill_ink = palette.ink_on(pill_color, row_fill);
        let owner = s(b, "owner");
        let author = b["last_content_author"].as_str().unwrap_or(owner);
        let credit = if author == owner {
            self.label(author).to_owned()
        } else {
            format!("By {} · owner {}", self.label(author), self.label(owner))
        };
        let response = egui::Frame::new()
            .fill(row_fill)
            .inner_margin(if compact { COMPACT_ARTIFACT_PADDING } else { 10 })
            .corner_radius(4)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_height(line_height);
                    theme::glyph(ui, Icon::Files, pill_ink);
                    ui.add(egui::Label::new(RichText::new(filename).strong()).truncate());
                });
                if compact && (!self.asset_filter.trim().is_empty() || show_work) {
                    ui.horizontal(|ui| {
                        ui.set_height(line_height);
                        let sub = if !self.asset_filter.trim().is_empty() {
                            if folder.is_empty() {
                                "Library root".to_owned()
                            } else {
                                folder.to_owned()
                            }
                        } else {
                            let work_id = s(b, "work");
                            if work_id.is_empty() {
                                "Workspace".to_owned()
                            } else {
                                home::short_text(&self.work_name(work_id), 28)
                            }
                        };
                        ui.add(egui::Label::new(RichText::new(sub).small().weak()).truncate())
                            .on_hover_text(path);
                    });
                }
                ui.horizontal(|ui| {
                    ui.set_height(line_height);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(asset_size(asset)).small())
                                .wrap_mode(egui::TextWrapMode::Extend),
                        );
                        if let Some(version) = asset["revision"].as_u64() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("v{version}")).size(10.0_f32).weak(),
                                )
                                .wrap_mode(egui::TextWrapMode::Extend),
                            );
                        }
                        let left_width = ui.available_width().max(1.0_f32);
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_width, line_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_max_width(left_width);
                                if let Some((badge_tag, badge_color)) = cam_eda_badge {
                                    let badge_hover = if ext_lower.is_empty() {
                                        badge_tag.to_owned()
                                    } else {
                                        format!(".{ext_lower} · {badge_tag}")
                                    };
                                    compact_artifact_badge(
                                        ui,
                                        badge_tag,
                                        badge_color,
                                        &badge_hover,
                                    );
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(if extension.is_empty() {
                                                pill_tag
                                            } else {
                                                &extension
                                            })
                                            .size(10.0_f32)
                                            .strong()
                                            .color(pill_ink),
                                        )
                                        .truncate(),
                                    );
                                }
                                if !compact && self.is_persona(author) {
                                    let (a_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let wf = (!self.work.is_empty()).then_some(self.work.as_str());
                                    self.paint_persona_sigil(ui, a_rect, author, wf);
                                }
                                ui.add(
                                    egui::Label::new(RichText::new(&credit).small()).truncate(),
                                )
                                .on_hover_text(credit);
                            },
                        );
                    });
                });
            })
            .response
            .interact(egui::Sense::click())
            .on_hover_text(format!("{}\n{}", path, s(asset, "reference")));
        if response.clicked() {
            self.open_resource(ui.ctx(), s(asset, "reference").into());
        }
    }
    pub(super) fn artifacts(&mut self, ui: &mut Ui) {
        if self.artifact_mode == ArtifactView::Retained {
            self.delivery_return_link(ui);
            self.packet_return_link(ui);
            self.finding_return_link(ui);
        }
        let compact = ui.available_width() < 620.0_f32 || ui.available_height() < 500.0_f32;
        if compact {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Artifacts");
                ui.menu_button("Browse & tools", |ui| self.artifact_tools(ui));
                if self.artifact_mode == ArtifactView::Retained
                    && !self.selected_reference.is_empty()
                    && ui.small_button("← Library").clicked()
                {
                    self.clear_file_preview();
                }
            });
        } else {
            let p = theme::palette(ui);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                ui.label(design::display("Artifacts", 24.0_f32).color(p.text));
                ribbon_divider(ui, p);
                self.artifact_mode_tabs(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("Tools ▼", |ui| {
                        ui.set_min_width(185.0_f32);
                        self.artifact_utility_button(ui, 0);
                        self.artifact_utility_button(ui, 2);
                        self.artifact_utility_button(ui, 3);
                        self.artifact_utility_button(ui, 4);
                    });
                    self.artifact_utility_button(ui, 1);
                });
            });
            ui.add_space(3.0_f32);
            ui.separator();
        }
        self.artifact_body(ui, compact);
    }
    fn artifact_mode_tabs(&mut self, ui: &mut Ui) {
        ui.selectable_value(
            &mut self.artifact_mode,
            ArtifactView::Retained,
            "Retained library",
        );
        if ui
            .selectable_label(
                self.artifact_mode == ArtifactView::Editions,
                "Issued editions",
            )
            .clicked()
        {
            self.browse_editions();
        }
        if ui
            .selectable_value(
                &mut self.artifact_mode,
                ArtifactView::Workspace,
                "Workspace files",
            )
            .changed()
        {
            self.files.workspace_mode();
        }
    }
    fn artifact_utility_button(&mut self, ui: &mut Ui, index: usize) {
        match index {
            0 => {
                if ui
                    .add(
                        egui::Button::new("Package reviews…")
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    let delivery = self
                        .selected_reference
                        .starts_with("delivery:")
                        .then_some(self.selected_reference.as_str());
                    self.package_reviews
                        .open(ui.ctx(), &self.root, &self.work, delivery);
                }
            }
            1 => {
                if ui
                    .add(
                        egui::Button::new("Search library…").wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    self.library_search.catalogue(self.asset_filter.clone());
                }
            }
            2 => {
                egui::containers::menu::MenuButton::new("Open reference")
                    .config(
                        egui::containers::menu::MenuConfig::new()
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                    )
                    .ui(ui, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.reference_input)
                                .hint_text("asset:…@revision or object:…")
                                .desired_width(330.0_f32),
                        );
                        if ui.button("Open exact resource").clicked() {
                            let reference = self.reference_input.trim().to_owned();
                            self.open_resource(ui.ctx(), reference);
                            ui.close();
                        }
                    });
            }
            3 => {
                if ui
                    .add(
                        egui::Button::new("Command bench…").wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .clicked()
                {
                    self.command_bench.open = true;
                }
            }
            4 => {
                let has_issue = self
                    .records("deliveries")
                    .iter()
                    .any(|d| self.work.is_empty() || d["body"]["work"] == self.work);
                if ui
                    .add_enabled(
                        has_issue,
                        egui::Button::new("Export deliveries…")
                            .wrap_mode(egui::TextWrapMode::Extend),
                    )
                    .on_disabled_hover_text("No issued deliveries in this selection.")
                    .clicked()
                {
                    self.export_deliveries();
                }
            }
            _ => {}
        }
    }
    fn artifact_tools(&mut self, ui: &mut Ui) {
        self.artifact_mode_tabs(ui);
        ui.separator();
        for index in 0..5 {
            self.artifact_utility_button(ui, index);
        }
    }
    fn artifact_body(&mut self, ui: &mut Ui, compact: bool) {
        ui.add_space(if compact { 2.0_f32 } else { 4.0_f32 });
        if self.artifact_mode == ArtifactView::Editions {
            self.edition_library(ui);
            return;
        }
        if self.artifact_mode == ArtifactView::Workspace {
            let directory = self.snapshot.directory.clone();
            if directory.as_os_str().is_empty() {
                ui.weak("The workspace location is unavailable.");
            } else {
                self.files
                    .ui(ui, &directory, "editable-workspace-files", None);
            }
            return;
        }
        if compact {
            if self.selected_reference.is_empty() {
                self.retained_library(ui);
                return;
            }
        } else {
            egui::SidePanel::left("retained-artifact-list")
                .resizable(true)
                .default_width(255.0_f32)
                .width_range(190.0_f32..=420.0_f32)
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: 0,
                    right: 6,
                    top: 2,
                    bottom: 6,
                }))
                .show_inside(ui, |ui| self.retained_library(ui));
        }
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::palette(ui).field)
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 12,
                        top: 8,
                        bottom: 10,
                    }),
            )
            .show_inside(ui, |ui| {
                if self.preview_pending {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label("Loading exact retained bytes…");
                        if self.selected_reference.starts_with("asset:")
                            && ui.small_button("File history…").clicked()
                        {
                            self.open_file_history(ui.ctx(), &self.selected_reference.clone());
                        }
                    });
                } else if self.selected_reference.is_empty() {
                    self.artifact_empty_breakdown(ui);
                } else {
                    let p = theme::palette(ui);
                    let dark = ui.visuals().dark_mode;
                    let member = self.viewer.viewed_member();
                    let enclosing = member.is_some();
                    let projected = self.preview_metadata["view"] == "provider_receipt_metadata";
                    let meta_path = s(&self.preview_metadata, "path").to_owned();
                    let display_name = member
                        .as_ref()
                        .map(|m| m.name().to_owned())
                        .or_else(|| self.viewer.current_source_name())
                        .unwrap_or_else(|| {
                            meta_path
                                .rsplit('/')
                                .next()
                                .filter(|n| !n.is_empty())
                                .unwrap_or(&self.selected_reference)
                                .to_owned()
                        });
                    let ext_lower = std::path::Path::new(&display_name)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase)
                        .unwrap_or_default();
                    let (tag, tag_col) = artifact_cam_eda_badge(&ext_lower)
                        .unwrap_or_else(|| ecosystem::format_pill(&display_name));

                    // Resolve author & version/SHA from retained asset index or metadata
                    let asset_record = self
                        .snapshot
                        .assets
                        .iter()
                        .find(|a| a["reference"] == self.selected_reference);
                    let author_id: String = asset_record
                        .and_then(|a| {
                            a["body"]["last_content_author"]
                                .as_str()
                                .or_else(|| a["body"]["owner"].as_str())
                        })
                        .or_else(|| self.preview_metadata["author"].as_str())
                        .or_else(|| self.preview_metadata["owner"].as_str())
                        .unwrap_or("")
                        .to_owned();
                    let version_pill: Option<String> = asset_record
                        .and_then(|a| a["revision"].as_u64())
                        .map(|rev| format!("v{rev}"))
                        .or_else(|| {
                            self.selected_reference
                                .rsplit_once('@')
                                .map(|(_, rev)| format!("v{rev}"))
                        });
                    let short_sha: Option<String> = self.preview_metadata["sha256"]
                        .as_str()
                        .or_else(|| asset_record.and_then(|a| a["body"]["sha256"].as_str()))
                        .filter(|h| h.len() >= 8)
                        .map(|h| h[..8].to_owned());
                    let preview_kind = self.viewer.preview_kind_label().to_owned();
                    let can_external = self.viewer.can_open_external();
                    let edition_note = self.preview_metadata["package_edition"]
                        .as_str()
                        .map(str::to_owned);

                    // Single crisp Blender-style 36px Viewport Header Bar
                    let mut do_save_member = false;
                    let mut do_save_root = false;
                    let mut do_external: Option<bool> = None;
                    let mut do_reload = false;
                    let mut do_bytes = false;
                    let mut do_print: Option<egui::Id> = None;
                    let mut do_copy_ref = false;
                    let mut do_history = false;
                    let mut do_feedback = false;
                    let mut do_measure_mesh = false;
                    let mut do_render_scad = false;
                    let mut do_mount_cmd = false;
                    let mut do_find_doc = false;
                    let mut do_cmd_receipts = false;
                    let mut do_registrations = false;
                    let mut do_pkg_reviews = false;

                    let header_frame = egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(10, 5));
                    let header_resp = header_frame.show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            compact_artifact_badge(ui, tag, tag_col, &preview_kind);
                            let name_hover = if meta_path.is_empty() {
                                format!("{display_name}\n{preview_kind}\n{}", self.selected_reference)
                            } else {
                                format!("{meta_path}\n{preview_kind}\n{}", self.selected_reference)
                            };
                            let right_reserve = if compact { 120.0_f32 } else { 315.0_f32 };
                            let left_budget = (ui.available_width() - right_reserve).max(90.0_f32);
                            ui.allocate_ui_with_layout(
                                egui::vec2(left_budget, 24.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&display_name).strong().size(13.5_f32),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&name_hover);
                                    if !author_id.is_empty() && !compact {
                                        ribbon_divider(ui, p);
                                        if self.is_persona(&author_id) {
                                            let (av_rect, _) = ui.allocate_exact_size(
                                                egui::Vec2::splat(20.0_f32),
                                                egui::Sense::hover(),
                                            );
                                            let wf = (!self.work.is_empty())
                                                .then_some(self.work.as_str());
                                            self.paint_persona_sigil(ui, av_rect, &author_id, wf);
                                        }
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(self.label(&author_id))
                                                    .size(12.0_f32)
                                                    .color(p.ink(self.color(&author_id))),
                                            )
                                            .truncate(),
                                        );
                                    }
                                    if let Some(ref ver) = version_pill {
                                        let badge_str = match &short_sha {
                                            Some(sha) => format!("{ver} · {sha}"),
                                            None => ver.clone(),
                                        };
                                        ui.label(
                                            RichText::new(badge_str)
                                                .monospace()
                                                .size(10.5_f32)
                                                .color(p.muted),
                                        )
                                        .on_hover_text(&self.selected_reference);
                                    }
                                },
                            );

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.menu_button("More actions ▼", |ui| {
                                        ui.set_min_width(195.0_f32);
                                        if ui.button("Copy reference").clicked() {
                                            do_copy_ref = true;
                                            ui.close();
                                        }
                                        if self.selected_reference.starts_with("asset:") {
                                            if ui.button("File history…").clicked() {
                                                do_history = true;
                                                ui.close();
                                            }
                                            if ui.button("Send feedback…").clicked() {
                                                do_feedback = true;
                                                ui.close();
                                            }
                                        }
                                        if !projected
                                            && (self.selected_reference.starts_with("asset:")
                                                || self.selected_reference.starts_with("object:"))
                                            && print_preview::is_html(
                                                &meta_path,
                                                s(&self.preview_metadata, "media"),
                                            )
                                        {
                                            let print = ui.button("Print preview…");
                                            if print.clicked() {
                                                do_print = Some(print.id);
                                                ui.close();
                                            }
                                        }
                                        if meta_path.to_ascii_lowercase().ends_with(".stl")
                                            || self.preview_metadata["format"] == "stl"
                                        {
                                            if ui.button("Measure mesh…").clicked() {
                                                do_measure_mesh = true;
                                                ui.close();
                                            }
                                        }
                                        if self.selected_reference.starts_with("asset:")
                                            && meta_path.to_ascii_lowercase().ends_with(".scad")
                                            && ui.button("Render model…").clicked()
                                        {
                                            do_render_scad = true;
                                            ui.close();
                                        }
                                        if enclosing
                                            && ui
                                                .add_enabled(
                                                    !self.preview_metadata.is_null(),
                                                    egui::Button::new("Save whole archive…"),
                                                )
                                                .clicked()
                                        {
                                            do_save_root = true;
                                            ui.close();
                                        }
                                        if !projected
                                            && (self.selected_reference.starts_with("asset:")
                                                || self.selected_reference.starts_with("object:"))
                                        {
                                            ui.separator();
                                            if ui.button("Use in command bench…").clicked() {
                                                do_mount_cmd = true;
                                                ui.close();
                                            }
                                            if ui.button("Find in this version…").clicked() {
                                                do_find_doc = true;
                                                ui.close();
                                            }
                                            if ui
                                                .add_enabled(
                                                    !self.busy,
                                                    egui::Button::new("Command receipts…"),
                                                )
                                                .clicked()
                                            {
                                                do_cmd_receipts = true;
                                                ui.close();
                                            }
                                            if ui.button("Matching registrations…").clicked() {
                                                do_registrations = true;
                                                ui.close();
                                            }
                                            if ui.button("Package reviews…").clicked() {
                                                do_pkg_reviews = true;
                                                ui.close();
                                            }
                                        }
                                        ui.separator();
                                        if ui.button("Reload preview").clicked() {
                                            do_reload = true;
                                            ui.close();
                                        }
                                        if ui.button("Inspect raw bytes").clicked() {
                                            do_bytes = true;
                                            ui.close();
                                        }
                                        if ui
                                            .add_enabled(
                                                can_external,
                                                egui::Button::new("Open with…"),
                                            )
                                            .clicked()
                                        {
                                            do_external = Some(true);
                                            ui.close();
                                        }
                                    });
                                    if !compact {
                                        if ui
                                            .add_enabled(
                                                can_external,
                                                egui::Button::new("Open external")
                                                    .small()
                                                    .wrap_mode(egui::TextWrapMode::Extend),
                                            )
                                            .clicked()
                                        {
                                            do_external = Some(false);
                                        }
                                    }
                                    let save_label = if enclosing {
                                        "Save member…"
                                    } else if projected {
                                        "Save metadata…"
                                    } else {
                                        "Save file…"
                                    };
                                    let teal_tint = p.ink(TEAL);
                                    let save_fill = teal_tint.gamma_multiply(if dark {
                                        0.12_f32
                                    } else {
                                        0.09_f32
                                    });
                                    let save_ink = p.ink_on(TEAL, save_fill);
                                    let save_btn = egui::Button::new(
                                        RichText::new(save_label)
                                            .size(12.0_f32)
                                            .strong()
                                            .color(save_ink),
                                    )
                                    .fill(save_fill)
                                    .stroke(Stroke::new(
                                        0.85_f32,
                                        teal_tint.gamma_multiply(0.45_f32),
                                    ))
                                    .corner_radius(5)
                                    .small()
                                    .wrap_mode(egui::TextWrapMode::Extend);
                                    if ui
                                        .add_enabled(
                                            enclosing || !self.preview_metadata.is_null(),
                                            save_btn,
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        if enclosing {
                                            do_save_member = true;
                                        } else {
                                            do_save_root = true;
                                        }
                                    }
                                },
                            );
                        });
                    });
                    design::specimen_card_chrome(
                        ui.painter(),
                        header_resp.response.rect,
                        6.0_f32,
                        Some(tag_col),
                        p,
                        dark,
                    );

                    if let Some(edition) = edition_note {
                        let revision = self
                            .selected_reference
                            .rsplit_once('@')
                            .map_or("?", |(_, n)| n);
                        ui.add_space(3.0_f32);
                        ui.small(format!(
                            "Verified attachment · File revision {revision} · {edition}"
                        ))
                        .on_hover_text(&self.selected_reference);
                    }

                    // Dispatch any header actions cleanly
                    if do_save_member {
                        if let Some(entry) = member {
                            self.save_artifact(Some(entry));
                        }
                    } else if do_save_root {
                        self.save_artifact(None);
                    }
                    if let Some(choose) = do_external {
                        self.viewer.open_current_external(ui.ctx(), choose);
                    }
                    if do_reload {
                        self.viewer.reload_current();
                    }
                    if do_bytes {
                        self.viewer.inspect_current_bytes();
                    }
                    if let Some(btn_id) = do_print {
                        let path = self.preview_metadata["path"]
                            .as_str()
                            .unwrap_or("document.html")
                            .to_owned();
                        let reference = self.selected_reference.clone();
                        let package = self.preview_package.clone();
                        self.open_print_preview(ui.ctx(), &reference, &path, package, Some(btn_id));
                    }
                    if do_copy_ref {
                        ui.ctx().copy_text(self.selected_reference.clone());
                        self.notice = "Reference copied".into();
                    }
                    if do_history {
                        let r = self.selected_reference.clone();
                        self.open_file_history(ui.ctx(), &r);
                    }
                    if do_feedback {
                        self.asset_feedback.open(
                            ui.ctx(),
                            &self.root,
                            &self.selected_reference,
                            &self.work,
                        );
                    }
                    if do_measure_mesh {
                        self.mesh_profile.open(
                            ui.ctx(),
                            &self.root,
                            &self.operator,
                            &self.selected_reference,
                            &self.work,
                            None,
                            self.preview_package.clone(),
                        );
                    }
                    if do_render_scad {
                        self.dialog = Some(Dialog::Render(super::render::RenderDialog::new(
                            &meta_path,
                            &self.selected_reference,
                        )));
                    }
                    if do_mount_cmd {
                        self.command_bench.mount(&self.selected_reference, &meta_path);
                    }
                    if do_find_doc {
                        self.library_search.document(self.selected_reference.clone());
                    }
                    if do_cmd_receipts {
                        let command = self.command_bench.locate(self.selected_reference.clone());
                        self.command(ui.ctx(), command);
                    }
                    if do_registrations {
                        self.library_search.registrations(
                            ui.ctx(),
                            &self.root,
                            self.selected_reference.clone(),
                        );
                    }
                    if do_pkg_reviews {
                        let delivery = self
                            .selected_reference
                            .starts_with("delivery:")
                            .then_some(self.selected_reference.as_str());
                        self.package_reviews
                            .open(ui.ctx(), &self.root, &self.work, delivery);
                    }

                    ui.add_space(6.0_f32);
                    self.viewer.embedded_ui(ui);
                }
            });
    }
    fn artifact_empty_breakdown(&mut self, ui: &mut Ui) {
        struct SpecimenCard {
            reference: String,
            path: String,
            folder: String,
            filename: String,
            ext_tag: &'static str,
            ext_col: Color32,
            ext_hover: String,
            author_id: String,
            author_name: String,
            owner_name: String,
            author_is_persona: bool,
            work_id: String,
            work_label: String,
            size_label: String,
            revision: Option<u64>,
            created: i64,
            meta_line: String,
        }

        let mut active_files = 0usize;
        let mut retired_files = 0usize;
        let mut in_scope_total = 0usize;
        let mut top_folders: BTreeSet<String> = BTreeSet::new();
        let mut formats_seen: BTreeSet<&'static str> = BTreeSet::new();
        let mut specimens: Vec<SpecimenCard> = Vec::with_capacity(12);

        let raw_filter = self.asset_filter.trim();
        let filter_lower = raw_filter.to_ascii_lowercase();
        let type_filter = filter_lower.strip_prefix("type:");
        let active_dir = self.artifact_folders.directory.trim_matches('/');
        let show_work = self.home_index.activities.len() > 1 && self.asset_work.is_empty();

        for asset in &self.snapshot.assets {
            let b = &asset["body"];
            if (!self.asset_owner.is_empty() && b["owner"] != self.asset_owner)
                || (!self.asset_work.is_empty() && b["work"] != self.asset_work)
            {
                continue;
            }
            let is_retired = b["retired"] == true;
            if is_retired {
                retired_files += 1;
                if !self.retired_assets {
                    continue;
                }
            } else {
                if asset["current"] == false {
                    continue;
                }
                active_files += 1;
                let path = s(b, "path");
                let (folder, _) = ai_personas::library_folders::split(path);
                if let Some(root_folder) = folder.split('/').next().filter(|seg| !seg.is_empty()) {
                    top_folders.insert(root_folder.to_owned());
                }
                let (tag, _) = ecosystem::format_pill(path);
                formats_seen.insert(tag);
                if self.retired_assets {
                    continue;
                }
            }

            let path = s(b, "path");
            let (folder, filename) = ai_personas::library_folders::split(path);
            if !active_dir.is_empty() {
                let in_dir = folder == active_dir
                    || folder
                        .strip_prefix(active_dir)
                        .is_some_and(|rest| rest.starts_with('/'));
                if !in_dir {
                    continue;
                }
            }

            let ext_lower = std::path::Path::new(path)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let (fmt_tag, fmt_col) = ecosystem::format_pill(path);
            let (badge_tag, badge_col) = artifact_cam_eda_badge(&ext_lower).unwrap_or((fmt_tag, fmt_col));

            if let Some(wanted) = type_filter {
                if !fmt_tag.eq_ignore_ascii_case(wanted) && !badge_tag.eq_ignore_ascii_case(wanted) {
                    continue;
                }
            } else if !filter_lower.is_empty() && !filter_lower.starts_with("disc:") {
                let path_hit = path.to_ascii_lowercase().contains(&filter_lower);
                let cue_hit = b["cues"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .any(|c| c.to_ascii_lowercase().contains(&filter_lower));
                let media_hit = s(asset, "media")
                    .to_ascii_lowercase()
                    .contains(&filter_lower);
                if !path_hit && !cue_hit && !media_hit {
                    continue;
                }
            }

            in_scope_total += 1;
            if specimens.len() >= 12 {
                continue;
            }

            let owner = s(b, "owner");
            let author = b["last_content_author"]
                .as_str()
                .filter(|a| !a.is_empty())
                .unwrap_or(owner);
            let author_is_persona = self.is_persona(author);
            let author_name = if author.is_empty() {
                "Unattributed".to_owned()
            } else {
                self.label(author).to_owned()
            };
            let owner_name = if owner.is_empty() || owner == author {
                String::new()
            } else {
                self.label(owner).to_owned()
            };
            let work_id = s(b, "work").to_owned();
            let work_label = if show_work && !work_id.is_empty() {
                home::short_text(&self.work_name(&work_id), 28)
            } else {
                String::new()
            };
            let cue_summary = b["cues"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .take(2)
                .collect::<Vec<_>>()
                .join(" · ");
            let media = s(asset, "media");
            let meta_line = if !cue_summary.is_empty() {
                excerpt(&cue_summary, 96)
            } else if !media.is_empty() {
                media.to_owned()
            } else {
                String::new()
            };
            let ext_hover = if ext_lower.is_empty() {
                badge_tag.to_owned()
            } else {
                format!(".{ext_lower} · {badge_tag}")
            };

            specimens.push(SpecimenCard {
                reference: s(asset, "reference").to_owned(),
                path: path.to_owned(),
                folder: folder.to_owned(),
                filename: filename.to_owned(),
                ext_tag: badge_tag,
                ext_col: badge_col,
                ext_hover,
                author_id: author.to_owned(),
                author_name,
                owner_name,
                author_is_persona,
                work_id,
                work_label,
                size_label: asset_size(asset),
                revision: asset["revision"].as_u64(),
                created: asset["created"].as_i64().unwrap_or(0),
                meta_line,
            });
        }

        let scope_note = match (!self.asset_work.is_empty(), !self.asset_owner.is_empty()) {
            (true, true) => Some(format!(
                "{} · {}",
                home::short_text(&self.work_name(&self.asset_work), 32),
                self.label(&self.asset_owner)
            )),
            (true, false) => Some(home::short_text(&self.work_name(&self.asset_work), 40)),
            (false, true) => Some(self.label(&self.asset_owner).to_owned()),
            (false, false) => None,
        };

        let palette = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let mut clear_filter = false;
        let mut clear_dir = false;
        let mut show_active = false;
        let mut open_ref: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("artifact-empty-breakdown")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(10.0_f32);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                    theme::glyph(ui, Icon::Files, palette.ink(theme::ACCENT));
                    eyebrow(ui, "IN-SCOPE ARTIFACT SPECIMENS");
                    if let Some(scope) = &scope_note {
                        ui.weak("·");
                        ui.label(RichText::new(scope).size(11.5_f32).color(palette.muted));
                    }
                    if !active_dir.is_empty() {
                        ui.weak("·");
                        ui.label(
                            RichText::new(format!("{active_dir}/"))
                                .monospace()
                                .size(11.0_f32)
                                .color(palette.ink(TEAL)),
                        );
                        if ui.small_button("All folders").clicked() {
                            clear_dir = true;
                        }
                    }
                    if self.retired_assets {
                        theme::badge(ui, "Viewing retired", palette.muted);
                        if ui.small_button("Show active").clicked() {
                            show_active = true;
                        }
                    }
                    if !raw_filter.is_empty() {
                        theme::badge(ui, raw_filter, palette.accent);
                        if ui.small_button("Clear filter").clicked() {
                            clear_filter = true;
                        }
                    }
                });
                ui.add_space(2.0_f32);
                ui.label(design::display("Select an artifact", 26.0_f32).color(palette.text));

                // Quiet borderless factual summary (zero SaaS stat boxes, zero duplicated filter chrome).
                let mut summary_parts = vec![counted(active_files as u64, "active file", "active files")];
                if !top_folders.is_empty() {
                    summary_parts.push(counted(top_folders.len() as u64, "folder", "folders"));
                }
                if !formats_seen.is_empty() {
                    summary_parts.push(counted(formats_seen.len() as u64, "format", "formats"));
                }
                if retired_files > 0 {
                    summary_parts.push(format!("{} retired", number(retired_files as u64)));
                }
                ui.label(
                    RichText::new(format!(
                        "{} — open any specimen below to inspect exact bytes, version history, and provenance.",
                        summary_parts.join(" · ")
                    ))
                    .size(12.5_f32)
                    .color(palette.muted),
                );
                ui.add_space(12.0_f32);

                if specimens.is_empty() {
                    egui::Frame::new()
                        .fill(palette.panel)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(7)
                        .inner_margin(14)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(620.0_f32));
                            if !raw_filter.is_empty() || !active_dir.is_empty() || self.retired_assets {
                                ui.label("No artifacts match the active scope or filter.");
                            } else {
                                ui.weak(
                                    "Retained files created or imported in this workspace will appear here.",
                                );
                            }
                        });
                    return;
                }

                let max_grid_w = ui.available_width().min(860.0_f32);
                let cols = if max_grid_w >= 540.0_f32 { 2usize } else { 1usize };
                let col_gap = 10.0_f32;
                let card_w = ((max_grid_w - col_gap * (cols.saturating_sub(1)) as f32)
                    / cols as f32)
                    .max(220.0_f32)
                    .floor();

                for row in specimens.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = col_gap;
                        for card in row {
                            let id = ui.make_persistent_id(("artifact-specimen-card", &card.reference));
                            let hovered = ui
                                .ctx()
                                .read_response(id)
                                .is_some_and(|r| r.hovered() || r.has_focus());
                            let card_fill = if hovered { palette.hover } else { palette.panel };
                            let card_border = if hovered {
                                palette.border.lerp_to_gamma(palette.accent, 0.55_f32)
                            } else {
                                palette.border
                            };

                            let frame_resp = egui::Frame::new()
                                .fill(card_fill)
                                .stroke(Stroke::new(if hovered { 1.1_f32 } else { 0.9_f32 }, card_border))
                                .corner_radius(7)
                                .inner_margin(egui::Margin::symmetric(11, 9))
                                .show(ui, |ui| {
                                    ui.set_width((card_w - 22.0_f32).max(190.0_f32));
                                    ui.vertical(|ui| {
                                        ui.spacing_mut().item_spacing.y = 5.0_f32;

                                        // Row 1: Extension badge + bold filename | right: vN · size
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                                            let meta_right = match card.revision {
                                                Some(v) => format!("v{v} · {}", card.size_label),
                                                None => card.size_label.clone(),
                                            };
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&meta_right)
                                                                .monospace()
                                                                .size(10.0_f32)
                                                                .color(palette.muted),
                                                        )
                                                        .wrap_mode(egui::TextWrapMode::Extend)
                                                        .selectable(false),
                                                    );
                                                    let left_w = ui.available_width().max(60.0_f32);
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(left_w, 19.0_f32),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.set_max_width(left_w);
                                                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                            compact_artifact_badge(
                                                                ui,
                                                                card.ext_tag,
                                                                card.ext_col,
                                                                &card.ext_hover,
                                                            );
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(&card.filename)
                                                                        .size(13.0_f32)
                                                                        .strong()
                                                                        .color(palette.text),
                                                                )
                                                                .truncate()
                                                                .selectable(false),
                                                            );
                                                        },
                                                    );
                                                },
                                            );
                                        });

                                        // Row 2: Folder / scope path + recorded cue/media detail
                                        let loc = if card.folder.is_empty() {
                                            "Library root".to_owned()
                                        } else {
                                            format!("{}/", card.folder)
                                        };
                                        let sub_line = if !card.work_label.is_empty() {
                                            format!("{loc}  ·  {}", card.work_label)
                                        } else {
                                            loc
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&sub_line)
                                                    .monospace()
                                                    .size(10.5_f32)
                                                    .color(palette.muted),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                        if !card.meta_line.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&card.meta_line)
                                                        .size(11.5_f32)
                                                        .color(palette.muted),
                                                )
                                                .truncate()
                                                .selectable(false),
                                            );
                                        }

                                        // Row 3: 18px author Astrolabe (or operator crest) + attribution | right: timestamp
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                            let stamp = if card.created > 0 {
                                                let ts = time_label(card.created);
                                                ts.get(..5).unwrap_or(ts.as_str()).to_owned()
                                            } else {
                                                String::new()
                                            };
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if !stamp.is_empty() {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(format!("{stamp} UTC"))
                                                                    .monospace()
                                                                    .size(10.0_f32)
                                                                    .color(palette.muted),
                                                            )
                                                            .wrap_mode(egui::TextWrapMode::Extend)
                                                            .selectable(false),
                                                        );
                                                    }
                                                    let left_w = ui.available_width().max(60.0_f32);
                                                    ui.allocate_ui_with_layout(
                                                        egui::vec2(left_w, 19.0_f32),
                                                        egui::Layout::left_to_right(egui::Align::Center),
                                                        |ui| {
                                                            ui.set_max_width(left_w);
                                                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                                                            if card.author_is_persona {
                                                                let (sig_rect, _) = ui.allocate_exact_size(
                                                                    egui::Vec2::splat(18.0_f32),
                                                                    egui::Sense::hover(),
                                                                );
                                                                let wf = (!card.work_id.is_empty())
                                                                    .then_some(card.work_id.as_str())
                                                                    .or_else(|| {
                                                                        (!self.work.is_empty())
                                                                            .then_some(self.work.as_str())
                                                                    });
                                                                self.paint_persona_sigil(
                                                                    ui,
                                                                    sig_rect,
                                                                    &card.author_id,
                                                                    wf,
                                                                );
                                                            } else if !card.author_id.is_empty() {
                                                                theme::glyph(ui, Icon::People, palette.muted);
                                                            }
                                                            let author_col = if card.author_is_persona {
                                                                palette.ink_on(
                                                                    self.color(&card.author_id),
                                                                    card_fill,
                                                                )
                                                            } else {
                                                                palette.muted
                                                            };
                                                            let credit = if card.owner_name.is_empty() {
                                                                card.author_name.clone()
                                                            } else {
                                                                format!(
                                                                    "{} · owner {}",
                                                                    card.author_name,
                                                                    card.owner_name
                                                                )
                                                            };
                                                            ui.add(
                                                                egui::Label::new(
                                                                    RichText::new(credit)
                                                                        .size(11.5_f32)
                                                                        .color(author_col),
                                                                )
                                                                .truncate()
                                                                .selectable(false),
                                                            );
                                                        },
                                                    );
                                                },
                                            );
                                        });
                                    });
                                });

                            design::specimen_card_chrome(
                                ui.painter(),
                                frame_resp.response.rect,
                                7.0_f32,
                                None,
                                palette,
                                dark,
                            );
                            let resp = ui
                                .interact(frame_resp.response.rect, id, egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}\n{}\nClick to inspect exact retained artifact",
                                    card.path, card.reference
                                ));
                            if resp.has_focus() {
                                ui.painter().rect_stroke(
                                    frame_resp.response.rect,
                                    7.0_f32,
                                    Stroke::new(1.5_f32, palette.accent),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if resp.clicked() {
                                open_ref = Some(card.reference.clone());
                            }
                        }
                    });
                    ui.add_space(8.0_f32);
                }

                if in_scope_total > specimens.len() {
                    ui.add_space(2.0_f32);
                    ui.label(
                        RichText::new(format!(
                            "Showing {} most recent of {} in-scope artifacts — browse all in the left library shelf or press Ctrl+K / Ctrl+F.",
                            specimens.len(),
                            number(in_scope_total as u64)
                        ))
                        .size(11.5_f32)
                        .color(palette.muted),
                    );
                }
            });

        if show_active {
            self.retired_assets = false;
            self.artifact_folders.directory.clear();
        }
        if clear_dir {
            self.artifact_folders.directory.clear();
        }
        if clear_filter {
            self.asset_filter.clear();
        }
        if let Some(reference) = open_ref {
            self.open_resource(ui.ctx(), reference);
        }
    }
    pub(super) fn activity_dock(&mut self, ctx: &egui::Context) {
        let panel = egui::TopBottomPanel::bottom("studio-activity-dock")
            .resizable(true)
            .default_height(self.layout.bottom_height)
            .height_range(100.0_f32..=420.0_f32)
            .frame(theme::panel(ctx))
            .show(ctx, |ui| {
                let p = theme::palette(ui);
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Activity");
                    for (index, label) in ["All", "Tool results", "Problems"].into_iter().enumerate() {
                        ui.selectable_value(&mut self.activity_filter, index, label);
                    }
                    ui.weak("Process outcomes are separate from artifact quality.");
                });
                let mut open_resource: Option<String> = None;
                let mut open_rejection: Option<i64> = None;
                for (actor, recovery) in self
                    .snapshot
                    .inference_recovery
                    .iter()
                    .filter(|(actor, _)| !self.participation(actor).is_null())
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(p.ink(theme::ACCENT), self.label(actor));
                        ui.strong(self.persona_state(actor));
                        ui.weak("Fresh inference only; pauses and stops still apply.");
                        if ui.small_button("Inspect failed attempt").clicked() {
                            open_resource = Some(s(recovery, "failed_receipt").into());
                        }
                    });
                }
                for effect in self
                    .snapshot
                    .active_effects
                    .iter()
                    .filter(|e| e["work"] == self.work)
                {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(p.ink(theme::ACCENT), self.label(s(effect, "actor")));
                        ui.label(s(effect, "tool"));
                        ui.strong(match s(effect, "state") {
                            "pending" => "Queued",
                            "dispatched" => "Running",
                            "uncertain" => "Outcome uncertain",
                            state => state,
                        });
                        if ui.small_button("Inspect request").clicked() {
                            open_resource = Some(s(effect, "operation").into());
                        }
                        if let Some(job) = effect["job"].as_str() {
                            if let Some(started) = effect["started"].as_i64() {
                                ui.weak(format!("{}s since launch", ai_personas::neural::now().saturating_sub(started)));
                            }
                            if !effect["cancellation"].is_null() {
                                ui.weak("Cancellation requested");
                            }
                            if ui.small_button("Inspect job").clicked() {
                                open_resource = Some(job.into());
                            }
                        }
                    });
                }
                let rows: Vec<usize> = self
                    .events
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|&(_, e)| e["work"] == self.work && match self.activity_filter {
                        1 => e["kind"] == "tool_result",
                        2 => e["tool_outcome"]["problem"] == true || matches!(s(e, "kind"), "provider_failure" | "decision_rejected" | "uncertain_effect" | "uncertain_job"),
                        _ => true,
                    })
                    .map(|(idx, _)| idx)
                    .collect();
                egui::ScrollArea::vertical()
                    .id_salt(("activity-events", self.work.as_str(), self.activity_filter))
                    .auto_shrink([false, false])
                    .show_rows(ui, 28.0_f32, rows.len(), |ui, range| {
                        for i in range {
                            let e = &self.events[rows[i]];
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(time_label(e["created"].as_i64().unwrap_or(0)))
                                        .monospace()
                                        .size(11.0_f32)
                                        .weak(),
                                );
                                let ev_actor = s(e, "actor");
                                if self.is_persona(ev_actor) {
                                    let (s_rect, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    let wf = (!self.work.is_empty()).then_some(self.work.as_str());
                                    self.paint_persona_sigil(ui, s_rect, ev_actor, wf);
                                }
                                ui.label(
                                    RichText::new(self.label(ev_actor))
                                        .size(12.0_f32)
                                        .color(p.ink(self.color(ev_actor))),
                                );
                                if e["kind"] == "tool_result" {
                                    ui.label(RichText::new(s(&e["body"], "tool")).size(12.0_f32));
                                    let result = &e["tool_outcome"];
                                    if let Some(ms) = result["elapsed_milliseconds"].as_u64() {
                                        ui.weak(format!("{:.1}s", ms as f64 / 1000.0_f64));
                                    }
                                    if matches!(e["body"]["tool"].as_str(), Some("compute.run" | "compute.inspect")) {
                                        if let Some(program) = result["program"].as_str() {
                                            let label = result["program_format"]
                                                .as_str()
                                                .map_or("Program ↗".to_owned(), |f| format!("Program .{f} ↗"));
                                            if ui.small_button(label).on_hover_text(program).clicked() {
                                                open_resource = Some(program.into());
                                            }
                                        }
                                    }
                                    if e["body"]["tool"] == "geometry.render" {
                                        for (key, label) in [("source", "Source"), ("mesh", "Mesh")] {
                                            if let Some(reference) = result[key].as_str() {
                                                if ui.small_button(label).on_hover_text(reference).clicked() {
                                                    open_resource = Some(reference.into());
                                                }
                                            }
                                        }
                                    }
                                    let operation = s(&e["body"], "operation");
                                    let inspect_hover = if operation.is_empty() {
                                        "Open the exact retained result, including its input and observations.".to_owned()
                                    } else {
                                        format!("Open the exact retained result ({operation}), including its input and observations.")
                                    };
                                    if ui.small_button("Inspect result").on_hover_text(inspect_hover).clicked() {
                                        open_resource = Some(s(result, "result").into());
                                    }
                                    let outcome_label = s(result, "label");
                                    let outcome_color = if result["problem"] == true {
                                        ui.visuals().error_fg_color
                                    } else {
                                        p.ink(TEAL)
                                    };
                                    if !outcome_label.is_empty() {
                                        let hover = if operation.is_empty() {
                                            outcome_label.to_owned()
                                        } else {
                                            format!("{outcome_label}\n{operation}")
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(outcome_label)
                                                    .size(12.0_f32)
                                                    .color(outcome_color),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(hover);
                                    } else if !operation.is_empty() {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(operation).size(11.0_f32).weak(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(operation);
                                    }
                                    return;
                                }
                                let label = if e["kind"] == "control_changed" {
                                    let scope = s(&e["body"], "scope");
                                    let label = match scope {
                                        "global" => "Workspace", "admission" => "Scheduling",
                                        _ if scope.starts_with("work:") => "Task",
                                        _ if scope.starts_with("persona:") => "Persona",
                                        _ => "Background job",
                                    };
                                    format!("{label} · {}", title(s(&e["body"], "state")))
                                } else { title(s(e, "kind")) };
                                ui.label(RichText::new(label).size(12.0_f32));
                                if e["kind"] == "decision_rejected" && ui.small_button("Inspect rejected response").clicked() {
                                    open_rejection = Some(e["event"].as_i64().unwrap_or_default());
                                }
                                let control = e["body"]["control"].as_str().filter(|_| e["kind"] == "control_changed");
                                if ui.small_button(if control.is_some() { "Inspect control" } else { "Inspect event" }).clicked() {
                                    open_resource = Some(control.map(str::to_owned).unwrap_or_else(|| format!("object:{}", s(e, "digest"))));
                                }
                                let detail = ["text", "reason", "error"].into_iter().map(|key| s(&e["body"], key)).find(|text| !text.is_empty()).unwrap_or("");
                                if !detail.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(excerpt(detail, 180))
                                                .size(12.0_f32)
                                                .weak(),
                                        )
                                        .truncate(),
                                    );
                                }
                            });
                        }
                    });
                if let Some(reference) = open_resource {
                    self.open_resource(ctx, reference);
                }
                if let Some(seq) = open_rejection {
                    self.open_rejection(ctx, seq);
                }
            });
        self.layout.bottom_height = panel.response.rect.height();
    }
}
