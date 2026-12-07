use super::*;
use ai_personas::neural::live::{RunScope, RunnerObservation};
use std::fmt::Write as _;

fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        haystack
            .as_bytes()
            .windows(needle_lower.len())
            .any(|w| w.eq_ignore_ascii_case(needle_lower.as_bytes()))
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

#[derive(Default)]
pub(in crate::desktop::neural) struct Roster {
    pub(super) selected: BTreeSet<String>,
    initialized: bool,
    query: String,
    query_lower: String,
    matched: Vec<usize>,
    count_pill_key: (usize, usize),
    count_pill: String,
    tag_buf: String,
    focus_search: bool,
}

impl Roster {
    pub(super) fn select_all_from(&mut self, app: &App) {
        for record in app.records("personas") {
            let id = s(&record["body"], "id");
            if !id.is_empty() {
                self.selected.insert(id.to_owned());
            }
        }
    }

    pub(super) fn ensure_initialized(&mut self, app: &App) {
        if !self.initialized && !app.snapshot.status.is_null() {
            if self.selected.is_empty() {
                self.select_all_from(app);
            }
            self.initialized = true;
        }
    }

    fn show(&mut self, ui: &mut Ui, app: &App) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let all_personas = app.records("personas");
        ui.horizontal(|ui| {
            ui.strong("Invite personas");
            if !self.selected.is_empty() {
                let key = (self.selected.len(), all_personas.len());
                if self.count_pill_key != key {
                    self.count_pill_key = key;
                    self.count_pill.clear();
                    let _ = write!(&mut self.count_pill, "{}/{} selected", key.0, key.1);
                }
                modal_pill(ui, &self.count_pill, TEAL);
            }
        });
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Find a name or starting profile…")
                .desired_width(f32::INFINITY),
        );
        if search.changed() {
            self.query_lower.clear();
            let trimmed = self.query.trim();
            if trimmed.is_ascii() {
                self.query_lower.push_str(trimmed);
                self.query_lower.make_ascii_lowercase();
            } else {
                self.query_lower.extend(trimmed.chars().flat_map(char::to_lowercase));
            }
        }
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
            search.scroll_to_me(Some(egui::Align::Min));
        }
        self.matched.clear();
        for (idx, record) in all_personas.iter().enumerate() {
            let person = &record["body"];
            if self.query_lower.is_empty()
                || ["id", "label", "seed"]
                    .iter()
                    .any(|k| contains_ignore_case(s(person, k), &self.query_lower))
            {
                self.matched.push(idx);
            }
        }
        let has_query = !self.query_lower.is_empty();
        ui.horizontal_wrapped(|ui| {
            let add = if !has_query {
                "Select all"
            } else {
                "Select matches"
            };
            let has_unselected = self
                .matched
                .iter()
                .any(|&idx| !self.selected.contains(s(&all_personas[idx]["body"], "id")));
            if ui
                .add_enabled(has_unselected, egui::Button::new(add).small())
                .clicked()
            {
                // A concrete set of IDs at click time, never a live invitation rule.
                for &idx in &self.matched {
                    let id = s(&all_personas[idx]["body"], "id");
                    if !self.selected.contains(id) {
                        self.selected.insert(id.to_owned());
                    }
                }
            }
            if ui
                .add_enabled(
                    !self.selected.is_empty(),
                    egui::Button::new("Clear selection").small(),
                )
                .clicked()
            {
                self.selected.clear();
            }
            if has_query && ui.small_button("Show everyone").clicked() {
                self.query.clear();
                self.query_lower.clear();
            }
        });
        if self.matched.is_empty() {
            ui.weak("No matching personas.");
        }
        for i in 0..self.matched.len() {
            let person = &all_personas[self.matched[i]]["body"];
            let id = s(person, "id");
            let label = s(person, "label");
            let was_chosen = self.selected.contains(id);
            let mut chosen = was_chosen;
            let hue = persona_color(id);
            let ink = p.ink(hue);
            let epoch = person["epoch"].as_u64().unwrap_or(0);
            let fill = if chosen {
                p.field
                    .lerp_to_gamma(hue, if dark { 0.14_f32 } else { 0.10_f32 })
            } else {
                p.field
            };
            let border = if chosen {
                ink.gamma_multiply(if dark { 0.55_f32 } else { 0.45_f32 })
            } else {
                p.border
            };
            let (tag, tag_tone) = if epoch == 0 {
                ("Starting profile", p.muted)
            } else {
                self.tag_buf.clear();
                let _ = write!(&mut self.tag_buf, "Epoch {epoch}");
                (self.tag_buf.as_str(), ink)
            };
            ui.push_id(id, |ui| {
                let mut prepared = egui::Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(0.85_f32, border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .begin(ui);
                {
                    let ui = &mut prepared.content_ui;
                    ui.set_min_width(ui.available_width());
                    ui.style_mut().interaction.selectable_labels = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0_f32;
                        // Painted checkbox indicator (whole card handles click so zero double-toggle)
                        let (chk_rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(16.0_f32),
                            egui::Sense::hover(),
                        );
                        let chk_fill = if chosen {
                            ink
                        } else {
                            p.panel
                        };
                        let chk_stroke = if chosen {
                            Stroke::new(1.0_f32, ink)
                        } else {
                            Stroke::new(1.1_f32, p.muted)
                        };
                        ui.painter().rect(
                            chk_rect,
                            3.5_f32,
                            chk_fill,
                            chk_stroke,
                            egui::StrokeKind::Inside,
                        );
                        if chosen {
                            let check_ink = if dark {
                                Color32::from_rgb(24, 25, 27)
                            } else {
                                Color32::from_rgb(255, 253, 248)
                            };
                            theme::paint_icon(
                                ui.painter(),
                                chk_rect.shrink(3.0_f32),
                                Icon::Check,
                                check_ink,
                            );
                        }
                        let (sig_rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(26.0_f32),
                            egui::Sense::hover(),
                        );
                        app.paint_persona_sigil(ui, sig_rect, id, None);
                        let label_color = if chosen { p.text } else { ink };
                        ui.label(RichText::new(label).strong().color(label_color));
                        modal_pill(ui, tag, tag_tone);
                    });
                }
                let card_resp = prepared.allocate_space(ui);
                let interact = ui
                    .interact(
                        card_resp.rect,
                        ui.id().with("roster-card-click"),
                        egui::Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        ui.strong(people::starting_profile_credit(person));
                        ui.label(s(person, "seed"));
                    });
                interact.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Checkbox,
                        ui.is_enabled(),
                        chosen,
                        label,
                    )
                });
                if interact.hovered() && !chosen {
                    prepared.frame.fill = p.hover;
                    prepared.frame.stroke = Stroke::new(1.0_f32, p.border_for(hue));
                } else if interact.has_focus() {
                    prepared.frame.stroke = Stroke::new(1.25_f32, p.accent);
                }
                prepared.paint(ui);
                if interact.clicked() {
                    chosen = !chosen;
                }
            });
            if chosen != was_chosen {
                if chosen {
                    self.selected.insert(id.to_owned());
                } else {
                    self.selected.remove(id);
                }
            }
        }
    }

    pub(super) fn address_line(&mut self, ui: &mut Ui, app: &App) {
        let selected_count = self.selected.len();
        let summary = match selected_count {
            0 => RichText::new("No invitees yet"),
            1 => RichText::new(
                self.selected
                    .iter()
                    .next()
                    .map_or("", |id| app.label(id)),
            ),
            _ => {
                let mut text = String::new();
                let _ = write!(&mut text, "{selected_count} invitees · ");
                for (i, id) in self.selected.iter().enumerate() {
                    if i > 0 {
                        text.push_str(", ");
                    }
                    text.push_str(app.label(id));
                }
                RichText::new(text)
            }
        }
        .strong();
        ui.horizontal(|ui| {
            eyebrow(ui, "To");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let edit = if selected_count == 0 {
                    "Choose invitees…"
                } else {
                    "Edit invitees…"
                };
                if ui.small_button(edit).clicked() {
                    self.focus_search = true;
                    ui.ctx().request_repaint();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(summary).truncate())
                        .on_hover_ui(|ui| {
                            ui.set_max_width(ui.spacing().tooltip_width);
                            if self.selected.is_empty() {
                                ui.label("Choose who receives this invitation.");
                            } else {
                                let mut detail = String::new();
                                for (i, id) in self.selected.iter().enumerate() {
                                    if i > 0 {
                                        detail.push('\n');
                                    }
                                    let _ = write!(&mut detail, "{} · {id}", app.label(id));
                                }
                                ui.label(detail);
                            }
                        });
                });
            });
        });
    }
}

pub(super) struct FooterState {
    pub action: &'static str,
    pub detail: &'static str,
    pub can_start: bool,
    pub eligible: bool,
    pub shortcut_submit: bool,
}

/// Some actions submit to a listener already in place. Saving an invitation
/// never creates another executor or clears a pause.
pub(super) fn show_body(
    app: &App,
    ui: &mut Ui,
    social: bool,
    brief: &mut String,
    roster: &mut Roster,
    sources: &mut SourceFiles,
    edition: Option<&SourceEdition>,
    fresh: bool,
) -> FooterState {
    let accent = if social { TEAL } else { theme::ACCENT };
    let can_submit_shortcut = !sources.picker.busy()
        && !roster.selected.is_empty()
        && (social || !brief.trim().is_empty());
    let shortcut_submit = consume_submit_shortcut(ui, app, can_submit_shortcut);

    if let Some(source) = edition {
        modal_plate(ui, Some(accent), |ui| {
            let p = theme::palette(ui);
            eyebrow(ui, "Starting edition");
            ui.add(
                egui::Label::new(
                    RichText::new(&source.title)
                        .size(17.0_f32)
                        .strong()
                        .color(p.text),
                )
                .wrap(),
            );
            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0_f32;
                let issuer_is_ai = app.is_persona(&source.issuer);
                let issuer_label = app.label(&source.issuer);
                if issuer_is_ai {
                    let (sig_rect, _) = ui.allocate_exact_size(
                        egui::Vec2::splat(22.0_f32),
                        egui::Sense::hover(),
                    );
                    app.paint_persona_sigil(ui, sig_rect, &source.issuer, None);
                } else {
                    human_crest(ui, 22.0_f32);
                }
                ui.label(
                    RichText::new("Issued by")
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                );
                ui.label(
                    RichText::new(issuer_label)
                        .strong()
                        .color(if issuer_is_ai {
                            p.ink(persona_color(&source.issuer))
                        } else {
                            p.text
                        }),
                );
                if !issuer_is_ai {
                    modal_pill(ui, "OPERATOR", theme::ACCENT);
                }
                if let Some((_, rev)) = source.reference.rsplit_once('@') {
                    ui.scope(|ui| {
                        modal_pill(ui, &format!("rev {rev}"), theme::ACCENT);
                    })
                    .response
                    .on_hover_text(&source.reference);
                }
            });
            ui.add_space(2.0_f32);
            ui.label(
                RichText::new(
                    "Invite personas to check or revise this edition in a new activity.",
                )
                .size(11.5_f32)
                .color(p.muted),
            );
        });
        ui.add_space(6.0_f32);
    } else {
        let p = theme::palette(ui);
        ui.add(
            egui::Label::new(
                RichText::new(if social {
                    "An opening topic is optional. Each persona decides whether and how to join."
                } else {
                    "Describe the task or open question. Each persona chooses its approach, tools, and collaborators."
                })
                .size(theme::SMALL_TEXT)
                .color(p.muted),
            )
            .wrap(),
        );
        ui.add_space(6.0_f32);
    }

    ui.strong(if social {
        "Opening topic"
    } else {
        "Task brief"
    });
    let brief_resp = multiline(
        ui,
        brief,
        if social {
            "Leave open for participants to choose…"
        } else {
            "Describe the problem, goal, or exploration you want the team to pursue..."
        },
    );
    if fresh {
        brief_resp.request_focus();
    }
    sources.picker.show(ui, &mut sources.files);
    ui.add_space(7.0_f32);
    roster.show(ui, app);
    ui.add_space(4.0_f32);

    let held = app
        .records("controls")
        .iter()
        .any(|c| matches!(s(c, "scope"), "global" | "admission") && c["state"] != "running");
    let listening = matches!(
        &app.runner_observation,
        RunnerObservation::Observed {
            session,
            finish_requested_by: None,
            ..
        } if session.watch && session.scope == RunScope::Workspace
    ) && !app
        .following
        .as_ref()
        .is_some_and(|(_, f)| f.load(std::sync::atomic::Ordering::Acquire));
    let can_start = !held
        && app.can_start_run()
        && matches!(app.runner_observation, RunnerObservation::Unobserved);
    let (action, detail) = if held {
        (
            "Queue invitations",
            "Scheduling is on hold. Saving the invitations keeps that control in effect.",
        )
    } else if listening {
        (
            "Send invitations",
            "The workspace is listening. Eligible invitees can respond as soon as they are free.",
        )
    } else if can_start {
        (
            "Invite & run workspace",
            "The workspace will follow eligible activity and incoming replies while Studio is open.",
        )
    } else {
        (
            "Save invitations",
            "Invitations are saved to the activity. Run the workspace to follow all eligible work.",
        )
    };
    let eligible = !sources.picker.busy()
        && !roster.selected.is_empty()
        && (social || !brief.trim().is_empty());

    FooterState {
        action,
        detail,
        can_start,
        eligible,
        shortcut_submit,
    }
}
