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
        let show_search =
            all_personas.len() > 8 || !self.query.is_empty() || self.focus_search;

        if show_search {
            let focus_requested = std::mem::take(&mut self.focus_search);
            let mut search_changed = false;
            let search_resp = ui
                .scope(|ui| {
                    let edit_id = ui.id().with(("studio-search-field", "invite-roster-search"));
                    search_changed = design::search_field(
                        ui,
                        &mut self.query,
                        "Find a name or starting profile…",
                        "invite-roster-search",
                    );
                    if focus_requested {
                        ui.memory_mut(|m| m.request_focus(edit_id));
                    }
                })
                .response;
            if focus_requested {
                search_resp.scroll_to_me(Some(egui::Align::Min));
            }
            if search_changed {
                self.query_lower.clear();
                let trimmed = self.query.trim();
                if trimmed.is_ascii() {
                    self.query_lower.push_str(trimmed);
                    self.query_lower.make_ascii_lowercase();
                } else {
                    self.query_lower
                        .extend(trimmed.chars().flat_map(char::to_lowercase));
                }
            }
            ui.add_space(6.0_f32);
        } else {
            self.focus_search = false;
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
        let has_unselected = self
            .matched
            .iter()
            .any(|&idx| !self.selected.contains(s(&all_personas[idx]["body"], "id")));

        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0_f32;
                if !self.selected.is_empty() && theme::ghost_btn(ui, "Clear").clicked() {
                    self.selected.clear();
                }
                if has_unselected {
                    let add = if has_query {
                        "Select matches"
                    } else {
                        "Select all"
                    };
                    if theme::ghost_btn(ui, add).clicked() {
                        // A concrete set of IDs at click time, never a live invitation rule.
                        for &idx in &self.matched {
                            let id = s(&all_personas[idx]["body"], "id");
                            if !self.selected.contains(id) {
                                self.selected.insert(id.to_owned());
                            }
                        }
                    }
                }
                if has_query && theme::ghost_btn(ui, "Show all").clicked() {
                    self.query.clear();
                    self.query_lower.clear();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 7.0_f32;
                    form_label(ui, "Invite personas");
                    if !all_personas.is_empty() {
                        let key = (self.selected.len(), all_personas.len());
                        if self.count_pill_key != key || self.count_pill.is_empty() {
                            self.count_pill_key = key;
                            self.count_pill.clear();
                            let _ = write!(&mut self.count_pill, "{}/{}", key.0, key.1);
                        }
                        if self.selected.is_empty() {
                            ui.label(
                                RichText::new("None selected")
                                    .size(12.0_f32)
                                    .color(p.muted_subtle()),
                            );
                        } else {
                            modal_pill(ui, &self.count_pill, TEAL);
                        }
                    }
                });
            });
        });
        ui.add_space(6.0_f32);

        if self.matched.is_empty() {
            ui.label(
                RichText::new("No matching personas.")
                    .size(theme::SMALL_TEXT)
                    .color(p.muted_subtle()),
            );
            return;
        }

        // Tactile clickable Optical Astrolabe portrait chips
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0_f32, 7.0_f32);
            let max_chip_w = ui.available_width().max(120.0_f32);
            for i in 0..self.matched.len() {
                let person = &all_personas[self.matched[i]]["body"];
                let id = s(person, "id");
                let label = s(person, "label");
                let was_chosen = self.selected.contains(id);
                let mut chosen = was_chosen;
                let hue = persona_color(id);
                let epoch = person["epoch"].as_u64().unwrap_or(0);

                let base_fill = if chosen {
                    p.panel
                        .lerp_to_gamma(hue, if dark { 0.17_f32 } else { 0.11_f32 })
                } else {
                    p.field
                };
                let name_rich = design::semibold(label, 13.5_f32);
                let sig_size = 28.0_f32;
                let pad_l = 6.0_f32;
                let pad_r = 10.0_f32;
                let pad_y = 5.0_f32;
                let gap_sig = 8.0_f32;
                let gap_ind = 8.0_f32;
                let ind_size = 13.0_f32;

                let epoch_galley = if epoch > 0 {
                    self.tag_buf.clear();
                    let _ = write!(&mut self.tag_buf, "E{epoch}");
                    Some(
                        egui::WidgetText::from(
                            RichText::new(self.tag_buf.as_str())
                                .monospace()
                                .size(10.5_f32),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::FontSelection::Default,
                        ),
                    )
                } else {
                    None
                };
                let epoch_slot = epoch_galley
                    .as_ref()
                    .map_or(0.0_f32, |g| g.size().x + 6.0_f32);
                let fixed_w = pad_l + sig_size + gap_sig + epoch_slot + gap_ind + ind_size + pad_r;
                let max_name_w = (max_chip_w - fixed_w).max(36.0_f32);
                let natural_name = egui::WidgetText::from(name_rich.clone()).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::FontSelection::Default,
                );
                let name_galley = if natural_name.size().x > max_name_w {
                    egui::WidgetText::from(name_rich).into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        max_name_w,
                        egui::FontSelection::Default,
                    )
                } else {
                    natural_name
                };

                let chip_w = (fixed_w + name_galley.size().x).ceil().min(max_chip_w);
                let chip_h = (sig_size + pad_y * 2.0_f32)
                    .max(name_galley.size().y + pad_y * 2.0_f32)
                    .ceil();

                ui.push_id(id, |ui| {
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(chip_w, chip_h), egui::Sense::click());
                    let hovered = resp.hovered();
                    let focused = resp.has_focus();
                    let fill = if chosen {
                        if hovered {
                            p.panel
                                .lerp_to_gamma(hue, if dark { 0.23_f32 } else { 0.16_f32 })
                        } else {
                            base_fill
                        }
                    } else if hovered {
                        p.hover
                    } else {
                        p.field
                    };
                    let stroke = if focused {
                        Stroke::new(1.5_f32, p.accent)
                    } else if chosen {
                        Stroke::new(
                            1.15_f32,
                            if hovered {
                                p.ink_on(hue, fill)
                            } else {
                                p.border_for(hue)
                            },
                        )
                    } else if hovered {
                        Stroke::new(1.0_f32, p.border_for(hue))
                    } else {
                        Stroke::new(0.85_f32, p.hairline)
                    };
                    let name_col = if chosen {
                        p.ink_on(p.text, fill)
                    } else if hovered {
                        p.text
                    } else {
                        p.ink_on(p.muted, fill)
                    };
                    let epoch_col = if chosen {
                        p.ink_on(hue, fill)
                    } else {
                        p.muted_subtle()
                    };

                    if ui.is_rect_visible(rect) {
                        ui.painter().rect(
                            rect,
                            8.0_f32,
                            fill,
                            stroke,
                            egui::StrokeKind::Inside,
                        );
                        let sig_rect = egui::Rect::from_center_size(
                            egui::pos2(rect.left() + pad_l + sig_size * 0.5_f32, rect.center().y),
                            egui::Vec2::splat(sig_size),
                        );
                        app.paint_persona_sigil(ui, sig_rect, id, None);

                        let name_x = sig_rect.right() + gap_sig;
                        let name_w = name_galley.size().x;
                        let name_h = name_galley.size().y;
                        ui.painter().galley(
                            egui::pos2(name_x, rect.center().y - name_h * 0.5_f32),
                            name_galley,
                            name_col,
                        );

                        if let Some(eg) = epoch_galley {
                            let eg_h = eg.size().y;
                            ui.painter().galley(
                                egui::pos2(
                                    name_x + name_w + 6.0_f32,
                                    rect.center().y - eg_h * 0.5_f32,
                                ),
                                eg,
                                epoch_col,
                            );
                        }

                        let ind_rect = egui::Rect::from_center_size(
                            egui::pos2(rect.right() - pad_r - ind_size * 0.5_f32, rect.center().y),
                            egui::Vec2::splat(ind_size),
                        );
                        if chosen {
                            theme::paint_icon(
                                ui.painter(),
                                ind_rect.shrink(1.0_f32),
                                Icon::Check,
                                p.ink_on(hue, fill),
                            );
                        } else {
                            ui.painter().circle_stroke(
                                ind_rect.center(),
                                4.2_f32,
                                Stroke::new(1.0_f32, if hovered { p.muted } else { p.border }),
                            );
                        }
                    }

                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Checkbox,
                            ui.is_enabled(),
                            chosen,
                            label,
                        )
                    });
                    let resp = resp
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_ui(|ui| {
                            let pal = theme::palette(ui);
                            ui.set_max_width(320.0_f32);
                            ui.label(
                                design::semibold(
                                    people::starting_profile_credit(person),
                                    13.0_f32,
                                )
                                .color(pal.text),
                            );
                            let seed_text = s(person, "seed").trim();
                            if !seed_text.is_empty() {
                                ui.add_space(2.0_f32);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(document::excerpt(seed_text, 260))
                                            .size(theme::SMALL_TEXT)
                                            .color(pal.muted),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    if resp.clicked() {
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
        });
    }

    pub(super) fn address_line(&mut self, ui: &mut Ui, app: &App) {
        let p = theme::palette(ui);
        let selected_count = self.selected.len();
        let summary = match selected_count {
            0 => design::medium("No invitees yet", 13.0_f32).color(p.muted_subtle()),
            1 => design::semibold(
                self.selected
                    .iter()
                    .next()
                    .map_or("", |id| app.label(id)),
                13.0_f32,
            )
            .color(p.text),
            _ => {
                let mut text = String::new();
                let _ = write!(&mut text, "{selected_count} invitees · ");
                for (i, id) in self.selected.iter().enumerate() {
                    if i > 0 {
                        text.push_str(", ");
                    }
                    text.push_str(app.label(id));
                }
                design::semibold(text, 13.0_f32).color(p.text)
            }
        };
        ui.horizontal(|ui| {
            ui.label(design::caption("To", p.muted_subtle()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let edit = if selected_count == 0 {
                    "Choose invitees…"
                } else {
                    "Edit invitees…"
                };
                if theme::ghost_btn(ui, edit).clicked() {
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
        editorial_quote(ui, accent, |ui| {
            let p = theme::palette(ui);
            design::quiet_section_label(ui, "Starting edition");
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    design::semibold(document::excerpt(&source.title, 120), 15.5_f32)
                        .color(p.text),
                )
                .wrap(),
            )
            .on_hover_text(&source.title);
            ui.add_space(4.0_f32);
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
                        .color(p.muted_subtle()),
                );
                ui.label(
                    design::semibold(issuer_label, 13.5_f32).color(if issuer_is_ai {
                        p.ink_on(persona_color(&source.issuer), p.panel)
                    } else {
                        p.text
                    }),
                );
                if let Some((_, rev)) = source.reference.rsplit_once('@') {
                    ui.scope(|ui| {
                        modal_pill(ui, &format!("rev {rev}"), theme::ACCENT);
                    })
                    .response
                    .on_hover_text(&source.reference);
                }
            });
            ui.add_space(3.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "Invite personas to check or revise this edition in a new activity.",
                    )
                    .size(12.0_f32)
                    .color(p.muted_subtle()),
                )
                .wrap(),
            );
        });
        ui.add_space(8.0_f32);
        design::divider_h(ui);
        ui.add_space(8.0_f32);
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
        ui.add_space(8.0_f32);
    }

    let brief_label = form_label(
        ui,
        if social {
            "Opening topic"
        } else {
            "Task brief"
        },
    );
    let brief_resp = multiline(
        ui,
        brief,
        if social {
            "Leave open for participants to choose…"
        } else {
            "Describe the problem, goal, or exploration you want the team to pursue..."
        },
    )
    .labelled_by(brief_label.id);
    if fresh {
        brief_resp.request_focus();
    }
    sources.picker.show(ui, &mut sources.files);
    ui.add_space(10.0_f32);
    design::divider_h(ui);
    ui.add_space(8.0_f32);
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
