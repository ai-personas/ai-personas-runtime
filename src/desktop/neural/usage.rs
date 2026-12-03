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
        ui.add_space(4.0_f32);
        let row_w = ui.available_width();
        let mode_tabs = [
            (false, "Selected activity", None),
            (true, "Workspace storage", None),
        ];
        let mut refresh = false;
        let show_inline_picker = !self.storage && activities.len() > 1 && row_w >= 680.0_f32;
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let p = theme::palette(ui);
                let refresh_btn = egui::Button::new(
                    RichText::new("Refresh")
                        .size(theme::SMALL_TEXT)
                        .color(p.text),
                )
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(6)
                .wrap_mode(egui::TextWrapMode::Extend);
                if ui
                    .add(refresh_btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Reload usage measurements")
                    .clicked()
                {
                    refresh = true;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    design::segmented_tabs(
                        ui,
                        "usage-mode-tabs",
                        &mut self.storage,
                        &mode_tabs,
                        None,
                    );
                    if show_inline_picker {
                        ui.add_space(6.0_f32);
                        let picker_w =
                            (ui.available_width() - 8.0_f32).clamp(160.0_f32, 340.0_f32);
                        draw_activity_picker(ui, work, activities, picker_w, true);
                    }
                });
            });
        });
        if !self.storage && activities.len() > 1 && !show_inline_picker {
            ui.add_space(4.0_f32);
            let picker_w = row_w.clamp(160.0_f32, 360.0_f32);
            draw_activity_picker(ui, work, activities, picker_w, false);
        }
        ui.add_space(6.0_f32);
        design::divider_h(ui);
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
                    ui.add_space(10.0_f32);
                    design::state_card(
                        ui,
                        design::StateKind::Loading,
                        if self.storage {
                            "Measuring workspace storage…"
                        } else {
                            "Computing usage telemetry…"
                        },
                        if self.storage {
                            "Scanning database size, artifact files, and retained workspace bytes."
                        } else {
                            "Aggregating verified provider calls, token counts, and prompt cache hits."
                        },
                        |_| {},
                    );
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

fn draw_activity_picker(
    ui: &mut Ui,
    work: &mut String,
    activities: &[(String, String)],
    picker_w: f32,
    wide: bool,
) {
    let p = theme::palette(ui);
    let text_limit = if wide { 52 } else { 36 };
    let dropdown_limit = if wide { 64 } else { 48 };
    let full_title = activities
        .iter()
        .find(|(id, _)| id == work)
        .map(|(_, t)| t.as_str());
    let current = full_title
        .map(|t| widgets::short_text(t, text_limit))
        .unwrap_or_else(|| "Choose activity…".into());
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = p.panel;
        w.inactive.bg_fill = p.panel;
        w.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
        let combo = egui::ComboBox::from_id_salt("usage-activity-picker")
            .selected_text(current)
            .width(picker_w)
            .truncate()
            .show_ui(ui, |ui| {
                for (id, title) in activities {
                    ui.selectable_value(
                        work,
                        id.clone(),
                        widgets::short_text(title, dropdown_limit),
                    )
                    .on_hover_text(title);
                }
            });
        let resp = combo
            .response
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(title) = full_title {
            resp.on_hover_text(title);
        }
    });
}

fn fact(ui: &mut Ui, label: &str, detail: String, color: Color32, sub: Option<&str>) {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(color);
    let resp = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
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
                if sub.trim().is_empty() {
                    let row_h = ui
                        .ctx()
                        .fonts_mut(|f| f.row_height(&FontId::proportional(11.5_f32)));
                    ui.allocate_space(egui::vec2(0.0_f32, row_h));
                } else {
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(11.5_f32).color(p.muted))
                            .truncate(),
                    )
                    .on_hover_text(sub);
                }
            }
        })
        .response;
    design::specimen_card_chrome(ui.painter(), resp.rect, 8.0_f32, Some(color), p, dark);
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

fn compact_tokens(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1_000_000_000.0_f64)
    } else if n >= 10_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0_f64)
    } else if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0_f64)
    } else if n >= 10_000 {
        format!("{:.1}K", n as f64 / 1_000.0_f64)
    } else if n >= 1_000 {
        format!("{:.2}K", n as f64 / 1_000.0_f64)
    } else {
        n.to_string()
    }
}

fn cache_status_badge(ratio: Option<f64>, no_calls: bool) -> &'static str {
    match ratio {
        Some(r) if r >= 0.60_f64 => "High reuse",
        Some(r) if r >= 0.25_f64 => "Moderate",
        Some(r) if r > 0.0_f64 => "Warming",
        Some(_) => "Cold 0%",
        None if no_calls => "No calls yet",
        None => "Unreported",
    }
}

fn paint_gauge_arc(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    start_a: f32,
    end_a: f32,
    segments: usize,
    stroke: Stroke,
) {
    let steps = segments.max(2);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let a = start_a + (end_a - start_a) * t;
        pts.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
    }
    painter.add(egui::Shape::line(pts, stroke));
}

fn paint_cache_arc_gauge(
    ui: &mut Ui,
    ratio: Option<f64>,
    tone: Color32,
    hover: &str,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(tone);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(96.0_f32, 82.0_f32), egui::Sense::hover());
    let painter = ui.painter();
    let center = egui::pos2(rect.center().x, rect.top() + 45.0_f32);
    let r_outer = 37.5_f32;
    let r_arc = 30.0_f32;
    let r_plinth = 24.5_f32;
    let start_a = 150.0_f32.to_radians();
    let sweep = 240.0_f32.to_radians();
    let end_full = start_a + sweep;

    // Recessed optical dial well + subtle upper-right specular rim catchlight.
    painter.circle_filled(center, r_plinth, p.plinth);
    painter.circle_stroke(
        center,
        r_plinth,
        Stroke::new(0.8_f32, p.hairline.gamma_multiply(if dark { 0.90_f32 } else { 0.80_f32 })),
    );
    paint_gauge_arc(
        painter,
        center,
        r_plinth - 0.8_f32,
        -1.26_f32,
        -0.28_f32,
        12,
        Stroke::new(
            0.95_f32,
            if dark {
                Color32::from_rgba_unmultiplied(255, 245, 224, 96)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 252, 220)
            },
        ),
    );

    // 21 calibrated outer vernier ticks (0%..100% in 5% increments, major at quartiles).
    let major_col = if dark {
        p.amber
            .lerp_to_gamma(Color32::from_rgb(245, 238, 224), 0.55_f32)
            .gamma_multiply(0.72_f32)
    } else {
        p.muted
            .lerp_to_gamma(p.amber, 0.28_f32)
            .gamma_multiply(0.76_f32)
    };
    let minor_col = p
        .hairline
        .lerp_to_gamma(p.muted, 0.35_f32)
        .gamma_multiply(if dark { 0.65_f32 } else { 0.60_f32 });
    for k in 0..=20 {
        let frac = (k as f32) / 20.0_f32;
        let a = start_a + sweep * frac;
        let (ca, sa) = (a.cos(), a.sin());
        let is_major = k % 5 == 0;
        let r0 = r_arc + 3.6_f32;
        let r1 = if is_major { r_outer } else { r_arc + 5.6_f32 };
        painter.line_segment(
            [
                center + egui::vec2(ca * r0, sa * r0),
                center + egui::vec2(ca * r1, sa * r1),
            ],
            Stroke::new(
                if is_major { 1.0_f32 } else { 0.65_f32 },
                if is_major { major_col } else { minor_col },
            ),
        );
    }

    // Background 240-degree recessed gauge channel.
    paint_gauge_arc(
        painter,
        center,
        r_arc,
        start_a,
        end_full,
        36,
        Stroke::new(5.8_f32, p.field),
    );
    paint_gauge_arc(
        painter,
        center,
        r_arc + 2.8_f32,
        start_a,
        end_full,
        36,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.55_f32)),
    );

    if let Some(r) = ratio {
        let frac = r.clamp(0.0_f64, 1.0_f64) as f32;
        if frac > 0.002_f32 {
            let active_end = start_a + sweep * frac;
            let segs = ((frac * 36.0_f32).ceil() as usize).max(4);
            // Soft outer aura + solid precision sweep + warm inner specular filament.
            paint_gauge_arc(
                painter,
                center,
                r_arc,
                start_a,
                active_end,
                segs,
                Stroke::new(
                    7.8_f32,
                    ink.gamma_multiply(if dark { 0.20_f32 } else { 0.13_f32 }),
                ),
            );
            paint_gauge_arc(
                painter,
                center,
                r_arc,
                start_a,
                active_end,
                segs,
                Stroke::new(5.2_f32, ink.gamma_multiply(0.92_f32)),
            );
            paint_gauge_arc(
                painter,
                center,
                r_arc - 1.3_f32,
                start_a,
                active_end,
                segs,
                Stroke::new(
                    1.0_f32,
                    if dark {
                        Color32::from_rgba_unmultiplied(255, 249, 238, 72)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 130)
                    },
                ),
            );
        }
        // Calibrated needle indicator pearl along the arc track.
        let tip_a = start_a + sweep * frac;
        let tip = center + egui::vec2(tip_a.cos() * r_arc, tip_a.sin() * r_arc);
        painter.circle_filled(tip, 4.3_f32, p.plinth.gamma_multiply(0.92_f32));
        painter.circle_filled(tip, 3.1_f32, ink);
        painter.circle_filled(
            tip + egui::vec2(0.8_f32, -0.8_f32),
            1.05_f32,
            if dark {
                Color32::from_rgb(255, 252, 246)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 230)
            },
        );
    }

    // Center monospace percentage readout + mouth micro-caption.
    let center_text = ratio
        .map(cache_percent_label)
        .unwrap_or_else(|| "—".to_owned());
    let font_size = if center_text.len() >= 5 {
        13.5_f32
    } else if center_text.len() == 4 {
        15.0_f32
    } else {
        16.5_f32
    };
    let val_col = if ratio.is_some() { ink } else { p.muted };
    painter.text(
        center - egui::vec2(0.0_f32, 1.0_f32),
        egui::Align2::CENTER_CENTER,
        center_text,
        FontId::monospace(font_size),
        val_col,
    );
    painter.text(
        egui::pos2(center.x, rect.bottom() - 8.5_f32),
        egui::Align2::CENTER_CENTER,
        "CACHE HIT",
        FontId::monospace(8.5_f32),
        p.muted,
    );

    resp.on_hover_text(hover)
}

fn paint_token_flow_strip(
    ui: &mut Ui,
    cached_input: u64,
    fresh_input: u64,
    direct_output: u64,
    reasoning: u64,
    cache_writes: u64,
) {
    let p = theme::palette(ui);
    let total = cached_input
        .saturating_add(fresh_input)
        .saturating_add(direct_output)
        .saturating_add(reasoning);
    let segments = [
        ("Cached", cached_input, CACHED),
        ("Fresh in", fresh_input, TEAL),
        ("Output", direct_output, PURPLE),
        ("Reasoning", reasoning, p.amber),
    ];

    let strip_h = 8.0_f32;
    let strip_r = 4_u8;
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(48.0_f32), strip_h),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, strip_r, p.field);

    let active: Vec<(&str, u64, Color32)> = segments
        .into_iter()
        .filter(|&(_, count, _)| count > 0)
        .collect();
    if !active.is_empty() && total > 0 && rect.width() > 0.0_f32 {
        let gap = 1.8_f32;
        let total_gap = gap * active.len().saturating_sub(1) as f32;
        let usable = (rect.width() - total_gap).max(0.0_f32);
        if usable > 0.0_f32 {
            let min_seg = 4.0_f32.min(usable / active.len() as f32);
            let raw: Vec<f32> = active
                .iter()
                .map(|&(_, count, _)| (usable * (count as f64 / total as f64) as f32).max(min_seg))
                .collect();
            let raw_sum: f32 = raw.iter().sum();
            let scale = if raw_sum > 0.0_f32 {
                usable / raw_sum
            } else {
                0.0_f32
            };
            let mut x = rect.left();
            let last_idx = active.len() - 1;
            for (idx, (&(_, _, col), &w)) in active.iter().zip(&raw).enumerate() {
                let right = if idx == last_idx {
                    rect.right()
                } else {
                    (x + (w * scale).max(1.0_f32)).min(rect.right())
                };
                if right > x {
                    let lr = if idx == 0 { strip_r } else { 1_u8 };
                    let rr = if idx == last_idx { strip_r } else { 1_u8 };
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(x, rect.top()),
                            egui::pos2(right, rect.bottom()),
                        ),
                        egui::CornerRadius {
                            nw: lr,
                            sw: lr,
                            ne: rr,
                            se: rr,
                        },
                        p.ink(col).gamma_multiply(0.88_f32),
                    );
                }
                x = (right + gap).min(rect.right());
            }
        }
    }
    ui.painter().rect_stroke(
        rect,
        strip_r,
        Stroke::new(0.55_f32, p.border.gamma_multiply(0.65_f32)),
        egui::StrokeKind::Inside,
    );

    let mut tip = String::from("Reported token flow composition");
    if total > 0 {
        for &(label, count, _) in &active {
            let pct = 100.0_f64 * (count as f64) / (total as f64);
            tip.push_str(&format!("\n{label}: {} ({pct:.1}%)", number(count)));
        }
        if cache_writes > 0 {
            tip.push_str(&format!(
                "\nCache write input tokens: {}",
                number(cache_writes)
            ));
        }
    } else {
        tip.push_str("\nNo token counts reported yet.");
    }
    resp.on_hover_text(tip);

    ui.add_space(3.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0_f32;
        if active.is_empty() || total == 0 {
            ui.label(
                RichText::new("No token flow reported yet")
                    .size(10.5_f32)
                    .color(p.muted),
            );
        } else {
            for &(label, count, col) in &active {
                let pct = 100.0_f64 * (count as f64) / (total as f64);
                let pct_str = if pct < 0.95_f64 {
                    "<1%".to_owned()
                } else {
                    format!("{pct:.0}%")
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0_f32;
                    let (dot_r, _) = ui.allocate_exact_size(
                        egui::vec2(6.0_f32, 12.0_f32),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .circle_filled(dot_r.center(), 2.6_f32, p.ink(col));
                    ui.label(
                        RichText::new(format!("{label} {pct_str}"))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.muted),
                    );
                });
            }
        }
    });
}

fn paint_cache_trajectory_sparkline(ui: &mut Ui, samples: &[f32], tone: Color32) {
    if samples.len() < 2 {
        return;
    }
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let ink = p.ink(tone);

    let bins_n = samples.len().min(42);
    let mut bins = Vec::with_capacity(bins_n);
    for b in 0..bins_n {
        let lo = (b * samples.len()) / bins_n;
        let hi = (((b + 1) * samples.len()) / bins_n).max(lo + 1).min(samples.len());
        let sum: f32 = samples[lo..hi].iter().copied().sum();
        bins.push((sum / ((hi - lo) as f32)).clamp(0.0_f32, 1.0_f32));
    }

    let tail_len = (samples.len() / 5).clamp(1, 50);
    let recent_avg: f32 =
        samples[samples.len() - tail_len..].iter().copied().sum::<f32>() / (tail_len as f32);
    let peak = samples
        .iter()
        .copied()
        .fold(0.0_f32, f32::max)
        .clamp(0.0_f32, 1.0_f32);
    let first = samples[0].clamp(0.0_f32, 1.0_f32);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("CACHE TRAJECTORY")
                .monospace()
                .size(9.5_f32)
                .color(p.muted)
                .extra_letter_spacing(0.7_f32),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "recent {} · {} calls",
                    cache_percent_label(f64::from(recent_avg)),
                    number(samples.len() as u64),
                ))
                .monospace()
                .size(9.5_f32)
                .color(ink),
            );
        });
    });
    ui.add_space(2.0_f32);

    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(64.0_f32), 24.0_f32),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 4, p.field);
    painter.rect_stroke(
        rect,
        4,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.65_f32)),
        egui::StrokeKind::Inside,
    );

    let inner = rect.shrink2(egui::vec2(4.0_f32, 3.0_f32));
    let mid_y = inner.center().y;
    // 50% calibration reference hairline.
    painter.line_segment(
        [egui::pos2(inner.left(), mid_y), egui::pos2(inner.right(), mid_y)],
        Stroke::new(
            0.65_f32,
            p.hairline.gamma_multiply(if dark { 0.85_f32 } else { 0.78_f32 }),
        ),
    );

    let step = if bins.len() > 1 {
        inner.width() / ((bins.len() - 1) as f32)
    } else {
        0.0_f32
    };
    let mut pts = Vec::with_capacity(bins.len());
    for (i, &val) in bins.iter().enumerate() {
        let x = inner.left() + (i as f32) * step;
        let y = inner.bottom() - val * inner.height();
        pts.push(egui::pos2(x, y));
    }

    let fill_top = ink.gamma_multiply(if dark { 0.24_f32 } else { 0.16_f32 });
    let fill_bot = ink.gamma_multiply(0.02_f32);
    let mut mesh = egui::Mesh::default();
    for &pt in &pts {
        mesh.colored_vertex(pt, fill_top);
        mesh.colored_vertex(egui::pos2(pt.x, inner.bottom()), fill_bot);
    }
    for i in 0u32..((pts.len() - 1) as u32) {
        let a = i * 2;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        mesh.add_triangle(a, b, c);
        mesh.add_triangle(b, d, c);
    }
    painter.add(mesh);

    painter.add(egui::Shape::line(
        pts.clone(),
        Stroke::new(1.35_f32, ink.gamma_multiply(0.92_f32)),
    ));
    if let Some(&tip) = pts.last() {
        painter.circle_filled(tip, 2.2_f32, ink);
    }

    resp.on_hover_text(format!(
        "Chronological prompt cache hit rate across {}\nFirst call: {:.1}% · Recent window: {:.1}% · Peak call: {:.1}%\nHorizontal centerline marks 50%.",
        counted(samples.len() as u64, "reported call", "reported calls"),
        first * 100.0_f32,
        recent_avg * 100.0_f32,
        peak * 100.0_f32,
    ));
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
    let mut cache_samples: Vec<f32> = Vec::new();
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
        if let (Some(inp), Some(cac)) = (
            c["usage"]["input_tokens"].as_u64().filter(|&n| n > 0),
            c["usage"]["cached_input_tokens"].as_u64(),
        ) {
            cache_samples.push(
                (cac.min(inp) as f64 / inp as f64).clamp(0.0_f64, 1.0_f64) as f32,
            );
        }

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
    let dark = ui.visuals().dark_mode;
    let input_sum = totals["input_tokens"]["sum"]
        .as_u64()
        .unwrap_or(overall_cache.input_tokens);
    let cached_sum = totals["cached_input_tokens"]["sum"]
        .as_u64()
        .unwrap_or(overall_cache.cached_tokens)
        .min(input_sum);
    let fresh_input = input_sum.saturating_sub(cached_sum);
    let output_sum = totals["output_tokens"]["sum"].as_u64().unwrap_or(0);
    let reasoning_sum = totals["reasoning_tokens"]["sum"]
        .as_u64()
        .unwrap_or(0)
        .min(output_sum);
    let direct_output = output_sum.saturating_sub(reasoning_sum);
    let cache_writes = totals["cache_write_input_tokens"]["sum"]
        .as_u64()
        .unwrap_or(0)
        .saturating_add(
            totals["cache_write_30m_input_tokens"]["sum"]
                .as_u64()
                .unwrap_or(0),
        )
        .saturating_add(
            totals["cache_write_12h_input_tokens"]["sum"]
                .as_u64()
                .unwrap_or(0),
        );

    ui.add_space(7.0_f32);
    let overall_ratio = overall_cache.ratio();
    let tone = overall_ratio.map_or(p.muted, |r| cache_tone(r, p.muted));
    let gauge_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            let status_badge = cache_status_badge(overall_ratio, no_calls);
            let hover = cache_hover_text("Prompt cache efficiency", overall_cache);

            // Real verified savings & cost/throughput chips (zero fabricated pricing).
            let mut summary_chips: Vec<(String, Color32, String)> = Vec::new();
            if overall_ratio.is_some() {
                let saved_tip = format!(
                    "{} served from prompt cache instead of uncached fresh prefill (out of {}).",
                    counted(overall_cache.cached_tokens, "input token", "input tokens"),
                    counted(overall_cache.input_tokens, "input token", "input tokens"),
                );
                summary_chips.push((
                    format!("{} saved", compact_tokens(overall_cache.cached_tokens)),
                    CACHED,
                    saved_tip,
                ));
                let uncached = overall_cache
                    .input_tokens
                    .saturating_sub(overall_cache.cached_tokens);
                if overall_cache.cached_tokens > 0 {
                    let reuse_label = if uncached == 0 {
                        "Full cache".to_owned()
                    } else {
                        let factor = (overall_cache.input_tokens as f64) / (uncached as f64);
                        format!("{factor:.2}× reuse")
                    };
                    let reuse_tip = format!(
                        "Effective input reuse ratio: {} total input / {} uncached fresh input.",
                        number(overall_cache.input_tokens),
                        number(uncached),
                    );
                    summary_chips.push((reuse_label, tone, reuse_tip));
                }
            } else if let Some(n) = cached["sum"].as_u64().filter(|&n| n > 0) {
                summary_chips.push((
                    format!("{} cached", compact_tokens(n)),
                    CACHED,
                    format!(
                        "{} reported (included in input)",
                        counted(n, "cached input token", "cached input tokens")
                    ),
                ));
            }
            if let Some(amount) = cost["sum"].as_u64() {
                let usd = amount as f64 / 1_000_000.0_f64;
                let cost_reported = cost["reported"].as_u64().unwrap_or(0);
                let label = if usd >= 1.0_f64 {
                    format!("${usd:.2} USD")
                } else {
                    format!("${usd:.4} USD")
                };
                let mut tip = format!(
                    "Reported charge: ${usd:.6} USD across {}",
                    counted(cost_reported, "call", "calls")
                );
                if cost_reported > 0 {
                    tip.push_str(&format!("\nAverage: ${:.5} USD / call", usd / cost_reported as f64));
                }
                if let Some(tot_tok) = totals["total_tokens"]["sum"].as_u64().filter(|&n| n > 0) {
                    tip.push_str(&format!(
                        "\nEffective: ${:.2} USD / 1M reported tokens",
                        usd * 1_000_000.0_f64 / tot_tok as f64
                    ));
                }
                summary_chips.push((label, p.amber, tip));
            } else if let (Some(tot_tok), Some(rep)) = (
                totals["total_tokens"]["sum"].as_u64().filter(|&n| n > 0),
                totals["total_tokens"]["reported"].as_u64().filter(|&n| n > 0),
            ) {
                let avg = tot_tok / rep;
                summary_chips.push((
                    format!("{}/call avg", compact_tokens(avg)),
                    p.muted,
                    format!(
                        "Average reported tokens per call: {} across {}.",
                        number(avg),
                        counted(rep, "call", "calls")
                    ),
                ));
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

            let ledger_text = if no_calls {
                "No model calls have run for this activity yet. Token usage, cache efficiency, and receipts will appear once calls are recorded.".to_owned()
            } else {
                let verified_part = format!(
                    "Tokens reported: {}/{} · {} verified",
                    number(totals["total_tokens"]["reported"].as_u64().unwrap_or(0)),
                    counted(call_count, "call", "calls"),
                    counted(
                        report["verified_completed_inputs"].as_u64().unwrap_or(0),
                        "input",
                        "inputs",
                    ),
                );
                let charge_part = if let Some(amount) = cost["sum"].as_u64() {
                    let cost_reported = cost["reported"].as_u64().unwrap_or(0);
                    let cost_missing = cost["missing"].as_u64().unwrap_or(0);
                    format!(
                        "Reported charge: {:.6} USD ({} reported · {} unreported)",
                        amount as f64 / 1_000_000.0_f64,
                        counted(cost_reported, "call", "calls"),
                        number(cost_missing),
                    )
                } else if call_count == 1 {
                    "Charge unreported (does not mean the call was free)".to_owned()
                } else {
                    "Charge unreported (does not mean the calls were free)".to_owned()
                };
                if coverage.is_empty() {
                    format!("{verified_part} · {charge_part}")
                } else {
                    format!("{verified_part} · {charge_part} · {}", coverage.join(" · "))
                }
            };

            let wide_gauge = ui.available_width() >= 580.0_f32;
            let draw_details = |ui: &mut Ui, show_header: bool| {
                ui.spacing_mut().item_spacing.y = 4.0_f32;
                if show_header {
                    let narrow_row = ui.available_width() < 460.0_f32;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("PROMPT CACHE & TOKEN EFFICIENCY")
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted)
                                .extra_letter_spacing(0.9_f32),
                        );
                        pill(ui, status_badge, tone, 46.0_f32).on_hover_text(hover.as_str());
                        if !narrow_row && !summary_chips.is_empty() {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                                    for (label, col, tip) in summary_chips.iter().rev() {
                                        pill(ui, label, *col, 42.0_f32)
                                            .on_hover_text(tip.as_str());
                                    }
                                },
                            );
                        }
                    });
                    if narrow_row && !summary_chips.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0_f32;
                            for (label, col, tip) in &summary_chips {
                                pill(ui, label, *col, 42.0_f32).on_hover_text(tip.as_str());
                            }
                        });
                    }
                } else if !summary_chips.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0_f32;
                        for (label, col, tip) in &summary_chips {
                            pill(ui, label, *col, 42.0_f32).on_hover_text(tip.as_str());
                        }
                    });
                }

                let show_sparkline = cache_samples.len() >= 2;
                if show_sparkline && ui.available_width() >= 520.0_f32 {
                    let avail_w = ui.available_width();
                    let gap = 12.0_f32;
                    let left_w = ((avail_w - gap) * 0.54_f32).max(160.0_f32);
                    let right_w = (avail_w - gap - left_w).max(140.0_f32);
                    let prev_x = ui.spacing().item_spacing.x;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0_f32;
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = prev_x;
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.set_width(left_w);
                            ui.set_max_width(left_w);
                            ui.label(
                                RichText::new("TOKEN FLOW COMPOSITION")
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted)
                                    .extra_letter_spacing(0.7_f32),
                            );
                            paint_token_flow_strip(
                                ui,
                                cached_sum,
                                fresh_input,
                                direct_output,
                                reasoning_sum,
                                cache_writes,
                            );
                        });
                        ui.add_space(gap);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.x = prev_x;
                            ui.spacing_mut().item_spacing.y = 2.0_f32;
                            ui.set_width(right_w);
                            ui.set_max_width(right_w);
                            paint_cache_trajectory_sparkline(ui, &cache_samples, tone);
                        });
                    });
                } else {
                    paint_token_flow_strip(
                        ui,
                        cached_sum,
                        fresh_input,
                        direct_output,
                        reasoning_sum,
                        cache_writes,
                    );
                    if show_sparkline {
                        ui.add_space(2.0_f32);
                        paint_cache_trajectory_sparkline(ui, &cache_samples, tone);
                    }
                }

                // Compact hairline + honest verification & charge ledger line.
                let line_y = ui.cursor().min.y;
                let line_x0 = ui.cursor().min.x;
                let line_x1 = line_x0 + ui.available_width().max(0.0_f32);
                if line_x1 > line_x0 {
                    ui.painter().line_segment(
                        [egui::pos2(line_x0, line_y), egui::pos2(line_x1, line_y)],
                        Stroke::new(0.7_f32, p.hairline),
                    );
                }
                ui.add_space(3.0_f32);
                if no_calls {
                    ui.add(
                        egui::Label::new(
                            RichText::new(ledger_text.as_str())
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(ledger_text.as_str())
                                .size(11.0_f32)
                                .color(p.muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(ledger_text.as_str());
                }
            };

            if wide_gauge {
                ui.horizontal_top(|ui| {
                    paint_cache_arc_gauge(ui, overall_ratio, tone, hover.as_str());
                    ui.add_space(10.0_f32);
                    ui.vertical(|ui| {
                        ui.set_min_width((ui.available_width() - 2.0_f32).max(160.0_f32));
                        draw_details(ui, true);
                    });
                });
            } else {
                ui.horizontal(|ui| {
                    paint_cache_arc_gauge(ui, overall_ratio, tone, hover.as_str());
                    ui.add_space(8.0_f32);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("PROMPT CACHE & TOKEN EFFICIENCY")
                                .monospace()
                                .size(10.0_f32)
                                .color(p.muted)
                                .extra_letter_spacing(0.9_f32),
                        );
                        pill(ui, status_badge, tone, 46.0_f32).on_hover_text(hover.as_str());
                    });
                });
                ui.add_space(4.0_f32);
                draw_details(ui, false);
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        gauge_card.response.rect,
        8.0_f32,
        overall_ratio.map(|_| tone),
        p,
        dark,
    );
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
                                            .color(p.muted),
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
                                    "None in this activity · {} workspace-wide (see Character Lab)",
                                    counted(
                                        workspace_assessments as u64,
                                        "assessment",
                                        "assessments",
                                    ),
                                )
                            } else {
                                "No calls recorded in this activity".to_owned()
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
                        ui.label(RichText::new(detail).size(11.5_f32).color(p.muted));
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
        let split_avail_w = ui.available_width();
        if split_avail_w >= 680.0_f32 {
            let split_h_id = ui.id().with(("usage-split-h", work));
            let width_bucket = split_avail_w.round() as i32;
            let prev_h = ui
                .ctx()
                .data(|d| d.get_temp::<(i32, f32)>(split_h_id))
                .filter(|&(w, _)| (w - width_bucket).abs() <= 2)
                .map(|(_, h)| h);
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
                ui.ctx()
                    .data_mut(|d| d.insert_temp(split_h_id, (width_bucket, max_h)));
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
    ui.add_space(6.0_f32);
    design::divider_h(ui);
    ui.add_space(8.0_f32);
    if *gaps_only {
        ui.strong("Reporting gaps");
        ui.small("Calls missing token counts or verified inputs. The figures above still cover the whole activity.");
        ui.add_space(6.0_f32);
        return call_list(ui, calls, status, sigils, selected_call, true);
    }
    let mut open = reasoning_receipts(ui, report, status, sigils);
    ui.add_space(10.0_f32);
    let sources = report["text_sources"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let images = report["verified_image_bytes_with_repeats"]
        .as_u64()
        .unwrap_or_default();
    let sources_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            section(
                ui,
                "Text supplied to verified calls",
                &counted(sources.len() as u64, "exact source", "exact sources"),
            );
            if sources.is_empty() {
                ui.label(
                    RichText::new("No text resource bodies in the verified inputs.")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
            } else {
                for (idx, source) in sources.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(5.0_f32);
                        design::divider_h(ui);
                        ui.add_space(5.0_f32);
                    }
                    let reference = s(source, "reference");
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if quiet_chip(ui, "Open ↗", reference) {
                                open = Some(reference.into());
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    if let Some(path) = source["path"].as_str() {
                                        let hover = if reference.is_empty() || reference == path {
                                            path.to_owned()
                                        } else {
                                            format!("{path}\n{reference}")
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(path).strong().color(p.text),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(hover);
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(excerpt(reference, 44))
                                                    .monospace()
                                                    .color(p.text),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(reference);
                                    }
                                },
                            );
                        });
                    });
                    ui.label(
                        RichText::new(format!(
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
                        ))
                        .size(11.5_f32)
                        .color(p.muted),
                    );
                }
            }
            if images > 0 {
                ui.add_space(6.0_f32);
                design::divider_h(ui);
                ui.add_space(4.0_f32);
                ui.label(
                    RichText::new(counted(
                        images,
                        "image byte supplied",
                        "image bytes supplied",
                    ))
                    .size(12.0_f32)
                    .color(p.muted),
                );
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        sources_card.response.rect,
        8.0_f32,
        None,
        p,
        dark,
    );
    if let Some(tools) = report["tool_results"].as_object().filter(|o| !o.is_empty()) {
        ui.add_space(10.0_f32);
        let tools_card = card(ui)
            .corner_radius(8)
            .stroke(Stroke::new(1.0_f32, p.border))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .shadow(p.shadow())
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                egui::CollapsingHeader::new(
                    RichText::new(format!(
                        "Local tool results and scans ({})",
                        tools.len()
                    ))
                    .strong(),
                )
                .id_salt(("usage-local-tools", work))
                .show(ui, |ui| {
                    for (idx, (tool, result)) in tools.iter().enumerate() {
                        if idx > 0 {
                            ui.add_space(5.0_f32);
                            design::divider_h(ui);
                            ui.add_space(5.0_f32);
                        }
                        ui.horizontal_wrapped(|ui| {
                            design::pill_tag(ui, tool, theme::BLUE, true, false);
                            ui.label(
                                RichText::new(counted_value(
                                    &result["results"],
                                    "result",
                                    "results",
                                ))
                                .size(theme::SMALL_TEXT)
                                .color(p.text),
                            );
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
                                    ui.label(
                                        RichText::new(counted_value(
                                            &measure["sum"],
                                            singular,
                                            plural,
                                        ))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    );
                                    if let Some(missing) =
                                        measure["missing"].as_u64().filter(|&n| n > 0)
                                    {
                                        ui.label(
                                            RichText::new(counted(
                                                missing,
                                                "missing count",
                                                "missing counts",
                                            ))
                                            .size(11.5_f32)
                                            .color(p.ink(theme::ACCENT)),
                                        );
                                    }
                                }
                            }
                        });
                    }
                });
            });
        design::specimen_card_chrome(
            ui.painter(),
            tools_card.response.rect,
            8.0_f32,
            None,
            p,
            dark,
        );
    }
    ui.add_space(10.0_f32);
    design::divider_h(ui);
    ui.add_space(8.0_f32);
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
            .shadow(p.shadow())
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
        call_list(ui, calls, status, sigils, selected_call, false).or(open)
    }
}

fn reporting_gap(c: &Value) -> bool {
    c["input_evidence"] != "verified_completed_input" ||
        ["total_tokens", "input_tokens", "output_tokens", "cached_input_tokens"].iter().any(|k| !c["usage"][*k].is_u64())
}

fn quiet_chip(ui: &mut Ui, label: &str, hover: &str) -> bool {
    let p = theme::palette(ui);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = egui::vec2(6.0_f32, 2.0_f32);
        let btn = egui::Button::new(RichText::new(label).size(11.0_f32).color(p.muted))
            .fill(p.field)
            .stroke(Stroke::new(0.8_f32, p.hairline))
            .corner_radius(5)
            .min_size(egui::vec2(0.0_f32, 20.0_f32))
            .wrap_mode(egui::TextWrapMode::Extend);
        ui.add(btn)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hover)
            .clicked()
    })
    .inner
}

fn call_state_tone(state: &str, muted: Color32) -> Color32 {
    match state {
        "completed" | "accepted" | "recorded" | "probe_completed" => theme::GREEN,
        "failed" | "rejected" | "error" | "probe_failed" => theme::CORAL,
        "dispatched" | "pending" | "running" | "prepared" => theme::ACCENT,
        _ => muted,
    }
}

fn call_row_tooltip(id: &str, usage: &Value, chartable: bool) -> String {
    if chartable {
        let reasoning = reasoning_note(&usage["reasoning_tokens"])
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        format!(
            "{id}\n{}, including {} cached · {}{reasoning}\nClick to inspect details",
            counted_value(&usage["input_tokens"], "input token", "input tokens"),
            value(&usage["cached_input_tokens"]),
            counted_value(&usage["output_tokens"], "output token", "output tokens"),
        )
    } else {
        format!("{id}\nToken breakdown unreported\nClick to inspect details")
    }
}

fn call_list(
    ui: &mut Ui,
    calls: &[Value],
    status: &Value,
    sigils: &BTreeMap<String, design::PersonaSigilSpec>,
    selected_call: &mut Option<String>,
    gaps_only: bool,
) -> Option<String> {
    let mut open = None;
    let p = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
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

    let list_card = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .shadow(p.shadow())
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            if calls.iter().any(|c| chartable(c) && (!gaps_only || reporting_gap(c))) {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0_f32;
                    for (label, color) in [
                        ("Fresh input", TEAL),
                        ("Cached input", CACHED),
                        ("Output", PURPLE),
                    ] {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                            let (dot_r, _) = ui.allocate_exact_size(
                                egui::vec2(7.0_f32, 13.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(dot_r.center(), 3.0_f32, p.ink(color));
                            ui.label(
                                RichText::new(label)
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(p.muted),
                            );
                        });
                    }
                });
                ui.add_space(6.0_f32);
            }

            let inner_w = ui.available_width();
            let wide_table = inner_w >= 620.0_f32;
            let col_gap = 8.0_f32;
            let num_w = 38.0_f32;
            let persona_w = (inner_w * 0.22_f32).clamp(116.0_f32, 172.0_f32);
            let total_w = 72.0_f32;
            let status_w = 96.0_f32;
            let actions_w = 114.0_f32;
            let bar_w = (inner_w - num_w - persona_w - total_w - status_w - actions_w - col_gap * 5.0_f32 - 8.0_f32)
                .max(80.0_f32);

            if wide_table {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(4, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = col_gap;
                            ui.allocate_ui_with_layout(
                                egui::vec2(num_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("#", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(persona_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Persona", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(bar_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Token mix", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(total_w, 16.0_f32),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Total", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(status_w, 16.0_f32),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Status", p.muted));
                                },
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(actions_w, 16.0_f32),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(design::caption("Records", p.muted));
                                },
                            );
                        });
                    });
                ui.add_space(2.0_f32);
                design::divider_h(ui);
                ui.add_space(2.0_f32);
            }

            let mut shown_rows = 0usize;
            for (i, call) in calls.iter().enumerate().rev() {
                if gaps_only && !reporting_gap(call) {
                    continue;
                }
                if shown_rows > 0 {
                    ui.add_space(2.0_f32);
                    design::divider_h(ui);
                    ui.add_space(2.0_f32);
                }
                shown_rows += 1;
                let id = s(call, "id");
                let actor = s(call, "actor");
                let actor_name = persona_label(status, actor);
                let state_raw = s(call, "state");
                let state_label = title(state_raw);
                let state_tone = call_state_tone(state_raw, p.muted);
                let is_chartable = chartable(call);
                let total_str = call["usage"]["total_tokens"]
                    .as_u64()
                    .map(number)
                    .unwrap_or_else(|| "—".into());
                let total_col = if call["usage"]["total_tokens"].is_u64() {
                    p.text
                } else {
                    p.muted
                };
                let tip = call_row_tooltip(id, &call["usage"], is_chartable);
                let fallback_spec = design::PersonaSigilSpec::seeded(actor);
                let spec = sigils.get(actor).unwrap_or(&fallback_spec);

                ui.push_id(id, |ui| {
                    let expanded = selected_call.as_deref() == Some(id);
                    let hov_id = ui.id().with("call-row-hov");
                    let was_hovered = ui.data(|d| d.get_temp::<bool>(hov_id).unwrap_or(false));
                    let row_fill = if expanded {
                        p.selection
                            .gamma_multiply(if dark { 0.50_f32 } else { 0.40_f32 })
                    } else if was_hovered {
                        p.hover.gamma_multiply(0.70_f32)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let mut toggled = false;
                    let mut hovered_now = false;

                    egui::Frame::new()
                        .fill(row_fill)
                        .corner_radius(5)
                        .inner_margin(egui::Margin::symmetric(4, 4))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if wide_table {
                                let row_h = 24.0_f32;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = col_gap;
                                    let click_group = ui
                                        .horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = col_gap;
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(num_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(format!(
                                                                "{} {}",
                                                                if expanded { "▾" } else { "▸" },
                                                                i + 1
                                                            ))
                                                            .monospace()
                                                            .size(11.0_f32)
                                                            .color(if expanded {
                                                                p.accent
                                                            } else {
                                                                p.muted
                                                            }),
                                                        )
                                                        .selectable(false),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(persona_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                                    let (sig_rect, _) = ui.allocate_exact_size(
                                                        egui::Vec2::splat(20.0_f32),
                                                        egui::Sense::hover(),
                                                    );
                                                    design::persona_sigil(
                                                        ui,
                                                        sig_rect,
                                                        actor_name,
                                                        persona_color(actor),
                                                        spec,
                                                    );
                                                    let mut name_rich =
                                                        RichText::new(actor_name).size(13.0_f32);
                                                    name_rich = if expanded {
                                                        name_rich.strong().color(p.text)
                                                    } else {
                                                        name_rich.color(p.text)
                                                    };
                                                    ui.add(
                                                        egui::Label::new(name_rich)
                                                            .truncate()
                                                            .selectable(false),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(bar_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    paint_token_bar_aligned(
                                                        ui,
                                                        &call["usage"],
                                                        max,
                                                        bar_w,
                                                        is_chartable,
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(total_w, row_h),
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&total_str)
                                                                .monospace()
                                                                .size(11.5_f32)
                                                                .color(total_col),
                                                        )
                                                        .selectable(false),
                                                    );
                                                },
                                            );
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(status_w, row_h),
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    design::pill_tag(
                                                        ui,
                                                        &state_label,
                                                        state_tone,
                                                        false,
                                                        true,
                                                    );
                                                },
                                            );
                                        })
                                        .response;
                                    let interact = ui
                                        .interact(
                                            click_group.rect,
                                            ui.id().with("call-row-click"),
                                            egui::Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(&tip);
                                    hovered_now = interact.hovered() || interact.has_focus();
                                    if interact.clicked() {
                                        toggled = true;
                                    }

                                    ui.allocate_ui_with_layout(
                                        egui::vec2(actions_w, row_h),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                                            if let Some(receipt) = call["receipt"].as_str() {
                                                if quiet_chip(
                                                    ui,
                                                    "Receipt",
                                                    &format!("Open provider receipt\n{receipt}"),
                                                ) {
                                                    open = Some(receipt.into());
                                                }
                                            }
                                            if call["mode"].is_string() {
                                                let snap = s(call, "snapshot");
                                                if quiet_chip(
                                                    ui,
                                                    "Input",
                                                    &format!("Open local input\n{snap}"),
                                                ) {
                                                    open = Some(snap.into());
                                                }
                                            }
                                        },
                                    );
                                });
                            } else {
                                let head_resp = ui
                                    .horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0_f32;
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{} #{}",
                                                    if expanded { "▾" } else { "▸" },
                                                    i + 1
                                                ))
                                                .monospace()
                                                .size(11.0_f32)
                                                .color(if expanded { p.accent } else { p.muted }),
                                            )
                                            .selectable(false),
                                        );
                                        let (sig_rect, _) = ui.allocate_exact_size(
                                            egui::Vec2::splat(20.0_f32),
                                            egui::Sense::hover(),
                                        );
                                        design::persona_sigil(
                                            ui,
                                            sig_rect,
                                            actor_name,
                                            persona_color(actor),
                                            spec,
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(actor_name)
                                                    .strong()
                                                    .size(13.0_f32)
                                                    .color(p.text),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                        design::pill_tag(ui, &state_label, state_tone, false, true);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&total_str)
                                                            .monospace()
                                                            .size(11.5_f32)
                                                            .color(total_col),
                                                    )
                                                    .selectable(false),
                                                );
                                            },
                                        );
                                    })
                                    .response;
                                let interact = ui
                                    .interact(
                                        head_resp.rect,
                                        ui.id().with("call-row-click-narrow"),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(&tip);
                                hovered_now = interact.hovered() || interact.has_focus();
                                if interact.clicked() {
                                    toggled = true;
                                }
                                ui.add_space(4.0_f32);
                                ui.horizontal(|ui| {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0_f32;
                                            if let Some(receipt) = call["receipt"].as_str() {
                                                if quiet_chip(
                                                    ui,
                                                    "Receipt",
                                                    &format!("Open provider receipt\n{receipt}"),
                                                ) {
                                                    open = Some(receipt.into());
                                                }
                                            }
                                            if call["mode"].is_string() {
                                                let snap = s(call, "snapshot");
                                                if quiet_chip(
                                                    ui,
                                                    "Input",
                                                    &format!("Open local input\n{snap}"),
                                                ) {
                                                    open = Some(snap.into());
                                                }
                                            }
                                            let narrow_bar_w =
                                                (ui.available_width() - 6.0_f32).max(64.0_f32);
                                            ui.with_layout(
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    if token_bar(
                                                        ui,
                                                        &call["usage"],
                                                        max,
                                                        narrow_bar_w,
                                                        is_chartable,
                                                        &tip,
                                                    ) {
                                                        toggled = true;
                                                    }
                                                },
                                            );
                                        },
                                    );
                                });
                            }
                        });

                    if hovered_now != was_hovered {
                        ui.data_mut(|d| d.insert_temp(hov_id, hovered_now));
                        ui.ctx().request_repaint();
                    }
                    if toggled {
                        *selected_call = if expanded { None } else { Some(id.to_owned()) };
                    }

                    if selected_call.as_deref() == Some(id) {
                        ui.add_space(4.0_f32);
                        egui::Frame::new()
                            .fill(p.field)
                            .stroke(Stroke::new(0.9_f32, p.border))
                            .corner_radius(6)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  ·  {}  ·  {}",
                                            call_mode_label(call),
                                            time_label(call["created"].as_i64().unwrap_or_default()),
                                            connection(call)
                                        ))
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    );
                                });
                                if call["receipt_problem"].is_string() {
                                    ui.add_space(2.0_f32);
                                    ui.label(
                                        RichText::new(
                                            "No provider measurements attributed to this call.",
                                        )
                                        .size(12.0_f32)
                                        .color(p.muted),
                                    );
                                } else {
                                    ui.add_space(3.0_f32);
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "Provider report: {}",
                                                call["reported_model"]
                                                    .as_str()
                                                    .unwrap_or("model unreported")
                                            ))
                                            .size(12.0_f32)
                                            .color(p.muted),
                                        );
                                        design::pill_tag(
                                            ui,
                                            call["reported_effort"]
                                                .as_str()
                                                .unwrap_or("effort unreported"),
                                            p.muted,
                                            true,
                                            false,
                                        );
                                    });
                                    let reasoning =
                                        reasoning_note(&call["usage"]["reasoning_tokens"])
                                            .map(|n| format!(" ({n})"))
                                            .unwrap_or_default();
                                    ui.add_space(2.0_f32);
                                    ui.label(
                                        RichText::new(format!(
                                            "{} input  ·  {} cached  ·  {}{reasoning}",
                                            value(&call["usage"]["input_tokens"]),
                                            value(&call["usage"]["cached_input_tokens"]),
                                            counted_value(
                                                &call["usage"]["output_tokens"],
                                                "output token",
                                                "output tokens",
                                            ),
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.text),
                                    );
                                    let call_sources = call["sources"]
                                        .as_array()
                                        .map(Vec::as_slice)
                                        .unwrap_or_default();
                                    if !call_sources.is_empty() {
                                        ui.add_space(5.0_f32);
                                        design::divider_h(ui);
                                        ui.add_space(4.0_f32);
                                        for source in call_sources {
                                            let reference = s(source, "reference");
                                            let range =
                                                if let Some(range) = source["range"].as_array() {
                                                    format!("  ·  bytes {}–{}", range[0], range[1])
                                                } else {
                                                    String::new()
                                                };
                                            ui.horizontal_wrapped(|ui| {
                                                design::pill_tag(
                                                    ui,
                                                    s(source, "via"),
                                                    theme::BLUE,
                                                    true,
                                                    false,
                                                );
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{}{range}",
                                                        excerpt(reference, 42)
                                                    ))
                                                    .size(11.5_f32)
                                                    .color(p.muted),
                                                )
                                                .on_hover_text(reference);
                                            });
                                        }
                                    }
                                }
                            });
                    }

                    if call["input_evidence"] != "verified_completed_input" {
                        ui.add_space(3.0_f32);
                        ui.horizontal_wrapped(|ui| {
                            design::pill_tag(
                                ui,
                                &title(s(call, "input_evidence")),
                                theme::ACCENT,
                                false,
                                true,
                            );
                        });
                    }
                    for key in ["receipt_problem", "input_problem"] {
                        if let Some(reason) = call[key].as_str() {
                            ui.add_space(4.0_f32);
                            let wash = p.wash(theme::ACCENT);
                            let ink = p.ink_on(theme::ACCENT, wash);
                            egui::Frame::new()
                                .fill(wash)
                                .stroke(Stroke::new(0.9_f32, p.border_for(theme::ACCENT)))
                                .corner_radius(6)
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_top(|ui| {
                                        theme::glyph(ui, Icon::Alert, ink);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(reason)
                                                    .size(theme::SMALL_TEXT)
                                                    .color(ink),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                        }
                    }
                });
            }
        });
    design::specimen_card_chrome(ui.painter(), list_card.response.rect, 8.0_f32, None, p, dark);
    open
}

const CACHED: Color32 = Color32::from_rgb(102, 154, 208);

fn paint_token_bar_aligned(
    ui: &mut Ui,
    usage: &Value,
    max: u64,
    width: f32,
    is_chartable: bool,
) -> egui::Response {
    let p = theme::palette(ui);
    let bar_w = width.max(24.0_f32);
    let (bounds, response) =
        ui.allocate_exact_size(egui::vec2(bar_w, 16.0_f32), egui::Sense::hover());
    let track = egui::Rect::from_center_size(bounds.center(), egui::vec2(bar_w, 9.0_f32));
    let radius = 4_u8;
    let painter = ui.painter();
    painter.rect_filled(track, radius, p.field);
    if is_chartable {
        if let (Some(input), Some(output)) = (
            usage["input_tokens"].as_u64(),
            usage["output_tokens"].as_u64(),
        ) {
            let cached = usage["cached_input_tokens"]
                .as_u64()
                .filter(|n| *n <= input)
                .unwrap_or(0);
            let fresh = input.saturating_sub(cached);
            let segments: Vec<(u64, Color32)> = [(fresh, TEAL), (cached, CACHED), (output, PURPLE)]
                .into_iter()
                .filter(|&(tokens, _)| tokens > 0)
                .collect();
            if !segments.is_empty() && max > 0 {
                let clip = painter.clip_rect().intersect(track);
                if clip.width() > 0.0_f32 && clip.height() > 0.0_f32 {
                    let clipped = painter.with_clip_rect(clip);
                    let mut x = track.left();
                    let last_idx = segments.len() - 1;
                    for (idx, &(tokens, color)) in segments.iter().enumerate() {
                        let seg_w = (bar_w * (tokens as f64 / max as f64) as f32).max(1.5_f32);
                        let right = (x + seg_w).min(track.right());
                        if right > x {
                            let lr = if idx == 0 { radius } else { 0_u8 };
                            let rr = if idx == last_idx { radius } else { 0_u8 };
                            clipped.rect_filled(
                                egui::Rect::from_min_max(
                                    egui::pos2(x, track.top()),
                                    egui::pos2(right, track.bottom()),
                                ),
                                egui::CornerRadius {
                                    nw: lr,
                                    sw: lr,
                                    ne: rr,
                                    se: rr,
                                },
                                p.ink(color).gamma_multiply(0.88_f32),
                            );
                        }
                        x = right;
                        if x >= track.right() {
                            break;
                        }
                    }
                }
            }
        }
    }
    painter.rect_stroke(
        track,
        radius,
        Stroke::new(0.6_f32, p.border.gamma_multiply(0.65_f32)),
        egui::StrokeKind::Inside,
    );
    response
}

fn token_bar(
    ui: &mut Ui,
    usage: &Value,
    max: u64,
    width: f32,
    is_chartable: bool,
    tip: &str,
) -> bool {
    let resp = paint_token_bar_aligned(ui, usage, max, width, is_chartable);
    ui.interact(
        resp.rect,
        ui.id().with("token-bar-click"),
        egui::Sense::click(),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .on_hover_text(tip)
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
