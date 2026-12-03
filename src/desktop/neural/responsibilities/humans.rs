use super::*;

pub(super) fn show(
    ui: &mut Ui,
    report: &Value,
    operator: &str,
    busy: bool,
    saving: bool,
    drafts: &mut BTreeMap<String, RoleDraft>,
) -> Option<Action> {
    let work = s(report, "work");
    let brief = s(report, "brief");
    let ended = report["phase"] == "dissolved";
    let roles = items(report, "human_roles");
    let active = |r: &&Value| r["state"] == "active";
    let owner = roles.iter().filter(active).find(|r| r["role"] == "owner");
    let active_list: Vec<&Value> = owner
        .into_iter()
        .chain(roles.iter().filter(active).filter(|r| r["role"] != "owner"))
        .collect();
    let now = role_draft::Terms {
        brief,
        body: &report["brief_terms"],
        mine: roles.iter().find(|r| r["operator"] == operator),
        other_owner: owner.is_some_and(|r| r["operator"] != operator),
    };
    let mut action = None;
    if drafts.get(work).is_some_and(|d| d.operator != operator) {
        drafts.remove(work);
    }
    let editing = !operator.is_empty() && drafts.contains_key(work);
    let compact_desk = !editing && active_list.len() <= 1;
    let inactive: Vec<_> = roles.iter().filter(|r| r["state"] != "active").collect();
    let palette = theme::palette(ui);
    let dark = ui.visuals().dark_mode;
    let card_accent = if owner.is_some() {
        TEAL
    } else if !active_list.is_empty() {
        theme::BLUE
    } else {
        palette.muted
    };
    let rendered = egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(8)
        .inner_margin(if compact_desk {
            egui::Margin {
                left: 12,
                right: 10,
                top: 6,
                bottom: 6,
            }
        } else {
            egui::Margin {
                left: 15,
                right: 13,
                top: 10,
                bottom: 10,
            }
        })
        .shadow(palette.shadow())
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let show_cta = !operator.is_empty() && !ended && !drafts.contains_key(work);
            let cta_label = if now.joined() {
                "Edit my part…"
            } else {
                "Choose my part…"
            };
            let cta_tone = if now.joined() { card_accent } else { theme::ACCENT };
            let mut open_draft = false;
            if compact_desk {
                let paint_compact_left = |ui: &mut Ui, act: &mut Option<Action>| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                        let (crest_rect, _) = ui.allocate_exact_size(
                            egui::Vec2::splat(19.0_f32),
                            egui::Sense::hover(),
                        );
                        paint_human_crest(ui, crest_rect, card_accent, !active_list.is_empty());
                        eyebrow(ui, "HUMAN DESK");
                        if let Some(r) = active_list.first() {
                            let (role_label, role_color) = if r["role"] == "owner" {
                                ("Owner", TEAL)
                            } else {
                                ("Contributor", theme::BLUE)
                            };
                            design::pill_tag(ui, role_label, role_color, false, true);
                            ui.strong(s(r, "operator"));
                            let note = s(r, "note").trim();
                            if !note.is_empty() {
                                ui.label(
                                    RichText::new(format!("· {}", excerpt(note, 72)))
                                        .size(12.0_f32)
                                        .color(palette.muted),
                                )
                                .on_hover_text(note);
                            }
                            if ui
                                .small_button("Role record ↗")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(s(r, "reference"))
                                .clicked()
                            {
                                *act = Some(Action::Inspect(s(r, "reference").into()));
                            }
                            if ui
                                .small_button("Who received this?")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *act = Some(Action::RoleReceipts(s(r, "reference").into()));
                            }
                            if let Some(filed) =
                                r["brief"].as_str().filter(|filed| *filed != brief)
                            {
                                if ui
                                    .link(format!(
                                        "Brief {} ↗",
                                        brief_terms::revision(filed)
                                    ))
                                    .on_hover_text(format!("Declared under {filed}"))
                                    .clicked()
                                {
                                    *act = Some(Action::Inspect(filed.into()));
                                }
                            }
                        } else if !ended {
                            meta_chip(
                                ui,
                                "Autonomous ensemble · No human owner",
                                TEAL,
                                Some("Personas coordinate and execute independently unless a human joins"),
                            );
                        } else {
                            ui.label(
                                RichText::new("No active human roles")
                                    .size(12.0_f32)
                                    .color(palette.muted),
                            );
                        }
                    });
                };
                if show_cta && ui.available_width() >= 360.0_f32 {
                    ui.horizontal_top(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if ui
                                .add_enabled_ui(!busy, |ui| {
                                    theme::tinted_btn(ui, cta_label, cta_tone)
                                })
                                .inner
                                .clicked()
                            {
                                open_draft = true;
                            }
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                paint_compact_left(ui, &mut action);
                            });
                        });
                    });
                } else {
                    paint_compact_left(ui, &mut action);
                    if show_cta {
                        ui.add_space(4.0_f32);
                        if ui
                            .add_enabled_ui(!busy, |ui| theme::tinted_btn(ui, cta_label, cta_tone))
                            .inner
                            .clicked()
                        {
                            open_draft = true;
                        }
                    }
                }
                if open_draft {
                    drafts.insert(work.into(), RoleDraft::open(work, operator, &now));
                }
                if !inactive.is_empty() {
                    ui.add_space(2.0_f32);
                    ui.collapsing(
                        format!("Earlier human participants · {}", inactive.len()),
                        |ui| {
                            for r in &inactive {
                                ui.horizontal_wrapped(|ui| {
                                    let (crest, _) = ui.allocate_exact_size(
                                        egui::Vec2::splat(16.0_f32),
                                        egui::Sense::hover(),
                                    );
                                    paint_human_crest(ui, crest, palette.muted, false);
                                    ui.label(s(r, "operator"));
                                    ui.small(if r["state"] == "left" {
                                        "Left this task"
                                    } else {
                                        "Activity ended"
                                    });
                                    if ui.link("Record ↗").clicked() {
                                        action = Some(Action::Inspect(s(r, "reference").into()));
                                    }
                                });
                            }
                        },
                    );
                }
                return;
            }
            let paint_expanded_header = |ui: &mut Ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(7.0_f32, 4.0_f32);
                    let (crest_rect, _) = ui.allocate_exact_size(
                        egui::Vec2::splat(24.0_f32),
                        egui::Sense::hover(),
                    );
                    paint_human_crest(ui, crest_rect, card_accent, !active_list.is_empty());
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0_f32;
                        eyebrow(ui, "HUMAN ROLES  /  OPERATOR DESK");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 3.0_f32);
                            ui.label(
                                RichText::new("Human desk")
                                    .size(15.5_f32)
                                    .strong()
                                    .color(palette.text),
                            );
                            if owner.is_some() {
                                meta_chip(
                                    ui,
                                    "Human owner active",
                                    TEAL,
                                    Some("A human operator has declared task ownership"),
                                );
                            } else if !ended {
                                meta_chip(
                                    ui,
                                    "Autonomous ensemble · No human owner",
                                    TEAL,
                                    Some("Personas coordinate and execute independently unless a human joins"),
                                );
                            }
                            if !active_list.is_empty() {
                                meta_chip(
                                    ui,
                                    &counted(active_list.len() as u64, "human role", "human roles"),
                                    theme::BLUE,
                                    None,
                                );
                            }
                        });
                    });
                });
            };
            if show_cta && ui.available_width() >= 400.0_f32 {
                ui.horizontal_top(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if ui
                            .add_enabled_ui(!busy, |ui| theme::tinted_btn(ui, cta_label, cta_tone))
                            .inner
                            .clicked()
                        {
                            open_draft = true;
                        }
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            paint_expanded_header(ui);
                        });
                    });
                });
            } else {
                paint_expanded_header(ui);
                if show_cta {
                    ui.add_space(5.0_f32);
                    if ui
                        .add_enabled_ui(!busy, |ui| theme::tinted_btn(ui, cta_label, cta_tone))
                        .inner
                        .clicked()
                    {
                        open_draft = true;
                    }
                }
            }
            for (index, r) in active_list.iter().enumerate() {
                if index > 0 {
                    ui.add_space(4.0_f32);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        ui.cursor().min.y,
                        Stroke::new(0.75_f32, palette.hairline),
                    );
                    ui.add_space(5.0_f32);
                } else {
                    ui.add_space(6.0_f32);
                }
                let (role_label, role_color) = if r["role"] == "owner" {
                    ("Owner", TEAL)
                } else {
                    ("Contributor", theme::BLUE)
                };
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0_f32, 4.0_f32);
                    let (crest, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(22.0_f32), egui::Sense::hover());
                    paint_human_crest(ui, crest, role_color, true);
                    theme::badge(ui, role_label, role_color);
                    ui.strong(s(r, "operator"));
                    if ui
                        .small_button("Role record ↗")
                        .on_hover_text(s(r, "reference"))
                        .clicked()
                    {
                        action = Some(Action::Inspect(s(r, "reference").into()));
                    }
                    if ui.small_button("Who received this?").clicked() {
                        action = Some(Action::RoleReceipts(s(r, "reference").into()));
                    }
                });
                let note = s(r, "note").trim();
                if !note.is_empty() {
                    ui.add_space(3.0_f32);
                    egui::Frame::new()
                        .fill(palette.field)
                        .stroke(Stroke::new(0.75_f32, palette.hairline))
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(9, 5))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(note).wrap());
                        });
                }
                if let Some(filed) = r["brief"].as_str().filter(|filed| *filed != brief) {
                    if ui
                        .link(format!(
                            "Declared under brief {} ↗",
                            brief_terms::revision(filed)
                        ))
                        .on_hover_text(filed)
                        .clicked()
                    {
                        action = Some(Action::Inspect(filed.into()));
                    }
                }
            }
            if !active_list.is_empty() {
                ui.add_space(5.0_f32);
            }
            if !inactive.is_empty() {
                ui.collapsing(
                    format!("Earlier human participants · {}", inactive.len()),
                    |ui| {
                        for r in &inactive {
                            ui.horizontal_wrapped(|ui| {
                                let (crest, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(16.0_f32),
                                    egui::Sense::hover(),
                                );
                                paint_human_crest(ui, crest, palette.muted, false);
                                ui.label(s(r, "operator"));
                                ui.small(if r["state"] == "left" {
                                    "Left this task"
                                } else {
                                    "Activity ended"
                                });
                                if ui.link("Record ↗").clicked() {
                                    action = Some(Action::Inspect(s(r, "reference").into()));
                                }
                            });
                        }
                    },
                );
            }
            if operator.is_empty() {
                return;
            }
            if open_draft {
                drafts.insert(work.into(), RoleDraft::open(work, operator, &now));
            }
            if let Some(d) = drafts.get_mut(work) {
                if d.show(ui, &now, busy, saving, &mut action) {
                    drafts.remove(work);
                }
            }
        });
    design::specimen_card_chrome(
        ui.painter(),
        rendered.response.rect,
        8.0_f32,
        Some(card_accent),
        palette,
        dark,
    );
    ui.add_space(6.0_f32);
    action
}
