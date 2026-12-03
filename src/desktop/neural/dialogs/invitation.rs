use super::*;
use ai_personas::neural::live::{RunScope, RunnerObservation};

#[derive(Default)]
pub(in crate::desktop::neural) struct Roster {
    pub(super) selected: BTreeSet<String>,
    query: String,
    focus_search: bool,
}

impl Roster {
    fn show(&mut self, ui: &mut Ui, app: &App) {
        let p = theme::palette(ui);
        let dark = ui.visuals().dark_mode;
        let all_personas = app.records("personas");
        ui.horizontal(|ui| {
            ui.strong("Invite personas");
            if !self.selected.is_empty() {
                modal_pill(
                    ui,
                    &format!("{}/{} selected", self.selected.len(), all_personas.len()),
                    TEAL,
                );
            }
        });
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .hint_text("Find a name or starting profile…")
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.focus_search) {
            search.request_focus();
            search.scroll_to_me(Some(egui::Align::Min));
        }
        let query = self.query.trim().to_lowercase();
        let people: Vec<_> = all_personas
            .iter()
            .map(|r| &r["body"])
            .filter(|person| {
                query.is_empty()
                    || ["id", "label", "seed"]
                        .iter()
                        .any(|k| s(person, k).to_lowercase().contains(&query))
            })
            .collect();
        ui.horizontal_wrapped(|ui| {
            let add = if query.is_empty() {
                "Select all"
            } else {
                "Select matches"
            };
            if ui
                .add_enabled(
                    people.iter().any(|person| !self.selected.contains(s(person, "id"))),
                    egui::Button::new(add).small(),
                )
                .clicked()
            {
                // A concrete set of IDs at click time, never a live invitation rule.
                self.selected
                    .extend(people.iter().map(|person| s(person, "id").to_owned()));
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
            if !query.is_empty() && ui.small_button("Show everyone").clicked() {
                self.query.clear();
            }
        });
        if people.is_empty() {
            ui.weak("No matching personas.");
        }
        for person in people {
            let id = s(person, "id");
            let label = s(person, "label");
            let mut chosen = self.selected.contains(id);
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
            ui.push_id(id, |ui| {
                egui::Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(0.85_f32, border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0_f32;
                            let (sig_rect, sig_resp) = ui.allocate_exact_size(
                                egui::Vec2::splat(26.0_f32),
                                egui::Sense::click(),
                            );
                            app.paint_persona_sigil(ui, sig_rect, id, None);
                            if sig_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_ui(|ui| {
                                    ui.strong(people::starting_profile_credit(person));
                                    ui.label(s(person, "seed"));
                                })
                                .clicked()
                            {
                                chosen = !chosen;
                            }
                            let label_color = if chosen { p.text } else { ink };
                            ui.checkbox(
                                &mut chosen,
                                RichText::new(label).strong().color(label_color),
                            );
                            let (tag, tag_tone) = if epoch == 0 {
                                ("Starting profile".to_owned(), p.muted)
                            } else {
                                (format!("Epoch {epoch}"), ink)
                            };
                            ui.scope(|ui| {
                                modal_pill(ui, &tag, tag_tone);
                            })
                            .response
                            .on_hover_ui(|ui| {
                                ui.strong(people::starting_profile_credit(person));
                                ui.label(s(person, "seed"));
                            });
                        });
                    });
            });
            if chosen {
                self.selected.insert(id.to_owned());
            } else {
                self.selected.remove(id);
            }
        }
    }

    fn address_line(&mut self, ui: &mut Ui, app: &App) {
        let names: Vec<_> = self.selected.iter().map(|id| app.label(id)).collect();
        let summary = match names.as_slice() {
            [] => "No invitees yet".to_owned(),
            [one] => (*one).to_owned(),
            _ => format!("{} invitees · {}", names.len(), names.join(", ")),
        };
        let detail = if names.is_empty() {
            "Choose who receives this invitation.".to_owned()
        } else {
            self.selected
                .iter()
                .map(|id| format!("{} · {id}", app.label(id)))
                .collect::<Vec<_>>()
                .join("\n")
        };
        ui.horizontal(|ui| {
            eyebrow(ui, "To");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let edit = if names.is_empty() {
                    "Choose invitees…"
                } else {
                    "Edit invitees…"
                };
                if ui.small_button(edit).clicked() {
                    self.focus_search = true;
                    ui.ctx().request_repaint();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(summary).strong()).truncate())
                        .on_hover_text(detail);
                });
            });
        });
    }
}

/// Some actions submit to a listener already in place. Saving an invitation
/// never creates another executor or clears a pause.
pub(super) fn form(
    app: &App,
    ui: &mut Ui,
    social: bool,
    brief: &mut String,
    roster: &mut Roster,
    sources: &mut SourceFiles,
    edition: Option<&SourceEdition>,
) -> Option<bool> {
    let accent = if social { TEAL } else { theme::ACCENT };
    let can_submit_shortcut = !sources.picker.busy()
        && !roster.selected.is_empty()
        && (social || !brief.trim().is_empty());
    let shortcut_submit = consume_submit_shortcut(ui, app, can_submit_shortcut);
    let body = |ui: &mut Ui| {
        modal_plate(ui, Some(accent), |ui| {
            let p = theme::palette(ui);
            if let Some(source) = edition {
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
            } else {
                eyebrow(ui, "Persona Studio  /  Invitation");
                ui.label(
                    RichText::new(if social {
                        "Start a conversation"
                    } else {
                        "Brief your ensemble"
                    })
                    .size(18.0_f32)
                    .strong()
                    .color(p.text),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(if social {
                            "An opening topic is optional. Each persona decides whether and how to join."
                        } else {
                            "Describe what you want to receive. Each persona chooses its contribution, tools and collaborators."
                        })
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                    )
                    .wrap(),
                );
            }
        });
        ui.add_space(6.0_f32);
        ui.strong(if social {
            "Opening topic"
        } else {
            "Requested result"
        });
        multiline(
            ui,
            brief,
            if social {
                "Leave open for participants to choose…"
            } else {
                "What should you be able to use when the work is done?"
            },
        );
        sources.picker.show(ui, &mut sources.files);
        ui.add_space(7.0_f32);
        roster.show(ui, app);
        ui.add_space(4.0_f32);
    };
    if ui.ctx().content_rect().height() >= 370.0_f32 {
        let address_height = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
        let max_body_h =
            (ui.ctx().content_rect().height() - 216.0_f32 - address_height).max(96.0_f32);
        let height = (ui.available_height() - 94.0_f32 - address_height).clamp(96.0_f32, max_body_h);
        egui::ScrollArea::vertical()
            .id_salt("invitation-body")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, body);
    } else {
        let mut body = body;
        body(ui);
    }
    ui.separator();
    roster.address_line(ui, app);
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
    ui.label(
        RichText::new(detail)
            .small()
            .color(theme::palette(ui).muted),
    );
    let eligible = !sources.picker.busy()
        && !roster.selected.is_empty()
        && (social || !brief.trim().is_empty());
    let mut submit = None;
    ui.horizontal_wrapped(|ui| {
        let primary_clicked = ui.add_enabled(eligible, theme::primary(action)).clicked();
        if primary_clicked || shortcut_submit {
            submit = Some(can_start);
        }
        if can_start
            && ui
                .add_enabled(eligible, egui::Button::new("Save without starting"))
                .clicked()
        {
            submit = Some(false);
        }
        ui.label(
            RichText::new(format!(
                "{} to submit",
                ui.ctx().format_shortcut(&SUBMIT_SHORTCUT)
            ))
            .size(11.0_f32)
            .color(theme::palette(ui).muted),
        );
    });
    submit
}
