//! Browse what participants actually decided. Selecting an edition pins it
//! while new work arrives; this projection never schedules a persona.
use super::*;
use ai_personas::neural::store;
use std::{path::Path, sync::OnceLock};

#[derive(Clone, Debug)]
struct CharacterStance {
    leading_drives: Vec<String>,
    restrained_axes: Vec<String>,
    discretionary_effect: String,
}

#[derive(Default)]
pub(super) struct Journal {
    person: Option<String>,
    pinned: Option<String>,
    stances: BTreeMap<(PathBuf, String), Arc<OnceLock<Option<CharacterStance>>>>,
}

impl Journal {
    fn stance(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        selected: &Value,
    ) -> Option<CharacterStance> {
        if let Some(embedded) = selected.get("character_stance") {
            return parse_character_stance(embedded);
        }
        let response_ref = selected["response"].as_str().filter(|r| !r.is_empty());
        let invocation = s(selected, "invocation");
        let id_key = if let Some(reference) = response_ref {
            reference.to_owned()
        } else if !invocation.is_empty() {
            format!("invocation:{invocation}")
        } else {
            return None;
        };
        let slot = self
            .stances
            .entry((root.to_path_buf(), id_key))
            .or_insert_with(|| {
                let slot = Arc::new(OnceLock::new());
                let target = Arc::clone(&slot);
                let root = root.to_path_buf();
                let response_ref = response_ref.map(str::to_owned);
                let invocation = invocation.to_owned();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let loaded =
                        load_character_stance(&root, response_ref.as_deref(), &invocation);
                    let _ = target.set(loaded);
                    ctx.request_repaint();
                });
                slot
            });
        slot.get().and_then(|cached| cached.clone())
    }
}

fn parse_character_stance(value: &Value) -> Option<CharacterStance> {
    let obj = value.as_object()?;
    let clean_list = |key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !clean_axis_label(item).is_empty())
            .map(str::to_owned)
            .collect()
    };
    let leading_drives = clean_list("leading_drives");
    let restrained_axes = clean_list("restrained_axes");
    let discretionary_effect = obj
        .get("discretionary_effect")
        .and_then(Value::as_str)
        .map(clean_effect)
        .unwrap_or("")
        .to_owned();
    if leading_drives.is_empty()
        && restrained_axes.is_empty()
        && discretionary_effect.is_empty()
    {
        return None;
    }
    Some(CharacterStance {
        leading_drives,
        restrained_axes,
        discretionary_effect,
    })
}

fn clean_effect(raw: &str) -> &str {
    raw.trim()
        .trim_matches(|c| matches!(c, '"' | '“' | '”'))
        .trim()
}

fn load_character_stance(
    root: &Path,
    response_ref: Option<&str>,
    invocation: &str,
) -> Option<CharacterStance> {
    let db = store::open_inspection(root).ok()?;
    let digest = response_ref
        .and_then(|r| r.strip_prefix("object:"))
        .filter(|d| !d.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            if invocation.is_empty() {
                return None;
            }
            db.query_row(
                "SELECT response FROM invocations WHERE id = ?1 AND state = 'accepted'",
                [invocation],
                |row| row.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten()
            .filter(|d| !d.is_empty())
        })?;
    let decision: Value = store::object(&db, &digest).ok()?;
    parse_character_stance(&decision["character_stance"])
}

fn clean_axis_label(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['↑', '↓'])
        .trim()
        .replace('_', " ")
}

fn axis_meaning(raw: &str) -> Option<&'static str> {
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

fn stance_pill(ui: &mut Ui, text: &str, color: Color32, emphasized: bool, hover: &str) {
    let fill_alpha = if emphasized { 0.13_f32 } else { 0.09_f32 };
    let stroke_alpha = if emphasized { 0.36_f32 } else { 0.28_f32 };
    let stroke_width = if emphasized { 0.85_f32 } else { 0.75_f32 };
    let mut rich = RichText::new(text).size(theme::SMALL_TEXT).color(color);
    if emphasized {
        rich = rich.strong();
    }
    let frame = egui::Frame::new()
        .fill(color.gamma_multiply(fill_alpha))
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

const STOP_CORAL: Color32 = Color32::from_rgb(237, 133, 130);

fn continuation_badge(ui: &mut Ui, label: &str, color: Color32) {
    let p = theme::palette(ui);
    let ink = p.ink(color);
    let dark = ui.visuals().dark_mode;
    let rich = RichText::new(label)
        .monospace()
        .strong()
        .size(11.0_f32)
        .extra_letter_spacing(1.0_f32)
        .color(ink);
    let frame = egui::Frame::new()
        .fill(ink.gamma_multiply(if dark { 0.10_f32 } else { 0.11_f32 }))
        .stroke(Stroke::new(0.85_f32, ink.gamma_multiply(0.42_f32)))
        .inner_margin(egui::Margin::symmetric(8, 2))
        .corner_radius(6);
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
            frame.show(ui, |ui| {
                ui.add(
                    egui::Label::new(rich)
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .selectable(false),
                );
            });
        },
    );
}

fn render_character_stance(
    ui: &mut Ui,
    p: theme::Palette,
    tint: Color32,
    stance: &CharacterStance,
) {
    let dark = ui.visuals().dark_mode;
    let leading_color = p.ink(TEAL);
    let restrained_color = p.ink(theme::ACCENT.lerp_to_gamma(STOP_CORAL, 0.35_f32));
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("CHARACTER STANCE")
                        .monospace()
                        .size(11.0_f32)
                        .color(p.muted)
                        .extra_letter_spacing(1.1_f32),
                )
                .on_hover_text(
                    "Active character drives and restrained axes steering discretionary choices on this turn.",
                );
                for axis in &stance.leading_drives {
                    let clean = clean_axis_label(axis);
                    if clean.is_empty() {
                        continue;
                    }
                    let hover = match axis_meaning(axis) {
                        Some(meaning) => format!("Leading drive · {meaning}"),
                        None => "Leading drive on this turn".to_owned(),
                    };
                    stance_pill(ui, &format!("↑ {clean}"), leading_color, true, &hover);
                }
                for axis in &stance.restrained_axes {
                    let clean = clean_axis_label(axis);
                    if clean.is_empty() {
                        continue;
                    }
                    let hover = match axis_meaning(axis) {
                        Some(meaning) => format!("Restrained axis · {meaning}"),
                        None => "Restrained axis on this turn".to_owned(),
                    };
                    stance_pill(ui, &format!("↓ {clean}"), restrained_color, false, &hover);
                }
            });
            let effect = clean_effect(&stance.discretionary_effect);
            if !effect.is_empty() {
                ui.add_space(7.0_f32);
                let quote = egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 4,
                        top: 2,
                        bottom: 2,
                    })
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(safe_display(&format!("“{effect}”"), 18.0_f32, p.text))
                                .wrap(),
                        );
                    });
                let qrect = quote.response.rect;
                let rule_bottom = (qrect.bottom() - 2.0_f32).max(qrect.top() + 6.0_f32);
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(qrect.left() + 1.0_f32, qrect.top() + 2.0_f32),
                        egui::pos2(qrect.left() + 3.0_f32, rule_bottom),
                    ),
                    1.0_f32,
                    tint.gamma_multiply(if dark { 0.68_f32 } else { 0.55_f32 }),
                );
            }
        });
}

impl Board {
    pub(in super::super) fn holding_choice(&self, reference: &str) -> bool {
        self.view == View::Journal && self.journal.pinned.as_deref().is_some_and(|id| reference == format!("experience:{id}@1"))
    }
}

enum Action {
    Inspect(String),
    Profile(String),
    Images,
    Preview,
    Character,
    Older,
    Newer,
    Latest,
}

impl App {
    fn resolve_evidence(&self, reference: &str) -> (Option<(&'static str, Color32)>, String) {
        if reference.starts_with("asset:") {
            if let Some(asset) = self
                .snapshot
                .assets
                .iter()
                .find(|a| a["reference"] == reference)
            {
                let path = s(&asset["body"], "path");
                if !path.is_empty() {
                    let pill = ecosystem::format_pill(path);
                    let label = match reference.rsplit_once('@') {
                        Some((_, rev)) => format!("{path} (v{rev})"),
                        None => path.to_owned(),
                    };
                    return (Some(pill), label);
                }
            }
        } else if reference.starts_with("delivery:") {
            let title = self
                .records("deliveries")
                .iter()
                .find(|d| inbox::handle(d) == reference)
                .map(|d| s(&d["body"], "title"))
                .filter(|t| !t.is_empty())
                .or_else(|| {
                    let seq = self.home_index.delivery_issue(reference)?;
                    let idx = self
                        .events
                        .binary_search_by_key(&seq, |e| e["event"].as_i64().unwrap_or(-1))
                        .ok()?;
                    let body = &self.events[idx]["body"];
                    body["title"]
                        .as_str()
                        .or_else(|| body["record"]["title"].as_str())
                        .filter(|t| !t.is_empty())
                });
            if let Some(title) = title {
                let label = match reference.rsplit_once('@') {
                    Some((_, rev)) => format!("{title} (v{rev})"),
                    None => title.to_owned(),
                };
                return (Some(("DELIVERY", PURPLE)), label);
            }
        } else if reference.starts_with("human_request:") {
            if let Some(req) = self
                .records("human_requests")
                .iter()
                .find(|r| inbox::handle(r) == reference)
            {
                let title = s(&req["body"], "title");
                if !title.is_empty() {
                    return (Some(("REQUEST", theme::ACCENT)), title.to_owned());
                }
            }
        } else if reference.starts_with("outcome:") {
            if let Some(out) = self
                .records("outcomes")
                .iter()
                .find(|r| inbox::handle(r) == reference)
            {
                let desc = s(&out["body"], "description");
                if !desc.is_empty() {
                    return (Some(("OUTCOME", TEAL)), excerpt(desc, 80));
                }
            }
        } else if let Some(idx) = home_navigation::event_position(&self.events, reference) {
            let ev = &self.events[idx];
            let seq = ev["event"].as_i64().unwrap_or(0);
            let label = format!(
                "#{seq} · {} {}",
                self.event_author(ev),
                self.event_heading(ev)
            );
            return (Some(("EVENT", theme::BLUE)), excerpt(&label, 86));
        }
        (None, reference.to_owned())
    }
    /// Follow a receipt to the actual choice, even when sender and receiver
    /// worked in different activities. Later choices must not move this view.
    pub(in super::super) fn open_choice_or_record(&mut self, ctx: &egui::Context, reference: String) {
        let call = reference.strip_prefix("experience:").and_then(|r| r.strip_suffix("@1"));
        let choice = call.and_then(|id| {
            self.character_decisions.iter().find(|d| d["invocation"] == id && d["character_use"].is_string())
        });
        if let Some(choice) = choice {
            let work = s(choice, "work").to_owned();
            let person = s(choice, "actor").to_owned();
            let pinned = s(choice, "invocation").to_owned();
            self.open_home_activity(&work);
            self.persona.clone_from(&person);
            self.live_board.view = View::Journal;
            self.live_board.journal.person = Some(person);
            self.live_board.journal.pinned = Some(pinned);
        } else {
            self.open_resource(ctx, reference);
        }
    }

    pub(super) fn decision_journal(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical()
            .id_salt(("decision-journal", &self.work))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let p = theme::palette(ui);
                self.finding_return_link(ui);
                eyebrow(ui, "Activity  /  Decision journal");
                ui.heading("The work in their own words");
                ui.label("Read what each persona judged sufficient, what was still open, and why they chose to continue, wait or stop.");
                ui.add_space(7.0_f32);
                let mut person = self.live_board.journal.person.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut person, None, "Everyone");
                    for member in self.records("participation").iter().map(|r| &r["body"]).filter(|m| m["work"] == self.work) {
                        let id = s(member, "persona");
                        ui.selectable_value(&mut person, Some(id.to_owned()), RichText::new(self.label(id)).color(p.ink(self.color(id))));
                    }
                });
                if person != self.live_board.journal.person {
                    self.live_board.journal.person = person;
                    self.live_board.journal.pinned = None;
                }
                let journal = &self.live_board.journal;
                let mut choices = self.character_decisions.iter().rev().filter(|d| {
                    d["work"] == self.work && d["character_use"].is_string()
                        && journal.person.as_ref().is_none_or(|id| d["actor"] == id.as_str())
                }).peekable();
                let Some(&latest) = choices.peek() else {
                    ui.separator();
                    ui.weak("No accepted work decision under an active character in this selection yet.");
                    return;
                };
                // Walk only as far back as the selected call. Store its identity,
                // not its list offset, so an arrival cannot replace the open record.
                let mut newer = None;
                let selected = loop {
                    let Some(item) = choices.next() else {
                        ui.weak("The selected decision is unavailable.");
                        if ui.button("Show latest").clicked() { self.live_board.journal.pinned = None; }
                        return;
                    };
                    if journal.pinned.as_ref().is_none_or(|id| item["invocation"] == id.as_str()) { break item; }
                    newer = Some(item);
                };
                let older = choices.next();
                let mut action = None;
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(older.is_some(), egui::Button::new("← Older")).clicked() { action = Some(Action::Older); }
                    if ui.add_enabled(newer.is_some(), egui::Button::new("Newer →")).clicked() { action = Some(Action::Newer); }
                    if self.live_board.journal.pinned.is_none() {
                        ui.small("Following latest");
                        if ui.small_button("Hold this decision").clicked() {
                            self.live_board.journal.pinned = selected["invocation"].as_str().map(str::to_owned);
                        }
                    } else {
                        ui.small(if latest["invocation"] == selected["invocation"] { "Held at latest" } else { "Reading history" });
                        if ui.small_button("Follow latest").clicked() { action = Some(Action::Latest); }
                    }
                });
                ui.add_space(7.0_f32);
                let stance = self
                    .live_board
                    .journal
                    .stance(ui.ctx(), &self.root, selected);
                let id = s(selected, "actor");
                let hue = self.color(id);
                let tint = p.ink(hue);
                let actor_name = self.label(id);
                let assessment = &selected["judgment"];
                let (label, color) = match s(assessment, "status") {
                    "ongoing" => ("Work in progress", tint),
                    "blocked" => ("Reports a blocker", p.ink(theme::ACCENT)),
                    "partial" => ("Partial result", p.ink(theme::ACCENT)),
                    "individual_sufficient" => ("Judges own contribution sufficient", tint),
                    "shared_sufficient" => ("Judges shared work sufficient", tint),
                    _ => ("Recorded assessment", p.muted),
                };
                let panel = egui::Frame::new()
                    .fill(p.header)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(8)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 14,
                        top: 14,
                        bottom: 14,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0_f32;
                            let (sig_rect, sig_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(36.0_f32),
                                egui::Sense::click(),
                            );
                            self.paint_persona_sigil(ui, sig_rect, id, Some(self.work.as_str()));
                            if sig_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("Open {actor_name}’s profile"))
                                .clicked()
                            {
                                action = Some(Action::Profile(id.to_owned()));
                            }
                            ui.label(safe_display(actor_name, 25.0_f32, tint))
                                .on_hover_text(id);
                            theme::badge(ui, label, color);
                            if let Some(basis) = selected["basis"].as_str() {
                                let (basis_label, basis_color) = match basis {
                                    "contextual" => ("Contextual", TEAL),
                                    "baseline" => ("Baseline", p.muted),
                                    other => (other, p.muted),
                                };
                                theme::badge(ui, basis_label, basis_color);
                            }
                            let accepted_utc = s(selected, "accepted_utc");
                            if !accepted_utc.is_empty() {
                                ui.label(
                                    RichText::new(accepted_utc)
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                );
                            }
                        });
                        if let Some(stance) = &stance {
                            ui.add_space(8.0_f32);
                            render_character_stance(ui, p, tint, stance);
                        }
                        ui.add_space(if stance.is_some() { 9.0_f32 } else { 5.0_f32 });
                        ui.add(egui::Label::new(s(assessment, "reason")).wrap());
                    });
                let rect = panel.response.rect.shrink(1.0_f32);
                let bar_bottom = (rect.bottom() - 8.0_f32).max(rect.top() + 12.0_f32);
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(rect.left() + 2.5_f32, rect.top() + 8.0_f32),
                        egui::pos2(rect.left() + 5.5_f32, bar_bottom),
                    ),
                    1.5_f32,
                    tint,
                );
                ui.add_space(10.0_f32);
                let remaining = |ui: &mut Ui| {
                    let items = assessment["remaining"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    egui::Frame::new()
                        .fill(p.panel)
                        .stroke(Stroke::new(1.0_f32, p.border))
                        .corner_radius(7)
                        .inner_margin(egui::Margin::symmetric(13, 11))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                eyebrow(ui, "Still needed at this decision");
                                if !items.is_empty() {
                                    ui.label(
                                        RichText::new(format!("·  {}", items.len()))
                                            .monospace()
                                            .size(11.0_f32)
                                            .color(p.muted),
                                    );
                                }
                            });
                            ui.add_space(6.0_f32);
                            if items.is_empty() {
                                ui.label(
                                    RichText::new("No remaining items listed by this persona.")
                                        .color(p.muted),
                                );
                            }
                            for text in items.iter().filter_map(Value::as_str) {
                                ui.add(egui::Label::new(format!("•  {text}")).wrap());
                            }
                        });
                };
                let next = |ui: &mut Ui| {
                    let step = &selected["continuation"];
                    let (badge_label, badge_color, text) = match s(step, "kind") {
                        "ready" => ("CONTINUE", TEAL, s(step, "purpose")),
                        "wait" => ("WAIT", theme::BLUE, s(step, "reason")),
                        "stop" => ("STOP", STOP_CORAL, s(step, "reason")),
                        _ => ("UNRECORDED", p.muted, ""),
                    };
                    let badge_ink = p.ink(badge_color);
                    let dark = ui.visuals().dark_mode;
                    let step_frame = egui::Frame::new()
                        .fill(p.panel.lerp_to_gamma(
                            badge_color,
                            if dark { 0.04_f32 } else { 0.025_f32 },
                        ))
                        .stroke(Stroke::new(
                            1.0_f32,
                            p.border.lerp_to_gamma(badge_ink, 0.24_f32),
                        ))
                        .corner_radius(7)
                        .inner_margin(egui::Margin {
                            left: 15,
                            right: 13,
                            top: 11,
                            bottom: 11,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                eyebrow(ui, "Chosen next step");
                                continuation_badge(ui, badge_label, badge_color);
                            });
                            if !text.is_empty() {
                                ui.add_space(6.0_f32);
                                ui.add(egui::Label::new(text).wrap());
                            }
                            if step["kind"] == "wait" {
                                ui.add_space(5.0_f32);
                                let events = wake_labels(step, |id| self.label(id));
                                ui.label(
                                    RichText::new(if events.is_empty() {
                                        "Wake on any incoming event".to_owned()
                                    } else {
                                        format!("Wake on: {}", events.join(" or "))
                                    })
                                    .size(theme::SMALL_TEXT)
                                    .color(p.muted),
                                );
                                if let Some(time) = step["wake_at_unix"].as_i64() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Scheduled wake · {}",
                                            time_label(time)
                                        ))
                                        .monospace()
                                        .size(11.5_f32)
                                        .color(p.muted),
                                    )
                                    .on_hover_text(format!("Unix timestamp {time}"));
                                }
                            }
                        });
                    let srect = step_frame.response.rect.shrink(1.0_f32);
                    let sbar_bottom = (srect.bottom() - 7.0_f32).max(srect.top() + 11.0_f32);
                    ui.painter().rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(srect.left() + 2.5_f32, srect.top() + 7.0_f32),
                            egui::pos2(srect.left() + 5.0_f32, sbar_bottom),
                        ),
                        1.25_f32,
                        badge_ink,
                    );
                };
                if ui.available_width() >= 630.0_f32 {
                    ui.columns(2, |cols| {
                        let left = egui::Layout::top_down(egui::Align::Min);
                        cols[0].with_layout(left, remaining);
                        cols[1].with_layout(left, next);
                    });
                } else {
                    remaining(ui);
                    ui.add_space(8.0_f32);
                    next(ui);
                }
                ui.add_space(10.0_f32);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Character at this decision…").clicked() { action = Some(Action::Character); }
                    if selected["has_image_inputs"] == true && ui.button("Images at this decision…").clicked() {
                        action = Some(Action::Images);
                    }
                    if ui.button("Preview comparison input…").on_hover_text("Inspect the frozen encounter. Does not sample a response or resume anyone.").clicked() {
                        action = Some(Action::Preview);
                    }
                    if ui.button("Open decision record").clicked() {
                        action = Some(Action::Inspect(format!("experience:{}@1",s(selected,"invocation"))));
                    }
                });
                let evidence = assessment["evidence"].as_array().map(Vec::as_slice).unwrap_or_default();
                if !evidence.is_empty() {
                    egui::CollapsingHeader::new(format!("Evidence cited · {}", evidence.len()))
                        .id_salt(("journal-evidence", s(selected, "invocation")))
                        .show(ui, |ui| {
                            for reference in evidence.iter().filter_map(Value::as_str) {
                                let (pill, label) = self.resolve_evidence(reference);
                                ui.horizontal_wrapped(|ui| {
                                    if let Some((tag, tag_color)) = pill {
                                        theme::badge(ui, tag, tag_color);
                                    }
                                    if ui
                                        .link(&label)
                                        .on_hover_text(reference)
                                        .clicked()
                                    {
                                        action = Some(Action::Inspect(reference.into()));
                                    }
                                });
                            }
                        });
                }
                match action {
                    Some(Action::Preview) => self.encounter.preview(ui.ctx(), &self.root, selected),
                    Some(Action::Character) => self.character_paths.open(ui.ctx(), &self.root, selected),
                    Some(Action::Profile(person)) => self.show_person(&person),
                    Some(Action::Images) => {
                        self.profile_images.open_decision(ui.ctx(), &self.root, id, s(selected, "invocation"));
                        let person = id.to_owned();
                        self.show_person(&person);
                        self.profile_view = people::ProfileView::Images;
                    }
                    Some(Action::Inspect(r)) => self.open_resource(ui.ctx(), r),
                    Some(Action::Newer | Action::Older) => {
                        let target = if matches!(action, Some(Action::Older)) { older } else { newer };
                        self.live_board.journal.pinned = target.and_then(|d| d["invocation"].as_str()).map(str::to_owned);
                    }
                    Some(Action::Latest) => self.live_board.journal.pinned = None,
                    None => {}
                }
            });
    }
}
