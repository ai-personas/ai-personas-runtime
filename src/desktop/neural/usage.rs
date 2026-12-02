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
    ) -> Option<String> {
        eyebrow(ui, "Telemetry & storage");
        ui.heading("Usage");
        let refresh = ui
            .horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.storage, false, "Selected activity");
                ui.selectable_value(&mut self.storage, true, "Workspace storage");
                if !self.storage && activities.len() > 1 {
                    ui.add_space(8.);
                    let current = activities
                        .iter()
                        .find(|(id, _)| id == work)
                        .map(|(_, t)| home::short_text(t, 36))
                        .unwrap_or_else(|| "Choose activity…".into());
                    egui::ComboBox::from_id_salt("usage-activity-picker")
                        .selected_text(current)
                        .width(260.)
                        .show_ui(ui, |ui| {
                            for (id, title) in activities {
                                ui.selectable_value(work, id.clone(), home::short_text(title, 48))
                                    .on_hover_text(title);
                            }
                        });
                }
                ui.add_space(8.);
                ui.small_button("Refresh").clicked()
            })
            .inner;
        if !self.storage && work.is_empty() {
            self.scope = None;
            self.pending = None;
            self.report = None;
            ui.weak("Select an activity to inspect its calls.");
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
                    open = activity_view(ui, report, status, &mut self.selected_call, &mut self.gaps_only);
                }
            });
        open
    }
}

fn value(v: &Value) -> String {
    v.as_u64()
        .map(number)
        .unwrap_or_else(|| "Unreported".to_owned())
}

fn fact(ui: &mut Ui, label: &str, detail: String, color: Color32) {
    let p = theme::palette(ui);
    let ink = p.ink(color);
    let resp = card(ui)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, p.border))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            ui.label(
                RichText::new(label.to_uppercase())
                    .monospace()
                    .size(10.0_f32)
                    .color(p.muted)
                    .extra_letter_spacing(0.9),
            );
            ui.add_space(2.0_f32);
            ui.label(RichText::new(detail).size(23.0_f32).strong().color(ink));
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

fn reasoning_receipts(ui: &mut Ui, report: &Value, status: &Value) -> Option<String> {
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
                    let (mark, hover) = ui.allocate_exact_size(egui::vec2(32., 36.), egui::Sense::hover());
                    design::persona_mark(ui, mark, name, persona_color(actor));
                    hover.on_hover_text(actor);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(name).on_hover_text(actor);
                            let count = row["calls"].as_u64().unwrap_or_default();
                            ui.weak(format!("{count} {}", if count == 1 { "call" } else { "calls" }));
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
    report: &Value,
    status: &Value,
    selected_call: &mut Option<String>,
    gaps_only: &mut bool,
) -> Option<String> {
    let totals = &report["totals"];
    let p = theme::palette(ui);
    let cards = [
        ("Reported tokens", &totals["total_tokens"]["sum"], p.text),
        ("Reported input", &totals["input_tokens"]["sum"], TEAL),
        ("Reported output", &totals["output_tokens"]["sum"], PURPLE),
        ("Recorded calls", &report["call_count"], theme::ACCENT),
    ];
    let columns = if ui.available_width() < 560.0_f32 { 2 } else { 4 };
    for (row_idx, group) in cards.chunks(columns).enumerate() {
        if row_idx > 0 {
            ui.add_space(6.0_f32);
        }
        ui.columns(group.len(), |cols| {
            for (column, (label, quantity, color)) in cols.iter_mut().zip(group) {
                fact(column, label, value(quantity), *color);
            }
        });
    }
    let cached = &totals["cached_input_tokens"];
    let cost = &totals["actual_cost_microusd"];
    ui.add_space(5.0_f32);
    ui.label(format!("Token total available for {} of {} calls. {} inputs verified against completed receipts.",
        totals["total_tokens"]["reported"], report["call_count"], report["verified_completed_inputs"]));
    if let Some(n) = cached["sum"].as_u64() {
        ui.small(format!("{} cached input tokens reported (included in input).", number(n)));
    }
    if let Some(amount) = cost["sum"].as_u64() {
        ui.small(format!(
            "Reported charge of {:.6} USD across {} calls. {} calls have no reported charge.",
            amount as f64 / 1_000_000.,
            cost["reported"],
            cost["missing"]
        ));
    } else {
        ui.small("No charge amount is available. This does not mean the calls were free.");
    }
    let coverage: Vec<_> = [("input_tokens", "Input"), ("cached_input_tokens", "Cached input"), ("output_tokens", "Output")]
        .into_iter().filter(|(key, _)| totals[*key]["reported"] != totals["total_tokens"]["reported"])
        .map(|(key, label)| format!("{label}: {}/{} calls", totals[key]["reported"], report["call_count"]))
        .collect();
    if !coverage.is_empty() { ui.small(coverage.join(" · ")); }
    let calls = report["calls"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !calls.is_empty() {
        let mut by_actor: BTreeMap<&str, (u64, u64, u64, u64)> = BTreeMap::new();
        let mut decisions = KindStats::default();
        let mut appraisals = KindStats::default();
        let mut comparisons = KindStats::default();
        let mut init_calls = 0_u64;
        for c in calls {
            let actor = s(c, "actor");
            let e = by_actor.entry(actor).or_default();
            e.0 += 1;
            if let Some(tok) = c["usage"]["total_tokens"].as_u64() {
                e.1 += tok;
                e.3 += 1;
            }
            e.2 += c["usage"]["output_tokens"].as_u64().unwrap_or(0);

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
        if !by_actor.is_empty() {
            ui.add_space(8.0_f32);
            let draw_personas = |ui: &mut Ui| {
                card(ui)
                    .corner_radius(8)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .show(ui, |ui| {
                        ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
                        section(
                            ui,
                            "Per-persona breakdown",
                            &format!("{} participants", by_actor.len()),
                        );
                        let max_tok = by_actor
                            .values()
                            .map(|v| v.1)
                            .max()
                            .unwrap_or(0);
                        let max_calls = by_actor
                            .values()
                            .map(|v| v.0)
                            .max()
                            .unwrap_or(1)
                            .max(1) as f32;
                        for (&actor, &(n_calls, total_tok, out_tok, reported_tok)) in &by_actor {
                            let hue = p.ink(persona_color(actor));
                            let name = persona_label(status, actor);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(name).strong().color(hue));
                                let detail = if reported_tok > 0 {
                                    format!(
                                        "{} · {} tok ({} out)",
                                        counted(n_calls, "call", "calls"),
                                        number(total_tok),
                                        number(out_tok),
                                    )
                                } else {
                                    format!(
                                        "{} · tokens unreported",
                                        counted(n_calls, "call", "calls"),
                                    )
                                };
                                ui.small(RichText::new(detail).color(p.muted));
                            });
                            let frac = if max_tok > 0 {
                                (total_tok as f32 / max_tok as f32).clamp(0.02, 1.0)
                            } else {
                                (n_calls as f32 / max_calls).clamp(0.02, 1.0)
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
                                .rect_filled(fill, 3.0_f32, hue.gamma_multiply(0.82));
                            ui.add_space(4.0_f32);
                        }
                    });
            };
            let draw_kinds = |ui: &mut Ui| {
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
                            ("Pre-decision appraisals", appraisals, theme::ACCENT, 0),
                            ("Behavioral comparisons", comparisons, PURPLE, 0),
                        ];
                        let total_calls = calls.len().max(1) as f64;
                        let (strip_rect, strip_resp) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 8.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect_filled(strip_rect, 4.0_f32, p.field);
                        let mut x = strip_rect.left();
                        for &(_, stats, tone, _) in &kind_rows {
                            if stats.count == 0 {
                                continue;
                            }
                            let seg_w = (strip_rect.width()
                                * (stats.count as f64 / total_calls) as f32)
                                .max(3.0_f32);
                            let right = (x + seg_w).min(strip_rect.right());
                            ui.painter().rect_filled(
                                egui::Rect::from_min_max(
                                    egui::pos2(x, strip_rect.top()),
                                    egui::pos2(right, strip_rect.bottom()),
                                ),
                                2.0_f32,
                                p.ink(tone).gamma_multiply(0.85),
                            );
                            x = (right + 1.0_f32).min(strip_rect.right());
                        }
                        strip_resp.on_hover_text(format!(
                            "Ordinary decisions: {}  ·  Pre-decision appraisals: {}  ·  Behavioral comparisons: {}",
                            decisions.count, appraisals.count, comparisons.count
                        ));
                        ui.add_space(7.0_f32);
                        for (label, stats, tone, sub_init) in kind_rows {
                            let ink = p.ink(tone);
                            let share = 100.0 * stats.count as f64 / total_calls;
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(ink, "●");
                                ui.label(
                                    RichText::new(label)
                                        .strong()
                                        .color(if stats.count > 0 { p.text } else { p.muted }),
                                );
                                theme::badge(ui, &number(stats.count), if stats.count > 0 { tone } else { p.muted });
                                let detail = if stats.count == 0 {
                                    "0%".to_owned()
                                } else {
                                    let tok_note = if stats.reported_tokens > 0 {
                                        format!("{} tok", number(stats.tokens))
                                    } else {
                                        "tokens unreported".to_owned()
                                    };
                                    if sub_init > 0 {
                                        format!("{share:.0}% · {tok_note} · incl. {sub_init} init")
                                    } else {
                                        format!("{share:.0}% · {tok_note}")
                                    }
                                };
                                ui.small(RichText::new(detail).color(p.muted));
                            });
                            let (bar, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 5.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(bar, 2.5_f32, p.field);
                            if stats.count > 0 {
                                let frac = (stats.count as f64 / total_calls) as f32;
                                let fill = egui::Rect::from_min_size(
                                    bar.min,
                                    egui::vec2(
                                        (bar.width() * frac).max(3.0_f32).min(bar.width()),
                                        bar.height(),
                                    ),
                                );
                                ui.painter()
                                    .rect_filled(fill, 2.5_f32, ink.gamma_multiply(0.82));
                            }
                            ui.add_space(4.0_f32);
                        }
                    });
            };
            if ui.available_width() >= 680.0_f32 {
                ui.columns(2, |cols| {
                    draw_personas(&mut cols[0]);
                    draw_kinds(&mut cols[1]);
                });
            } else {
                draw_personas(ui);
                ui.add_space(8.0_f32);
                draw_kinds(ui);
            }
            ui.add_space(4.0_f32);
        }
    }
    let gaps = calls.iter().filter(|c| reporting_gap(c)).count();
    if gaps == 0 { *gaps_only = false; }
    if gaps > 0 && ui.selectable_label(*gaps_only, if *gaps_only { "← Full usage report".into() }
        else { format!("Inspect reporting gaps · {gaps}") }).clicked() {
        *gaps_only = !*gaps_only;
        *selected_call = if *gaps_only && gaps == 1 {
            calls.iter().find(|c| reporting_gap(c)).and_then(|c| c["id"].as_str()).map(str::to_owned)
        } else { None };
    }
    ui.separator();
    if *gaps_only {
        ui.strong("Reporting gaps");
        ui.small("Calls missing token counts or verified inputs. The figures above still cover the whole activity.");
        return call_list(ui, calls, status, selected_call, true);
    }
    let mut open = reasoning_receipts(ui, report, status);
    ui.add_space(6.);
    let sources = report["text_sources"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    section(
        ui,
        "Text supplied to verified calls",
        &format!("{} exact sources", sources.len()),
    );
    for source in sources {
        let reference = s(source, "reference");
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Open ↗").on_hover_text(reference).clicked() {
                open = Some(reference.into());
            }
            if let Some(path) = source["path"].as_str() {
                ui.strong(path).on_hover_text(reference);
            } else {
                ui.monospace(excerpt(reference, 44))
                    .on_hover_text(reference);
            }
        });
        ui.small(format!(
            "{} {}  ·  {} bytes supplied  ·  {} distinct bytes covered",
            value(&source["appearances"]),
            if source["appearances"] == 1 {
                "appearance"
            } else {
                "appearances"
            },
            value(&source["text_bytes_with_repeats"]),
            value(&source["unique_covered_bytes"])
        ));
    }
    if sources.is_empty() {
        ui.weak("No text resource bodies in the verified inputs.");
    }
    let images = report["verified_image_bytes_with_repeats"]
        .as_u64()
        .unwrap_or_default();
    if images > 0 {
        ui.label(format!("{} image bytes supplied", number(images)));
    }
    if let Some(tools) = report["tool_results"].as_object().filter(|o| !o.is_empty()) {
        ui.collapsing("Local tool results and scans", |ui| {
            for (tool, result) in tools {
                ui.horizontal_wrapped(|ui| {
                    ui.monospace(tool);
                    ui.label(format!("{} results", result["results"]));
                    for (key, unit) in [
                        ("scanned_text_bytes", "text bytes scanned"),
                        ("scanned_revisions", "revisions examined"),
                    ] {
                        if let Some(measure) = result.get(key) {
                            ui.weak(format!("{} {unit}", value(&measure["sum"])));
                            if measure["missing"] != 0 {
                                ui.weak(format!("{} missing counts", measure["missing"]));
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
        &format!("{} recorded", report["call_count"]),
    );
    call_list(ui, calls, status, selected_call, false).or(open)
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
                ui.label(call["usage"]["total_tokens"].as_u64().map_or_else(|| "No token total".into(), |n| format!("{} tokens", number(n))));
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
                    ui.label(format!(
                        "{} input  ·  {} cached  ·  {} output tokens",
                        value(&call["usage"]["input_tokens"]),
                        value(&call["usage"]["cached_input_tokens"]),
                        value(&call["usage"]["output_tokens"])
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
    response
        .on_hover_text(format!(
            "{} input tokens, including {} cached. {} output tokens. Select to inspect this call.",
            value(&usage["input_tokens"]),
            value(&usage["cached_input_tokens"]),
            value(&usage["output_tokens"])
        ))
        .clicked()
}

fn storage_view(ui: &mut Ui, report: &Value) {
    let all = &report["distinct_object_payload"];
    ui.columns(2, |cols| {
        fact(
            &mut cols[0],
            "Workspace file bytes",
            value(&report["known_workspace_file_bytes"]),
            TEAL,
        );
        fact(
            &mut cols[1],
            "Retained object bytes",
            value(&all["payload_bytes"]),
            PURPLE,
        );
    });
    ui.small(format!("{} distinct objects. File sizes include SQLite indexes, journals and observed staging files.",value(&all["distinct_objects"])));
    let outputs=&report["private_provider_output"];
    if outputs["receipts"].as_u64().is_some_and(|n|n>0) {
        ui.small(format!("{} further bytes of private provider output across {} receipts.",value(&outputs["payload_bytes"]),value(&outputs["receipts"])));
    }
    let unknown = report["workspace_files_with_unknown_size"]
        .as_u64()
        .unwrap_or(0);
    if unknown > 0 {
        ui.weak(format!("{unknown} workspace file sizes are unavailable."));
    }
    ui.separator();
    section(ui, "Retained by use", "Roles can share the same bytes");
    for (key, label) in [
        ("head_asset_content", "Current asset contents"),
        ("all_retained_asset_content", "All retained asset contents"),
        (
            "asset_revision_metadata",
            "Asset names, versions and qualifications",
        ),
        ("request_snapshots", "Recorded inputs"),
        ("provider_responses", "Provider responses"),
        ("provider_receipts", "Provider receipts"),
        ("event_records", "Event records"),
    ] {
        let role = &report["overlapping_payload_roles"][key];
        ui.horizontal_wrapped(|ui| {
            ui.strong(label);
            ui.label(format!("{} bytes", value(&role["payload_bytes"])));
            ui.weak(format!("{} objects", value(&role["distinct_objects"])));
        });
    }
    ui.collapsing("Database files", |ui| {
        for file in report["database_files_and_observed_staging"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let name = Path::new(s(file, "path"))
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            ui.label(format!(
                "{name}  ·  {}  ·  {} bytes",
                s(file, "state"),
                value(&file["bytes"])
            ));
        }
    });
    ui.add_space(6.);
    ui.small("External working files, unlisted backups, provider-side storage and earlier peak temporary space are unmeasured.");
}
