use super::*;
use ai_personas::neural::{accounting, footprint};
use std::{
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
};

#[derive(Default)]
pub(super) struct Panel {
    storage: bool,
    gaps_only: bool,
    selected_call: Option<String>,
    scope: Option<String>,
    pending: Option<Receiver<Result<Value, String>>>,
    report: Option<Value>,
    error: Option<String>,
}

impl Panel {
    fn load(&mut self, ctx: &egui::Context, root: &Path, work: &str) {
        let root = root.to_owned();
        let work = work.to_owned();
        let storage = self.storage;
        let ctx = ctx.clone();
        let (sender, receiver) = mpsc::channel();
        self.pending = Some(receiver);
        self.report = None;
        self.error = None;
        std::thread::spawn(move || {
            let report = data::open(&root)
                .and_then(|db| {
                    if storage {
                        footprint::observe(&db, &root, &[])
                    } else {
                        accounting::activity(&db, &work)
                    }
                })
                .map_err(|e| e.to_string());
            let _ = sender.send(report);
            ctx.request_repaint();
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        work: &mut String,
        activities: &[(String, String)],
        status: &Value,
        sigils: &BTreeMap<String, design::PersonaSigilSpec>,
        workspace_assessments: usize,
    ) -> Option<String> {
        eyebrow(ui, "Telemetry & storage");
        ui.label(design::display("Usage", 26.0_f32).color(theme::palette(ui).text));
        let row_w = ui.available_width();
        let refresh = ui
            .horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.storage, false, "Selected activity");
                ui.selectable_value(&mut self.storage, true, "Workspace storage");
                if !self.storage && activities.len() > 1 {
                    ui.add_space(8.0_f32);
                    let max_w = if ui.available_width() >= 180.0_f32 {
                        ui.available_width()
                    } else {
                        row_w.max(120.0_f32)
                    };
                    let wide = row_w >= 680.0_f32 && max_w >= 350.0_f32;
                    let picker_w = (if wide { 350.0_f32 } else { 260.0_f32 }).min(max_w);
                    let text_limit = if wide { 54 } else { 36 };
                    let dropdown_limit = if wide { 64 } else { 48 };
                    let full_title = activities
                        .iter()
                        .find(|(id, _)| id == work)
                        .map(|(_, t)| t.as_str());
                    let current = full_title
                        .map(|t| home::short_text(t, text_limit))
                        .unwrap_or_else(|| "Choose activity…".into());
                    let combo = egui::ComboBox::from_id_salt("usage-activity-picker")
                        .selected_text(current)
                        .width(picker_w)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for (id, title) in activities {
                                ui.selectable_value(
                                    work,
                                    id.clone(),
                                    home::short_text(title, dropdown_limit),
                                )
                                .on_hover_text(title);
                            }
                        });
                    if let Some(title) = full_title {
                        combo.response.on_hover_text(title);
                    }
                }
                ui.add_space(8.0_f32);
                ui.small_button("Refresh").clicked()
            })
            .inner;
        if !self.storage && work.is_empty() {
            self.scope = None;
            self.pending = None;
            self.report = None;
            let p = theme::palette(ui);
            ui.add_space(10.0_f32);
            card(ui)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, p.border))
                .inner_margin(egui::Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    let inner_w = (ui.available_width() - 2.0_f32).max(0.0_f32);
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    if activities.is_empty() {
                        ui.label(
                            RichText::new("No activity usage yet")
                                .size(15.0_f32)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "No activities yet — start a task or conversation to inspect token usage and prompt cache efficiency.",
                                )
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Switch to Workspace storage above to inspect retained database and file bytes.",
                                )
                                .small()
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                    } else {
                        ui.label(
                            RichText::new("No activity selected")
                                .size(15.0_f32)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Select an activity to inspect token usage, prompt cache efficiency, and call receipts.",
                                )
                                .color(p.muted),
                            )
                            .wrap(),
                        );
                    }
                });
            return None;
        }
        let scope = if self.storage {
            String::from("workspace storage")
        } else {
            work.clone()
        };
        if self.scope.as_ref() != Some(&scope) || refresh {
            if self.scope.as_ref() != Some(&scope) {
                self.selected_call = None;
                self.gaps_only = false;
            }
            self.scope = Some(scope);
            self.load(ui.ctx(), root, work);
        }
        if let Some(receiver) = &self.pending {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => {
                    ui.spinner();
                    return None;
                }
                Err(TryRecvError::Disconnected) => Err("Measurement worker closed".to_owned()),
            };
            self.pending = None;
            match result {
                Ok(value) => self.report = Some(value),
                Err(reason) => self.error = Some(reason),
            }
        }
        if let Some(reason) = &self.error {
            ui.colored_label(theme::palette(ui).ink(theme::ACCENT), reason);
        }
        let report = self.report.as_ref()?;
        let mut open = None;
        egui::ScrollArea::vertical()
            .id_salt(("neural-usage", &self.scope))
            .show(ui, |ui| {
                ui.add_space(7.0_f32);
                if self.storage {
                    storage_view(ui, report)
                } else {
                    open = activity_view(
                        ui,
                        work.as_str(),
                        report,
                        status,
                        sigils,
                        workspace_assessments,
                        &mut self.selected_call,
                        &mut self.gaps_only,
                    );
                }
            });
        open
    }
}

fn value_or(v: &Value, fallback: &str) -> String {
    v.as_u64()
        .map(number)
        .unwrap_or_else(|| fallback.to_owned())
}

fn value(v: &Value) -> String {
    value_or(v, "Unreported")
}

fn counted_value(v: &Value, singular: &str, plural: &str) -> String {
    v.as_u64()
        .map(|n| counted(n, singular, plural))
        .unwrap_or_else(|| format!("Unreported {plural}"))
}

fn reasoning_note(v: &Value) -> Option<String> {
    v.as_u64()
        .filter(|&n| n > 0)
        .map(|n| format!("incl. {} reasoning", number(n)))
}

fn fact(ui: &mut Ui, label: &str, detail: String, color: Color32, sub: Option<&str>) {
    let p = theme::palette(ui);
    let ink = p.ink(color);
    let resp = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            let inner_w = (ui.available_width() - 2.0_f32).max(0.0_f32);
            ui.set_min_width(inner_w);
            ui.set_max_width(inner_w);
            ui.add(
                egui::Label::new(
                    RichText::new(label.to_uppercase())
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted)
                        .extra_letter_spacing(0.9_f32),
                )
                .truncate(),
            );
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(detail.as_str())
                        .size(23.0_f32)
                        .strong()
                        .color(ink),
                )
                .truncate(),
            )
            .on_hover_text(if detail == "—" {
                "No calls yet"
            } else {
                detail.as_str()
            });
            if let Some(sub) = sub {
                let text = if sub.is_empty() { " " } else { sub };
                let sub_resp = ui.add(
                    egui::Label::new(RichText::new(text).size(11.5_f32).color(p.muted)).truncate(),
                );
                if !sub.trim().is_empty() {
                    sub_resp.on_hover_text(sub);
                }
            }
        })
        .response;
    let r = resp.rect;
    ui.painter().line_segment(
        [
            egui::pos2(r.left() + 8.0_f32, r.top() + 1.25_f32),
            egui::pos2(r.right() - 8.0_f32, r.top() + 1.25_f32),
        ],
        Stroke::new(2.5_f32, ink),
    );
}

fn connection(call: &Value) -> &str {
    let profile = call["transport_profile"].as_str().unwrap_or("Connection unreported");
    crate::desktop::providers::transport_label(profile).unwrap_or(profile)
}

fn reasoning_receipts(
    ui: &mut Ui,
    report: &Value,
    status: &Value,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
) -> Option<String> {
    let rows = report["reasoning_receipts"].as_array().map(Vec::as_slice).unwrap_or_default();
    ui.strong("Reasoning receipts");
    ui.small("Accepted decisions with verified inputs. Model and effort are provider reports, not current settings.");
    let mut open = None;
    card(ui).show(ui, |ui| {
        if rows.is_empty() {
            ui.weak("No matching receipts yet. Pending and unsuccessful calls remain in the call list.");
        }
        for (i, row) in rows.iter().enumerate() {
            if i != 0 { ui.separator(); }
            ui.push_id(s(row, "last_invocation"), |ui| {
                let actor = s(row, "actor");
                let name = persona_label(status, actor);
                ui.horizontal_top(|ui| {
                    let (mark, hover) = ui.allocate_exact_size(egui::Vec2::splat(34.0_f32), egui::Sense::hover());
                    let fallback = design::PersonaSigilSpec::seeded(actor);
                    let spec = sigils.get(actor).unwrap_or(&fallback);
                    design::persona_sigil(ui, mark, name, persona_color(actor), spec);
                    hover.on_hover_text(actor);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(name).on_hover_text(actor);
                            let count = row["calls"].as_u64().unwrap_or_default();
                            ui.weak(counted(count, "call", "calls"));
                            if ui.link("Receipt ↗").on_hover_text(format!("Open the most recently prepared call in this group\n{}", s(row, "last_invocation"))).clicked() {
                                open = row["last_receipt"].as_str().map(str::to_owned);
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label(row["reported_model"].as_str().unwrap_or("Model unreported"));
                            theme::badge(ui, row["reported_effort"].as_str().unwrap_or("Effort unreported"), theme::palette(ui).muted);
                            ui.small(connection(row)).on_hover_text(s(row, "transport_profile"));
                        });
                    });
                });
            });
        }
    });
    open
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CallKind {
    Decision,
    Appraisal,
    Comparison,
}

#[derive(Default, Clone, Copy)]
struct KindStats {
    count: u64,
    tokens: u64,
    reported_tokens: u64,
}

#[derive(Default, Clone, Copy)]
struct CacheStats {
    input_tokens: u64,
    cached_tokens: u64,
    reported_calls: u64,
    total_calls: u64,
}

impl CacheStats {
    fn observe(&mut self, usage: &Value) {
        self.total_calls += 1;
        if let (Some(input), Some(cached)) = (
            usage["input_tokens"].as_u64(),
            usage["cached_input_tokens"].as_u64(),
        ) {
            self.reported_calls += 1;
            self.input_tokens = self.input_tokens.saturating_add(input);
            self.cached_tokens = self.cached_tokens.saturating_add(cached.min(input));
        }
    }

    fn from_totals(totals: &Value, call_count: u64) -> Self {
        let input_sum = totals["input_tokens"]["sum"].as_u64();
        let cached_sum = totals["cached_input_tokens"]["sum"].as_u64();
        let reported = totals["cached_input_tokens"]["reported"]
            .as_u64()
            .unwrap_or(0)
            .min(totals["input_tokens"]["reported"].as_u64().unwrap_or(0));
        match (input_sum, cached_sum) {
            (Some(input), Some(cached)) => {
                let reported_calls = reported.max(1);
                Self {
                    input_tokens: input,
                    cached_tokens: cached.min(input),
                    reported_calls,
                    total_calls: call_count.max(reported_calls),
                }
            }
            _ => Self {
                total_calls: call_count,
                ..Self::default()
            },
        }
    }

    fn ratio(self) -> Option<f64> {
        if self.reported_calls == 0 || self.input_tokens == 0 {
            None
        } else {
            Some((self.cached_tokens as f64 / self.input_tokens as f64).clamp(0.0_f64, 1.0_f64))
        }
    }
}

#[derive(Default, Clone, Copy)]
struct ActorStats {
    calls: u64,
    total_tokens: u64,
    output_tokens: u64,
    reported_tokens: u64,
    cache: CacheStats,
}

fn cache_tone(ratio: f64, muted: Color32) -> Color32 {
    if ratio >= 0.60_f64 {
        theme::GREEN
    } else if ratio >= 0.25_f64 {
        CACHED
    } else if ratio > 0.0_f64 {
        theme::ACCENT
    } else {
        muted
    }
}

fn cache_percent_label(ratio: f64) -> String {
    let pct = (ratio * 100.0_f64).clamp(0.0_f64, 100.0_f64);
    if pct <= 0.0_f64 {
        "0%".to_owned()
    } else if pct >= 99.95_f64 {
        "100%".to_owned()
    } else if pct < 10.0_f64 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    }
}

fn cache_hover_text(subject: &str, stats: CacheStats) -> String {
    match stats.ratio() {
        Some(ratio) => {
            let pct = ratio * 100.0_f64;
            let scope = if stats.reported_calls < stats.total_calls {
                format!(
                    " across {}/{}",
                    number(stats.reported_calls),
                    counted(stats.total_calls, "call", "calls"),
                )
            } else {
                format!(" across {}", counted(stats.reported_calls, "call", "calls"))
            };
            format!(
                "{subject}: {pct:.1}% cached ({} of {}{scope}).\nCached input tokens are included in reported input tokens.",
                number(stats.cached_tokens),
                counted(stats.input_tokens, "input token", "input tokens"),
            )
        }
        None if stats.total_calls == 0 => format!(
            "{subject}: no model calls have been recorded for this activity yet."
        ),
        None => format!(
            "{subject}: unavailable — provider receipts have not reported both cached and total input tokens."
        ),
    }
}

fn pill(ui: &mut Ui, text: &str, color: Color32, min_width: f32) -> egui::Response {
    let ink = theme::palette(ui).ink(color);
    let galley = egui::WidgetText::from(
        RichText::new(text)
            .monospace()
            .size(11.5_f32)
            .strong()
            .color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad_x = 7.0_f32;
    let pad_y = 2.0_f32;
    let width = (galley.size().x + pad_x * 2.0_f32).max(min_width);
    let height = (galley.size().y + pad_y * 2.0_f32).max(18.0_f32);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let radius = height * 0.5_f32;
    ui.painter()
        .rect_filled(rect, radius, ink.gamma_multiply(0.11_f32));
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(0.75_f32, ink.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(pos, galley, ink);
    response
}

fn persona_epoch(status: &Value, id: &str) -> Option<u64> {
    status["personas"]
        .as_array()?
        .iter()
        .find(|p| p["body"]["id"] == id)
        .and_then(|p| p["body"]["epoch"].as_u64())
        .filter(|&e| e > 0)
}

fn epoch_pill(ui: &mut Ui, epoch: u64, color: Color32) {
    let ink = theme::palette(ui).ink(color);
    let galley = egui::WidgetText::from(
        RichText::new(format!("E{epoch}"))
            .monospace()
            .size(10.5_f32)
            .strong()
            .color(ink),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad_x = 5.0_f32;
    let pad_y = 1.5_f32;
    let width = galley.size().x + pad_x * 2.0_f32;
    let height = (galley.size().y + pad_y * 2.0_f32).max(16.0_f32);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let radius = 5.0_f32;
    ui.painter()
        .rect_filled(rect, radius, ink.gamma_multiply(0.11_f32));
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(0.75_f32, ink.gamma_multiply(0.30_f32)),
        egui::StrokeKind::Inside,
    );
    let pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5_f32,
        rect.center().y - galley.size().y * 0.5_f32,
    );
    ui.painter().galley(pos, galley, ink);
    response.on_hover_text(format!("Active character epoch {epoch}"));
}

fn cache_bar(
    ui: &mut Ui,
    width: f32,
    height: f32,
    ratio: Option<f64>,
    tone: Color32,
    hover: &str,
) {
    let p = theme::palette(ui);
    let radius = height * 0.5_f32;
    let (track, response) =
        ui.allocate_exact_size(egui::vec2(width.max(0.0_f32), height), egui::Sense::hover());
    ui.painter().rect_filled(track, radius, p.field);
    ui.painter().rect_stroke(
        track,
        radius,
        Stroke::new(0.5_f32, p.border.gamma_multiply(0.7_f32)),
        egui::StrokeKind::Inside,
    );
    if let Some(r) = ratio {
        let clamped = r.clamp(0.0_f64, 1.0_f64) as f32;
        if clamped > 0.0_f32 && track.width() > 0.0_f32 {
            let fill_w = (track.width() * clamped)
                .max(height.min(track.width()))
                .min(track.width());
            let fill = egui::Rect::from_min_size(track.min, egui::vec2(fill_w, track.height()));
            ui.painter()
                .rect_filled(fill, radius, p.ink(tone).gamma_multiply(0.86_f32));
        }
    }
    response.on_hover_text(hover);
}

fn call_kind(call: &Value) -> CallKind {
    let mode = s(call, "mode");
    let id = s(call, "id");
    if mode == "pre_decision_appraisal" || mode == "appraisal" || id.starts_with("appr-") {
        CallKind::Appraisal
    } else if mode == "assessment"
        || id.starts_with("probe-")
        || s(call, "state").starts_with("probe_")
    {
        CallKind::Comparison
    } else {
        CallKind::Decision
    }
}

fn call_mode_label(call: &Value) -> String {
    let mode = s(call, "mode");
    if !mode.is_empty() {
        return title(mode);
    }
    match call_kind(call) {
        CallKind::Appraisal => "Pre-decision appraisal".into(),
        CallKind::Comparison => "Behavioral comparison".into(),
        CallKind::Decision => "Ordinary decision".into(),
    }
}

fn activity_view(
    ui: &mut Ui,
    work: &str,
    report: &Value,
    status: &Value,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    workspace_assessments: usize,
    selected_call: &mut Option<String>,
    gaps_only: &mut bool,
) -> Option<String> {
    let totals = &report["totals"];
    let p = theme::palette(ui);
    let calls = report["calls"].as_array().map(Vec::as_slice).unwrap_or_default();
    let call_count = report["call_count"].as_u64().unwrap_or(calls.len() as u64);
    let no_calls = call_count == 0;
    let mut by_actor: BTreeMap<&str, ActorStats> = BTreeMap::new();
    let mut overall_cache = CacheStats::default();
    let mut decisions = KindStats::default();
    let mut appraisals = KindStats::default();
    let mut comparisons = KindStats::default();
    let mut init_calls = 0_u64;
    for c in calls {
        let actor = s(c, "actor");
        let entry = by_actor.entry(actor).or_default();
        entry.calls += 1;
        if let Some(tok) = c["usage"]["total_tokens"].as_u64() {
            entry.total_tokens += tok;
            entry.reported_tokens += 1;
        }
        entry.output_tokens += c["usage"]["output_tokens"].as_u64().unwrap_or(0);
        entry.cache.observe(&c["usage"]);
        overall_cache.observe(&c["usage"]);

        if s(c, "mode") == "initialization" {
            init_calls += 1;
        }
        let bucket = match call_kind(c) {
            CallKind::Decision => &mut decisions,
            CallKind::Appraisal => &mut appraisals,
            CallKind::Comparison => &mut comparisons,
        };
        bucket.count += 1;
        if let Some(tok) = c["usage"]["total_tokens"].as_u64() {
            bucket.tokens += tok;
            bucket.reported_tokens += 1;
        }
    }
    if overall_cache.reported_calls == 0 {
        overall_cache = CacheStats::from_totals(totals, call_count);
    }

    let missing_label = if no_calls { "—" } else { "Unreported" };
    let output_sub = reasoning_note(&totals["reasoning_tokens"]["sum"]);
    let cards = [
        ("Reported tokens", &totals["total_tokens"]["sum"], p.text, None),
        ("Reported input", &totals["input_tokens"]["sum"], TEAL, None),
        (
            "Reported output",
            &totals["output_tokens"]["sum"],
            PURPLE,
            output_sub.as_deref(),
        ),
        ("Recorded calls", &report["call_count"], theme::ACCENT, None),
    ];
    let columns = if ui.available_width() < 760.0_f32 { 2 } else { 4 };
    for (row_idx, group) in cards.chunks(columns).enumerate() {
        if row_idx > 0 {
            ui.add_space(6.0_f32);
        }
        let row_has_sub = group.iter().any(|(_, _, _, sub)| sub.is_some());
        ui.columns(group.len(), |cols| {
            for (column, &(label, quantity, color, sub)) in cols.iter_mut().zip(group) {
                let tone = if no_calls && !quantity.is_u64() {
                    p.muted
                } else {
                    color
                };
                fact(
                    column,
                    label,
                    value_or(quantity, missing_label),
                    tone,
                    sub.or(if row_has_sub { Some("") } else { None }),
                );
            }
        });
    }
    let cached = &totals["cached_input_tokens"];
    let cost = &totals["actual_cost_microusd"];
    ui.add_space(7.0_f32);
    card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            let overall_ratio = overall_cache.ratio();
            let tone = overall_ratio.map_or(p.muted, |r| cache_tone(r, p.muted));
            let pill_text = overall_ratio.map(cache_percent_label).unwrap_or_else(|| {
                if no_calls {
                    "No calls yet".to_owned()
                } else {
                    "Unreported".to_owned()
                }
            });
            let hover = cache_hover_text("Prompt cache efficiency", overall_cache);
            let detail_text = if overall_ratio.is_some() {
                if overall_cache.reported_calls < overall_cache.total_calls {
                    format!(
                        "{} / {} ({}/{})",
                        number(overall_cache.cached_tokens),
                        counted(overall_cache.input_tokens, "input token", "input tokens"),
                        number(overall_cache.reported_calls),
                        counted(overall_cache.total_calls, "call", "calls"),
                    )
                } else {
                    format!(
                        "{} / {}",
                        number(overall_cache.cached_tokens),
                        counted(overall_cache.input_tokens, "input token", "input tokens"),
                    )
                }
            } else if let Some(n) = cached["sum"].as_u64() {
                format!(
                    "{} reported (included in input)",
                    counted(n, "cached input token", "cached input tokens"),
                )
            } else if no_calls {
                "No model calls recorded yet".to_owned()
            } else {
                "Cached input tokens not reported yet".to_owned()
            };

            let narrow = ui.available_width() < 620.0_f32;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("PROMPT CACHE EFFICIENCY")
                        .monospace()
                        .size(10.5_f32)
                        .color(p.muted)
                        .extra_letter_spacing(0.9_f32),
                );
                pill(ui, &pill_text, tone, 44.0_f32).on_hover_text(hover.as_str());
                if !narrow {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(detail_text.as_str()).small().color(p.muted),
                            )
                            .truncate(),
                        )
                        .on_hover_text(hover.as_str());
                    });
                }
            });
            if narrow {
                ui.small(RichText::new(detail_text.as_str()).color(p.muted))
                    .on_hover_text(hover.as_str());
            }
            ui.add_space(5.0_f32);
            cache_bar(
                ui,
                ui.available_width(),
                7.0_f32,
                overall_ratio,
                tone,
                hover.as_str(),
            );
            ui.add_space(6.0_f32);
            ui.separator();
            ui.add_space(4.0_f32);
            if no_calls {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "No model calls have run for this activity yet. Token usage, cache efficiency, and receipts will appear once calls are recorded.",
                        )
                        .small()
                        .color(p.muted),
                    )
                    .wrap(),
                );
            } else {
                ui.small(format!(
                    "Token total available for {} of {} · {} verified against completed receipts.",
                    number(totals["total_tokens"]["reported"].as_u64().unwrap_or(0)),
                    counted(call_count, "call", "calls"),
                    counted(
                        report["verified_completed_inputs"].as_u64().unwrap_or(0),
                        "input",
                        "inputs",
                    ),
                ));
                if let Some(amount) = cost["sum"].as_u64() {
                    let cost_reported = cost["reported"].as_u64().unwrap_or(0);
                    let cost_missing = cost["missing"].as_u64().unwrap_or(0);
                    ui.small(format!(
                        "Reported charge of {:.6} USD across {} · {} no reported charge.",
                        amount as f64 / 1_000_000.0_f64,
                        counted(cost_reported, "call", "calls"),
                        counted(cost_missing, "call has", "calls have"),
                    ));
                } else {
                    ui.small(if call_count == 1 {
                        "No charge amount is available. This does not mean the call was free."
                    } else {
                        "No charge amount is available. This does not mean the calls were free."
                    });
                }
            }
            let coverage: Vec<_> = [
                ("input_tokens", "Input"),
                ("cached_input_tokens", "Cached input"),
                ("output_tokens", "Output"),
            ]
            .into_iter()
            .filter(|(key, _)| totals[*key]["reported"] != totals["total_tokens"]["reported"])
            .map(|(key, label)| {
                format!(
                    "{label}: {}/{}",
                    number(totals[key]["reported"].as_u64().unwrap_or(0)),
                    counted(call_count, "call", "calls"),
                )
            })
            .collect();
            if !coverage.is_empty() {
                ui.small(RichText::new(coverage.join(" · ")).color(p.muted));
            }
        });
    if !calls.is_empty() && !by_actor.is_empty() {
        ui.add_space(8.0_f32);
        let draw_personas = |ui: &mut Ui, min_h: Option<f32>| -> f32 {
            card(ui)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, p.border))
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                    section(
                        ui,
                        "Per-persona breakdown",
                        &counted(by_actor.len() as u64, "participant", "participants"),
                    );
                    let max_tok = by_actor
                        .values()
                        .map(|v| v.total_tokens)
                        .max()
                        .unwrap_or(0);
                    let max_calls = by_actor
                        .values()
                        .map(|v| v.calls)
                        .max()
                        .unwrap_or(1)
                        .max(1) as f32;
                    let any_cache_reported = by_actor.values().any(|v| v.cache.ratio().is_some());
                    for (idx, (&actor, stats)) in by_actor.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(7.0_f32);
                        }
                        let raw_color = persona_color(actor);
                        let hue = p.ink(raw_color);
                        let name = persona_label(status, actor);
                        let epoch = persona_epoch(status, actor);
                        ui.horizontal_wrapped(|ui| {
                            let (sigil_rect, _) = ui.allocate_exact_size(
                                egui::Vec2::splat(22.0_f32),
                                egui::Sense::hover(),
                            );
                            let fallback = design::PersonaSigilSpec::seeded(actor);
                            let spec = sigils.get(actor).unwrap_or(&fallback);
                            design::persona_sigil(ui, sigil_rect, name, raw_color, spec);
                            ui.label(RichText::new(name).strong().color(hue))
                                .on_hover_text(actor);
                            if let Some(ep) = epoch {
                                epoch_pill(ui, ep, raw_color);
                            }
                            let detail = if stats.reported_tokens > 0 {
                                format!(
                                    "{} · {} tok ({} out)",
                                    counted(stats.calls, "call", "calls"),
                                    number(stats.total_tokens),
                                    number(stats.output_tokens),
                                )
                            } else {
                                format!(
                                    "{} · tokens unreported",
                                    counted(stats.calls, "call", "calls"),
                                )
                            };
                            ui.small(RichText::new(detail).color(p.muted));
                        });
                        let frac = if max_tok > 0 {
                            (stats.total_tokens as f32 / max_tok as f32).clamp(0.02_f32, 1.0_f32)
                        } else {
                            (stats.calls as f32 / max_calls).clamp(0.02_f32, 1.0_f32)
                        };
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 6.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(bar, 3.0_f32, p.field);
                        let fill = egui::Rect::from_min_size(
                            bar.min,
                            egui::vec2(bar.width() * frac, bar.height()),
                        );
                        ui.painter()
                            .rect_filled(fill, 3.0_f32, hue.gamma_multiply(0.82_f32));
                        ui.painter().rect_stroke(
                            bar,
                            3.0_f32,
                            Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                            egui::StrokeKind::Inside,
                        );

                        if any_cache_reported {
                            ui.add_space(3.0_f32);
                            let p_ratio = stats.cache.ratio();
                            let p_tone = p_ratio.map_or(p.muted, |r| cache_tone(r, p.muted));
                            let p_pill = p_ratio
                                .map(cache_percent_label)
                                .unwrap_or_else(|| "Unreported".to_owned());
                            let p_hover = cache_hover_text(
                                &format!("{name} prompt cache efficiency"),
                                stats.cache,
                            );
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Cache").size(11.5_f32).color(p.muted));
                                let bar_w =
                                    (ui.available_width() * 0.24_f32).clamp(44.0_f32, 76.0_f32);
                                cache_bar(ui, bar_w, 5.0_f32, p_ratio, p_tone, p_hover.as_str());
                                pill(ui, &p_pill, p_tone, 42.0_f32)
                                    .on_hover_text(p_hover.as_str());
                                if p_ratio.is_some() && ui.available_width() >= 96.0_f32 {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!(
                                                        "{} / {} in",
                                                        number(stats.cache.cached_tokens),
                                                        number(stats.cache.input_tokens),
                                                    ))
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(p_hover.as_str());
                                        },
                                    );
                                }
                            });
                        }
                    }
                    let natural_h = ui.min_rect().height();
                    if let Some(target) = min_h {
                        if target.is_finite() && target > natural_h {
                            ui.expand_to_include_y(ui.min_rect().top() + target);
                        }
                    }
                    natural_h
                })
                .inner
        };
        let draw_kinds = |ui: &mut Ui, min_h: Option<f32>| -> f32 {
            card(ui)
                .corner_radius(8)
                .stroke(Stroke::new(1.0_f32, p.border))
                .show(ui, |ui| {
                    ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                    section(
                        ui,
                        "Call-kind breakdown",
                        &counted(calls.len() as u64, "call", "calls"),
                    );
                    let kind_rows = [
                        ("Ordinary decisions", decisions, TEAL, init_calls),
                        ("Pre-decision appraisals", appraisals, theme::ACCENT, 0_u64),
                        ("Behavioral comparisons", comparisons, PURPLE, 0_u64),
                    ];
                    let total_calls = calls.len().max(1) as f64;
                    let strip_h = 9.0_f32;
                    let strip_r = 4_u8;
                    let (strip_rect, strip_resp) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), strip_h),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(strip_rect, strip_r, p.field);
                    let active: Vec<(u64, Color32)> = kind_rows
                        .iter()
                        .filter(|&&(_, stats, _, _)| stats.count > 0)
                        .map(|&(_, stats, tone, _)| (stats.count, tone))
                        .collect();
                    if !active.is_empty() && strip_rect.width() > 0.0_f32 {
                        let gap = 2.0_f32;
                        let total_gap = gap * active.len().saturating_sub(1) as f32;
                        let usable = (strip_rect.width() - total_gap).max(0.0_f32);
                        if usable > 0.0_f32 {
                            let min_seg = 4.0_f32.min(usable / active.len() as f32);
                            let raw: Vec<f32> = active
                                .iter()
                                .map(|&(count, _)| {
                                    (usable * (count as f64 / total_calls) as f32).max(min_seg)
                                })
                                .collect();
                            let raw_sum: f32 = raw.iter().sum();
                            let scale = if raw_sum > 0.0_f32 {
                                usable / raw_sum
                            } else {
                                0.0_f32
                            };
                            let mut x = strip_rect.left();
                            let last_idx = active.len() - 1;
                            for (idx, (&(_, tone), &w)) in active.iter().zip(&raw).enumerate() {
                                let right = if idx == last_idx {
                                    strip_rect.right()
                                } else {
                                    (x + (w * scale).max(1.0_f32)).min(strip_rect.right())
                                };
                                if right > x {
                                    let left_r = if idx == 0 { strip_r } else { 1_u8 };
                                    let right_r = if idx == last_idx { strip_r } else { 1_u8 };
                                    let corners = egui::CornerRadius {
                                        nw: left_r,
                                        sw: left_r,
                                        ne: right_r,
                                        se: right_r,
                                    };
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(
                                            egui::pos2(x, strip_rect.top()),
                                            egui::pos2(right, strip_rect.bottom()),
                                        ),
                                        corners,
                                        p.ink(tone).gamma_multiply(0.86_f32),
                                    );
                                }
                                x = (right + gap).min(strip_rect.right());
                            }
                        }
                    }
                    ui.painter().rect_stroke(
                        strip_rect,
                        strip_r,
                        Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                        egui::StrokeKind::Inside,
                    );
                    strip_resp.on_hover_text(format!(
                        "Ordinary decisions: {} ({:.0}%)  ·  Pre-decision appraisals: {} ({:.0}%)  ·  Behavioral comparisons: {} ({:.0}%)",
                        decisions.count,
                        100.0_f64 * decisions.count as f64 / total_calls,
                        appraisals.count,
                        100.0_f64 * appraisals.count as f64 / total_calls,
                        comparisons.count,
                        100.0_f64 * comparisons.count as f64 / total_calls,
                    ));
                    ui.add_space(9.0_f32);
                    for (idx, (label, stats, tone, sub_init)) in kind_rows.into_iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(6.0_f32);
                        }
                        let ink = p.ink(tone);
                        let active_row = stats.count > 0;
                        let share = 100.0_f64 * stats.count as f64 / total_calls;
                        let share_label = if !active_row {
                            "0%".to_owned()
                        } else if share < 1.0_f64 {
                            "<1%".to_owned()
                        } else {
                            format!("{share:.0}%")
                        };
                        ui.horizontal(|ui| {
                            let (dot_rect, _) = ui.allocate_exact_size(
                                egui::vec2(10.0_f32, 18.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                dot_rect.center(),
                                3.5_f32,
                                if active_row {
                                    ink
                                } else {
                                    p.muted.gamma_multiply(0.5_f32)
                                },
                            );
                            let label_max_w = (ui.available_width() - 96.0_f32).max(64.0_f32);
                            ui.scope(|ui| {
                                ui.set_max_width(label_max_w);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(label)
                                            .strong()
                                            .color(if active_row { p.text } else { p.muted }),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(label);
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    pill(
                                        ui,
                                        &number(stats.count),
                                        if active_row { tone } else { p.muted },
                                        34.0_f32,
                                    );
                                    ui.add_space(2.0_f32);
                                    ui.label(
                                        RichText::new(share_label.as_str())
                                            .monospace()
                                            .size(11.5_f32)
                                            .color(if active_row {
                                                p.muted
                                            } else {
                                                p.muted.gamma_multiply(0.7_f32)
                                            }),
                                    );
                                },
                            );
                        });
                        ui.add_space(2.0_f32);
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 5.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(bar, 2.5_f32, p.field);
                        if active_row {
                            let frac = (stats.count as f64 / total_calls) as f32;
                            let fill = egui::Rect::from_min_size(
                                bar.min,
                                egui::vec2(
                                    (bar.width() * frac).max(3.0_f32).min(bar.width()),
                                    bar.height(),
                                ),
                            );
                            ui.painter()
                                .rect_filled(fill, 2.5_f32, ink.gamma_multiply(0.84_f32));
                        }
                        ui.painter().rect_stroke(
                            bar,
                            2.5_f32,
                            Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                            egui::StrokeKind::Inside,
                        );
                        let detail = if !active_row {
                            if idx == 2 && workspace_assessments > 0 {
                                format!(
                                    "None in this task · {} workspace-wide (see Character Lab)",
                                    counted(
                                        workspace_assessments as u64,
                                        "assessment",
                                        "assessments",
                                    ),
                                )
                            } else {
                                "No calls recorded in this task".to_owned()
                            }
                        } else {
                            let tok_note = if stats.reported_tokens > 0 {
                                format!("{} tok", number(stats.tokens))
                            } else {
                                "tokens unreported".to_owned()
                            };
                            if sub_init > 0 {
                                format!("{tok_note} · incl. {sub_init} init")
                            } else {
                                tok_note
                            }
                        };
                        ui.add_space(1.0_f32);
                        ui.label(
                            RichText::new(detail)
                                .size(11.5_f32)
                                .color(if active_row {
                                    p.muted
                                } else {
                                    p.muted.gamma_multiply(0.75_f32)
                                }),
                        );
                    }
                    let natural_h = ui.min_rect().height();
                    if let Some(target) = min_h {
                        if target.is_finite() && target > natural_h {
                            ui.expand_to_include_y(ui.min_rect().top() + target);
                        }
                    }
                    natural_h
                })
                .inner
        };
        if ui.available_width() >= 680.0_f32 {
            let split_h_id = ui.id().with(("usage-split-h", work));
            let prev_h = ui.ctx().data(|d| d.get_temp::<f32>(split_h_id));
            let (mut left_h, mut right_h) = (0.0_f32, 0.0_f32);
            ui.columns(2, |cols| {
                left_h = draw_personas(&mut cols[0], prev_h);
                right_h = draw_kinds(&mut cols[1], prev_h.or(Some(left_h)));
            });
            let max_h = left_h.max(right_h);
            if max_h.is_finite()
                && max_h > 0.0_f32
                && prev_h.is_none_or(|prev| (prev - max_h).abs() > 0.5_f32)
            {
                ui.ctx().data_mut(|d| d.insert_temp(split_h_id, max_h));
                ui.ctx().request_repaint();
            }
        } else {
            draw_personas(ui, None);
            ui.add_space(8.0_f32);
            draw_kinds(ui, None);
        }
        ui.add_space(4.0_f32);
    }
    let gaps = calls.iter().filter(|c| reporting_gap(c)).count();
    if gaps == 0 {
        *gaps_only = false;
    }
    if gaps > 0 {
        ui.add_space(2.0_f32);
        let accent = p.ink(theme::ACCENT);
        let label = if *gaps_only {
            "← Full usage report".to_owned()
        } else {
            format!("Inspect reporting gaps · {gaps}")
        };
        let button = egui::Button::new(
            RichText::new(label)
                .size(theme::SMALL_TEXT)
                .strong()
                .color(if *gaps_only { p.text } else { accent }),
        )
        .fill(if *gaps_only { p.selection } else { p.header })
        .stroke(Stroke::new(
            1.0_f32,
            if *gaps_only {
                p.accent
            } else {
                p.border.lerp_to_gamma(accent, 0.40_f32)
            },
        ))
        .corner_radius(6.0_f32);
        if ui
            .add(button)
            .on_hover_text(if *gaps_only {
                "Return to the full activity usage report"
            } else {
                "Filter the call list to calls missing token counts or verified inputs"
            })
            .clicked()
        {
            *gaps_only = !*gaps_only;
            *selected_call = if *gaps_only && gaps == 1 {
                calls
                    .iter()
                    .find(|c| reporting_gap(c))
                    .and_then(|c| c["id"].as_str())
                    .map(str::to_owned)
            } else {
                None
            };
        }
    }
    ui.separator();
    if *gaps_only {
        ui.strong("Reporting gaps");
        ui.small("Calls missing token counts or verified inputs. The figures above still cover the whole activity.");
        return call_list(ui, calls, status, selected_call, true);
    }
    let mut open = reasoning_receipts(ui, report, status, sigils);
    ui.add_space(6.0_f32);
    let sources = report["text_sources"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    section(
        ui,
        "Text supplied to verified calls",
        &counted(sources.len() as u64, "exact source", "exact sources"),
    );
    for source in sources {
        let reference = s(source, "reference");
        ui.horizontal(|ui| {
            if ui.small_button("Open ↗").on_hover_text(reference).clicked() {
                open = Some(reference.into());
            }
            if let Some(path) = source["path"].as_str() {
                let hover = if reference.is_empty() || reference == path {
                    path.to_owned()
                } else {
                    format!("{path}\n{reference}")
                };
                ui.add(egui::Label::new(RichText::new(path).strong()).truncate())
                    .on_hover_text(hover);
            } else {
                ui.add(
                    egui::Label::new(RichText::new(excerpt(reference, 44)).monospace()).truncate(),
                )
                .on_hover_text(reference);
            }
        });
        ui.small(format!(
            "{}  ·  {}  ·  {}",
            counted_value(&source["appearances"], "appearance", "appearances"),
            counted_value(
                &source["text_bytes_with_repeats"],
                "byte supplied",
                "bytes supplied",
            ),
            counted_value(
                &source["unique_covered_bytes"],
                "distinct byte covered",
                "distinct bytes covered",
            ),
        ));
    }
    if sources.is_empty() {
        ui.weak("No text resource bodies in the verified inputs.");
    }
    let images = report["verified_image_bytes_with_repeats"]
        .as_u64()
        .unwrap_or_default();
    if images > 0 {
        ui.label(counted(images, "image byte supplied", "image bytes supplied"));
    }
    if let Some(tools) = report["tool_results"].as_object().filter(|o| !o.is_empty()) {
        ui.collapsing("Local tool results and scans", |ui| {
            for (tool, result) in tools {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(tool);
                    ui.label(counted_value(&result["results"], "result", "results"));
                    for (key, singular, plural) in [
                        (
                            "scanned_text_bytes",
                            "text byte scanned",
                            "text bytes scanned",
                        ),
                        (
                            "scanned_revisions",
                            "revision examined",
                            "revisions examined",
                        ),
                    ] {
                        if let Some(measure) = result.get(key) {
                            ui.weak(counted_value(&measure["sum"], singular, plural));
                            if let Some(missing) =
                                measure["missing"].as_u64().filter(|&n| n > 0)
                            {
                                ui.weak(counted(missing, "missing count", "missing counts"));
                            }
                        }
                    }
                });
            }
        });
    }
    ui.separator();
    section(
        ui,
        "Call receipts",
        &format!("{} recorded", number(call_count)),
    );
    if calls.is_empty() {
        card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "No call receipts recorded yet. Model calls and their verified inputs will appear here once personas run on this activity.",
                        )
                        .color(p.muted),
                    )
                    .wrap(),
                );
            });
        open
    } else {
        call_list(ui, calls, status, selected_call, false).or(open)
    }
}

fn reporting_gap(c: &Value) -> bool {
    c["input_evidence"] != "verified_completed_input" ||
        ["total_tokens", "input_tokens", "output_tokens", "cached_input_tokens"].iter().any(|k| !c["usage"][*k].is_u64())
}

fn call_list(ui: &mut Ui, calls: &[Value], status: &Value, selected_call: &mut Option<String>, gaps_only: bool) -> Option<String> {
    let mut open = None;
    let p = theme::palette(ui);
    let max = calls
        .iter()
        .filter_map(|c| {
            c["usage"]["input_tokens"]
                .as_u64()?
                .checked_add(c["usage"]["output_tokens"].as_u64()?)
        })
        .max()
        .unwrap_or(1)
        .max(1);
    let chartable = |c: &Value| c["usage"]["input_tokens"].is_u64() && c["usage"]["output_tokens"].is_u64();
    if calls.iter().any(|c| chartable(c) && (!gaps_only || reporting_gap(c))) {
        ui.horizontal_wrapped(|ui| {
            for (label, color) in [
                ("Input", TEAL),
                ("Cached input", CACHED),
                ("Output", PURPLE),
            ] {
                ui.colored_label(p.ink(color), "■");
                ui.small(label);
            }
        });
    }
    for (i, call) in calls.iter().enumerate().rev() {
        if gaps_only && !reporting_gap(call) { continue; }
        let id = s(call, "id");
        ui.push_id(id, |ui| {
            let expanded = selected_call.as_deref() == Some(id);
            ui.horizontal_wrapped(|ui| {
                let choose = ui
                    .selectable_label(expanded, format!("{}   {}", i + 1, persona_label(status, s(call, "actor"))))
                    .on_hover_text(id)
                    .clicked();
                let bar = chartable(call) && token_bar(ui, &call["usage"], max);
                if choose || bar {
                    *selected_call = if expanded { None } else { Some(id.to_owned()) };
                }
                ui.label(
                    call["usage"]["total_tokens"]
                        .as_u64()
                        .map_or_else(|| "No token total".into(), |n| counted(n, "token", "tokens")),
                );
                theme::badge(ui, &title(s(call, "state")), p.muted);
                if call["mode"].is_string() && ui.small_button("Local input ↗").clicked() {
                    open = Some(s(call, "snapshot").into());
                }
                if let Some(receipt) = call["receipt"].as_str() {
                    if ui.small_button("Receipt ↗").clicked() {
                        open = Some(receipt.into());
                    }
                }
            });
            if selected_call.as_deref() == Some(id) {
                ui.indent("call-details", |ui| {
                    ui.small(format!(
                        "{}  ·  {}  ·  {}",
                        call_mode_label(call),
                        time_label(call["created"].as_i64().unwrap_or_default()),
                        connection(call)
                    ));
                    if call["receipt_problem"].is_string() {
                        ui.small("No provider measurements attributed to this call.");
                        return;
                    }
                    ui.small(format!("Provider report: {} · {}",
                        call["reported_model"].as_str().unwrap_or("model unreported"),
                        call["reported_effort"].as_str().unwrap_or("effort unreported")));
                    let reasoning = reasoning_note(&call["usage"]["reasoning_tokens"])
                        .map(|n| format!(" ({n})"))
                        .unwrap_or_default();
                    ui.label(format!(
                        "{} input  ·  {} cached  ·  {}{reasoning}",
                        value(&call["usage"]["input_tokens"]),
                        value(&call["usage"]["cached_input_tokens"]),
                        counted_value(
                            &call["usage"]["output_tokens"],
                            "output token",
                            "output tokens",
                        ),
                    ));
                    for source in call["sources"].as_array().into_iter().flatten() {
                        let reference = s(source, "reference");
                        let range = if let Some(range) = source["range"].as_array() {
                            format!("  ·  bytes {}–{}", range[0], range[1])
                        } else {
                            String::new()
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.monospace(s(source, "via"));
                            ui.small(format!("{}{range}", excerpt(reference, 37)))
                                .on_hover_text(reference);
                        });
                    }
                });
            }
            if call["input_evidence"] != "verified_completed_input" {
                ui.weak(title(s(call, "input_evidence")));
            }
            for key in ["receipt_problem", "input_problem"] {
                if let Some(reason) = call[key].as_str() { ui.label(reason); }
            }
        });
    }
    open
}

const CACHED: Color32 = Color32::from_rgb(102, 154, 208);

fn token_bar(ui: &mut Ui, usage: &Value, max: u64) -> bool {
    let p = theme::palette(ui);
    let width = (ui.available_width() * 0.29_f32).clamp(64.0_f32, 190.0_f32);
    let (bounds, response) =
        ui.allocate_exact_size(egui::vec2(width, 12.0_f32), egui::Sense::click());
    let track = bounds.shrink2(egui::vec2(0.0_f32, 2.0_f32));
    ui.painter().rect_filled(track, 2.0_f32, p.field);
    if let (Some(input), Some(output)) = (
        usage["input_tokens"].as_u64(),
        usage["output_tokens"].as_u64(),
    ) {
        let cached = usage["cached_input_tokens"]
            .as_u64()
            .filter(|n| *n <= input);
        let mut x = track.left();
        for (tokens, color) in [
            (input - cached.unwrap_or(0), TEAL),
            (cached.unwrap_or(0), CACHED),
            (output, PURPLE),
        ] {
            if tokens == 0 {
                continue;
            }
            let right = x + width * (tokens as f64 / max as f64) as f32;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x, track.top()),
                    egui::pos2(right, track.bottom()),
                ),
                0.0_f32,
                p.ink(color),
            );
            x = right;
        }
    }
    let reasoning = reasoning_note(&usage["reasoning_tokens"])
        .map(|n| format!(" ({n})"))
        .unwrap_or_default();
    response
        .on_hover_text(format!(
            "{}, including {} cached. {}{reasoning}. Select to inspect this call.",
            counted_value(&usage["input_tokens"], "input token", "input tokens"),
            value(&usage["cached_input_tokens"]),
            counted_value(&usage["output_tokens"], "output token", "output tokens"),
        ))
        .clicked()
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0_f64)
    } else if bytes >= 1_048_576 {
        format!("{:.2} MB", bytes as f64 / 1_048_576.0_f64)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0_f64)
    } else {
        format!("{bytes} B")
    }
}

fn storage_view(ui: &mut Ui, report: &Value) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let all = &report["distinct_object_payload"];
    let known_bytes = report["known_workspace_file_bytes"].as_u64();
    let payload_bytes = all["payload_bytes"].as_u64();
    let distinct_objects = all["distinct_objects"].as_u64();
    let outputs = &report["private_provider_output"];
    let private_receipts = outputs["receipts"].as_u64().unwrap_or(0);
    let private_bytes = outputs["payload_bytes"].as_u64().unwrap_or(0);

    let known_display = known_bytes.map(human_bytes).unwrap_or_else(|| "Unreported".into());
    let known_sub = known_bytes.map(|b| format!("{} bytes on disk", number(b)));
    let payload_display = payload_bytes.map(human_bytes).unwrap_or_else(|| "Unreported".into());
    let payload_sub = match (payload_bytes, distinct_objects) {
        (Some(b), Some(o)) => Some(format!(
            "{} B · {}",
            number(b),
            counted(o, "distinct object", "distinct objects")
        )),
        (Some(b), None) => Some(format!("{} bytes", number(b))),
        _ => None,
    };

    let (third_label, third_val, third_color, third_sub) = if private_receipts > 0 {
        (
            "Private outputs",
            human_bytes(private_bytes),
            theme::ACCENT,
            Some(format!(
                "{} B · {}",
                number(private_bytes),
                counted(private_receipts, "receipt", "receipts")
            )),
        )
    } else if let (Some(k), Some(r)) = (known_bytes, payload_bytes) {
        let overhead = k.saturating_sub(r);
        let pct = if k > 0 {
            100.0_f64 * (r as f64) / (k as f64)
        } else {
            0.0_f64
        };
        (
            "SQLite indexes & WAL",
            human_bytes(overhead),
            p.amber,
            Some(format!("{pct:.0}% object payload density")),
        )
    } else {
        (
            "Distinct objects",
            value(&all["distinct_objects"]),
            theme::BLUE,
            Some("Content-addressed store".to_owned()),
        )
    };

    let stat_cols = if ui.available_width() >= 640.0_f32 { 3 } else { 1 };
    if stat_cols == 3 {
        ui.columns(3, |cols| {
            fact(&mut cols[0], "Workspace files", known_display.clone(), TEAL, known_sub.as_deref());
            fact(&mut cols[1], "Retained objects", payload_display.clone(), PURPLE, payload_sub.as_deref());
            fact(&mut cols[2], third_label, third_val.clone(), third_color, third_sub.as_deref());
        });
    } else {
        fact(ui, "Workspace files", known_display, TEAL, known_sub.as_deref());
        ui.add_space(6.0_f32);
        fact(ui, "Retained objects", payload_display, PURPLE, payload_sub.as_deref());
        ui.add_space(6.0_f32);
        fact(ui, third_label, third_val, third_color, third_sub.as_deref());
    }

    let unknown = report["workspace_files_with_unknown_size"]
        .as_u64()
        .unwrap_or(0);
    if unknown > 0 {
        ui.add_space(4.0_f32);
        ui.weak(format!(
            "{} unavailable.",
            counted(
                unknown,
                "workspace file size is",
                "workspace file sizes are",
            ),
        ));
    }

    ui.add_space(10.0_f32);

    // Visual Storage Allocation Instrument — proportional segmented spectrum + role breakdown bars
    let roles_meta: [(&str, &str, Color32); 7] = [
        ("head_asset_content", "Current asset contents", TEAL),
        ("all_retained_asset_content", "All retained asset contents", theme::BLUE),
        ("asset_revision_metadata", "Asset names, versions & qualifications", PURPLE),
        ("request_snapshots", "Recorded decision inputs", theme::ACCENT),
        ("provider_responses", "Provider responses", p.amber),
        ("provider_receipts", "Provider receipts", CACHED),
        ("event_records", "Event records", Color32::from_rgb(132, 198, 152)),
    ];
    let role_entries: Vec<(&str, Color32, Option<u64>, Option<u64>)> = roles_meta
        .iter()
        .map(|&(key, label, tone)| {
            let role = &report["overlapping_payload_roles"][key];
            (
                label,
                tone,
                role["payload_bytes"].as_u64(),
                role["distinct_objects"].as_u64(),
            )
        })
        .collect();
    let role_sum: u64 = role_entries.iter().filter_map(|e| e.2).sum();
    let role_max: u64 = role_entries.iter().filter_map(|e| e.2).max().unwrap_or(0);

    let alloc_resp = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            section(
                ui,
                "Retained payload allocation",
                "Roles can share deduplicated content-addressed bytes",
            );

            // Segmented proportion strip across non-zero roles
            let strip_h = 11.0_f32;
            let strip_r = 4_u8;
            let (strip_rect, strip_resp) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), strip_h),
                egui::Sense::hover(),
            );
            ui.painter().rect_filled(strip_rect, strip_r, p.field);
            let nonzero: Vec<(u64, Color32, &str)> = role_entries
                .iter()
                .filter_map(|&(label, tone, bytes, _)| {
                    bytes.filter(|&b| b > 0).map(|b| (b, tone, label))
                })
                .collect();
            if !nonzero.is_empty() && role_sum > 0 && strip_rect.width() > 0.0_f32 {
                let gap = 2.0_f32;
                let total_gap = gap * nonzero.len().saturating_sub(1) as f32;
                let usable = (strip_rect.width() - total_gap).max(0.0_f32);
                let min_seg = 4.0_f32.min(usable / nonzero.len() as f32);
                let raw: Vec<f32> = nonzero
                    .iter()
                    .map(|&(bytes, _, _)| {
                        (usable * (bytes as f64 / role_sum as f64) as f32).max(min_seg)
                    })
                    .collect();
                let raw_sum: f32 = raw.iter().sum();
                let scale = if raw_sum > 0.0_f32 {
                    usable / raw_sum
                } else {
                    0.0_f32
                };
                let mut x = strip_rect.left();
                let last_idx = nonzero.len() - 1;
                for (idx, (&(_, tone, _), &w)) in nonzero.iter().zip(&raw).enumerate() {
                    let right = if idx == last_idx {
                        strip_rect.right()
                    } else {
                        (x + (w * scale).max(1.0_f32)).min(strip_rect.right())
                    };
                    if right > x {
                        let lr = if idx == 0 { strip_r } else { 1_u8 };
                        let rr = if idx == last_idx { strip_r } else { 1_u8 };
                        ui.painter().rect_filled(
                            egui::Rect::from_min_max(
                                egui::pos2(x, strip_rect.top()),
                                egui::pos2(right, strip_rect.bottom()),
                            ),
                            egui::CornerRadius {
                                nw: lr,
                                sw: lr,
                                ne: rr,
                                se: rr,
                            },
                            p.ink(tone).gamma_multiply(0.86_f32),
                        );
                    }
                    x = (right + gap).min(strip_rect.right());
                }
            }
            ui.painter().rect_stroke(
                strip_rect,
                strip_r,
                Stroke::new(0.6_f32, p.border.gamma_multiply(0.7_f32)),
                egui::StrokeKind::Inside,
            );
            let tip_lines: Vec<String> = nonzero
                .iter()
                .map(|&(b, _, label)| {
                    let pct = 100.0_f64 * b as f64 / role_sum.max(1) as f64;
                    format!("{label}: {} ({pct:.1}%)", human_bytes(b))
                })
                .collect();
            if !tip_lines.is_empty() {
                strip_resp.on_hover_text(tip_lines.join("\n"));
            }

            ui.add_space(12.0_f32);
            let draw_role = |ui: &mut Ui, label: &str, tone: Color32, bytes: Option<u64>, objs: Option<u64>| {
                let ink = p.ink(tone);
                let active_bytes = bytes.unwrap_or(0);
                let has_bytes = active_bytes > 0;
                ui.horizontal(|ui| {
                    let (dot_r, _) =
                        ui.allocate_exact_size(egui::vec2(10.0_f32, 16.0_f32), egui::Sense::hover());
                    ui.painter().circle_filled(
                        dot_r.center(),
                        3.5_f32,
                        if has_bytes {
                            ink
                        } else {
                            p.muted.gamma_multiply(0.45_f32)
                        },
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(label)
                                .strong()
                                .size(12.5_f32)
                                .color(if has_bytes { p.text } else { p.muted }),
                        )
                        .truncate(),
                    )
                    .on_hover_text(label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let human = bytes.map(human_bytes).unwrap_or_else(|| "—".into());
                        let exact = bytes
                            .map(|b| format!("{} B", number(b)))
                            .unwrap_or_else(|| "Unreported".into());
                        ui.label(
                            RichText::new(human)
                                .monospace()
                                .size(11.5_f32)
                                .strong()
                                .color(if has_bytes { ink } else { p.muted }),
                        )
                        .on_hover_text(exact);
                    });
                });
                ui.add_space(2.0_f32);
                let (bar, bar_resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 5.5_f32),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(bar, 2.5_f32, p.field);
                if has_bytes && role_max > 0 {
                    let frac = (active_bytes as f64 / role_max as f64) as f32;
                    let fill = egui::Rect::from_min_size(
                        bar.min,
                        egui::vec2((bar.width() * frac).max(3.0_f32).min(bar.width()), bar.height()),
                    );
                    ui.painter()
                        .rect_filled(fill, 2.5_f32, ink.gamma_multiply(0.84_f32));
                }
                ui.painter().rect_stroke(
                    bar,
                    2.5_f32,
                    Stroke::new(0.5_f32, p.border.gamma_multiply(0.6_f32)),
                    egui::StrokeKind::Inside,
                );
                let meta_str = match (bytes, objs) {
                    (Some(b), Some(o)) => format!(
                        "{} bytes · {}",
                        number(b),
                        counted(o, "object", "objects")
                    ),
                    (Some(b), None) => format!("{} bytes", number(b)),
                    _ => "Unreported".to_owned(),
                };
                bar_resp.on_hover_text(format!("{label}\n{meta_str}"));
                ui.label(RichText::new(meta_str).size(11.0_f32).color(p.muted));
            };

            let two_cols = ui.available_width() >= 680.0_f32;
            if two_cols {
                let split = role_entries.len().div_ceil(2);
                let (left, right) = role_entries.split_at(split);
                ui.columns(2, |cols| {
                    for (idx, &(label, tone, bytes, objs)) in left.iter().enumerate() {
                        if idx > 0 {
                            cols[0].add_space(8.0_f32);
                        }
                        draw_role(&mut cols[0], label, tone, bytes, objs);
                    }
                    for (idx, &(label, tone, bytes, objs)) in right.iter().enumerate() {
                        if idx > 0 {
                            cols[1].add_space(8.0_f32);
                        }
                        draw_role(&mut cols[1], label, tone, bytes, objs);
                    }
                });
            } else {
                for (idx, &(label, tone, bytes, objs)) in role_entries.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(8.0_f32);
                    }
                    draw_role(ui, label, tone, bytes, objs);
                }
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        alloc_resp.response.rect,
        8.0_f32,
        None,
        p,
        dark,
    );

    // Database & observed staging files card (visible immediately, proportional bars)
    let db_files = report["database_files_and_observed_staging"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !db_files.is_empty() {
        ui.add_space(10.0_f32);
        let max_db_bytes = db_files
            .iter()
            .filter_map(|f| f["bytes"].as_u64())
            .max()
            .unwrap_or(0);
        let db_resp = card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                section(
                    ui,
                    "Database & staging files",
                    &counted(db_files.len() as u64, "observed file", "observed files"),
                );
                for (idx, file) in db_files.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0_f32);
                    }
                    let full_path = s(file, "path");
                    let name = Path::new(full_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(full_path);
                    let state = s(file, "state");
                    let bytes = file["bytes"].as_u64();
                    let tone = if name.ends_with(".sqlite") || name.ends_with(".db") {
                        TEAL
                    } else if name.contains("wal") || name.contains("shm") {
                        p.amber
                    } else {
                        PURPLE
                    };
                    let ink = p.ink(tone);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).monospace().size(12.0_f32).strong())
                            .on_hover_text(full_path);
                        if !state.is_empty() {
                            pill(ui, state, p.muted, 40.0_f32);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(b) = bytes {
                                ui.label(
                                    RichText::new(format!("{}  ({} B)", human_bytes(b), number(b)))
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(ink),
                                );
                            } else {
                                ui.label(
                                    RichText::new("Unreported")
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(p.muted),
                                );
                            }
                        });
                    });
                    if let Some(b) = bytes.filter(|&b| b > 0 && max_db_bytes > 0) {
                        ui.add_space(2.0_f32);
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 4.5_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(bar, 2.0_f32, p.field);
                        let frac = (b as f64 / max_db_bytes as f64) as f32;
                        let fill = egui::Rect::from_min_size(
                            bar.min,
                            egui::vec2(
                                (bar.width() * frac).max(3.0_f32).min(bar.width()),
                                bar.height(),
                            ),
                        );
                        ui.painter()
                            .rect_filled(fill, 2.0_f32, ink.gamma_multiply(0.80_f32));
                    }
                }
            });
        design::specimen_card_chrome(
            ui.painter(),
            db_resp.response.rect,
            8.0_f32,
            None,
            p,
            dark,
        );
    }

    ui.add_space(8.0_f32);
    ui.small("External working files, unlisted backups, provider-side storage and earlier peak temporary space are unmeasured.");
}
