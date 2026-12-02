use super::*;
use model::{Entry, Epoch, Profile, Reading};

pub(super) fn show(
    ui: &mut Ui,
    entry: &Entry,
    hue: Color32,
    contract: &FeatureContract,
    focus: &mut usize,
    mut pinned: Option<u64>,
    source: Option<&model::Recorded>,
) -> (Option<u64>, Option<Action>) {
    let p = theme::palette(ui);
    let ink = p.ink(hue);
    let mut action = None;
    let frame = card(ui).corner_radius(10).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let (profile, epochs) = match &entry.reading {
            Reading::Available { profile, epochs } => (profile, epochs.as_slice()),
            Reading::Pending { profile } => (profile, &[][..]),
            Reading::Unavailable { reason } => {
                eyebrow(ui, "Evidence unavailable");
                ui.strong(&entry.owner);
                ui.label(reason);
                return;
            }
        };
        ui.horizontal(|ui| {
            let (mark_rect, mark_resp) =
                ui.allocate_exact_size(egui::vec2(30.0_f32, 34.0_f32), egui::Sense::click());
            design::persona_mark(ui, mark_rect, &profile.label, hue);
            if mark_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("Open {} profile ({})", profile.label, entry.owner))
                .clicked()
            {
                action = Some(Action::Profile(entry.owner.clone()));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0_f32;
                ui.add(
                    egui::Label::new(RichText::new(&profile.label).strong().size(22.0_f32).color(ink))
                        .wrap(),
                );
                ui.small(RichText::new(&entry.owner).color(p.muted));
            });
        });
        ui.add_space(4.0_f32);
        let Some((first, active)) = epochs.first().zip(epochs.last()) else {
            ui.add_space(8.0_f32);
            ui.strong("Awaiting first adoption");
            ui.label("A starting profile is not a numerical model.");
            origin(ui, profile, &mut action);
            return;
        };
        if epochs.len() > 1 {
            let caption = |e: &Epoch| {
                format!(
                    "Epoch {} · {}",
                    e.epoch,
                    if e.epoch == active.epoch {
                        "current".into()
                    } else {
                        title(&e.kind)
                    }
                )
            };
            let selected = pinned
                .and_then(|number| epochs.iter().find(|e| e.epoch == number))
                .unwrap_or(active);
            egui::ComboBox::from_id_salt("epoch")
                .selected_text(caption(selected))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut pinned,
                        None,
                        format!("Current · epoch {}", active.epoch),
                    );
                    for e in epochs.iter().rev() {
                        ui.selectable_value(
                            &mut pinned,
                            Some(e.epoch),
                            format!("Epoch {} · {}", e.epoch, title(&e.kind)),
                        );
                    }
                });
        } else {
            theme::badge(ui, "Epoch 1 · first and current", ink);
        }
        let chosen = pinned
            .and_then(|number| epochs.iter().find(|e| e.epoch == number))
            .unwrap_or(active);
        if let Some(source) = source {
            let supplied = source.owner == entry.owner
                && source.epoch == chosen.epoch
                && source.package == chosen.package;
            if supplied {
                theme::badge(ui, "Supplied to the recorded decision", ink);
            } else {
                ui.small("Local comparison · not supplied");
            }
        }
        if chosen.epoch > 1 {
            ui.add_space(6.0_f32);
            evolution_delta_strip(ui, contract, first, chosen, focus);
        }
        ui.add_space(7.0_f32);
        let mut plot = |ui: &mut Ui| {
            chart(ui, contract, first, chosen, ink, focus);
            let axis = &contract.outputs[*focus];
            let v_first = first.inclinations[&axis.id];
            let v_chosen = chosen.inclinations[&axis.id];
            let delta = v_chosen - v_first;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(title(&axis.id)).strong());
                ui.monospace(format!("{v_first:+.3} → {v_chosen:+.3}"));
                if chosen.epoch > 1 && delta.abs() >= 1e-4 {
                    let tone = if delta >= 0.0 { TEAL } else { theme::ACCENT };
                    theme::badge(ui, &format!("{delta:+.2}"), tone);
                }
            });
            ui.small(if chosen.epoch == 1 {
                "First model on this input"
            } else if first.package == chosen.package {
                "Back at the first package"
            } else if first.numerical == chosen.numerical {
                "Different package · same parameters"
            } else if first.inclinations == chosen.inclinations {
                "Changed parameters · same outputs here"
            } else {
                "Changed parameters and outputs here"
            });
        };
        let mut details = |ui: &mut Ui| {
            if ui
                .button("Inspect decisions →")
                .on_hover_text("Open the actual inputs and choices for this exact generation")
                .clicked()
            {
                action = Some(Action::Generation(
                    entry.owner.clone(),
                    chosen.change.clone(),
                ));
            }
            ui.collapsing("Model & origin", |ui| {
                ui.strong(format!("Epoch {} · {}", chosen.epoch, title(&chosen.kind)));
                ui.add(egui::Label::new(&chosen.reason).wrap());
                ui.horizontal_wrapped(|ui| {
                    for (label, exact) in [
                        ("Adoption decision", &chosen.decision),
                        ("Package", &chosen.package),
                    ] {
                        if ui.link(label).on_hover_text(exact).clicked() {
                            action = Some(Action::Inspect(exact.clone()));
                        }
                    }
                });
                origin(ui, profile, &mut action);
                if ui.button("Open persona profile").clicked() {
                    action = Some(Action::Profile(entry.owner.clone()));
                }
            });
        };
        if ui.available_width() >= 630. {
            ui.columns(2, |col| {
                plot(&mut col[0]);
                details(&mut col[1]);
            });
        } else {
            plot(ui);
            ui.add_space(8.);
            details(ui);
        }
        ui.collapsing("All inclinations", |ui| {
            egui::Grid::new("inclinations")
                .min_col_width(0.)
                .spacing([8., 3.])
                .striped(true)
                .show(ui, |ui| {
                    ui.small("Inclination");
                    ui.small("First");
                    ui.small(format!("E{}", chosen.epoch));
                    ui.end_row();
                    for axis in &contract.outputs {
                        ui.small(title(&axis.id)).on_hover_text(&axis.meaning);
                        for value in [first.inclinations[&axis.id], chosen.inclinations[&axis.id]] {
                            ui.label(RichText::new(format!("{value:+.3}")).monospace().small())
                                .on_hover_text(value.to_string());
                        }
                        ui.end_row();
                    }
                });
        });
    });
    let rect = frame.response.rect.shrink(1.0_f32);
    ui.painter().line_segment(
        [
            rect.left_top() + egui::vec2(10.0_f32, 0.0_f32),
            rect.right_top() - egui::vec2(10.0_f32, 0.0_f32),
        ],
        Stroke::new(2.0_f32, ink),
    );
    (pinned, action)
}

/// Highlight the top 3 shifted inclination axes between Epoch 1 and an evolved epoch.
fn evolution_delta_strip(
    ui: &mut Ui,
    contract: &FeatureContract,
    first: &Epoch,
    chosen: &Epoch,
    focus: &mut usize,
) {
    let p = theme::palette(ui);
    let teal_ink = p.ink(TEAL);
    let mut shifts: Vec<(usize, &str, &str, f64, f64, f64)> = contract
        .outputs
        .iter()
        .enumerate()
        .filter_map(|(idx, axis)| {
            let v1 = first.inclinations.get(&axis.id).copied()?;
            let vn = chosen.inclinations.get(&axis.id).copied()?;
            let delta = vn - v1;
            (delta.is_finite() && delta.abs() >= 1e-4).then_some((
                idx,
                axis.id.as_str(),
                axis.meaning.as_str(),
                v1,
                vn,
                delta,
            ))
        })
        .collect();
    shifts.sort_by(|a, b| b.5.abs().total_cmp(&a.5.abs()));
    shifts.truncate(3);

    let dark = ui.visuals().dark_mode;
    let strip_fill = p
        .panel
        .lerp_to_gamma(teal_ink, if dark { 0.09 } else { 0.06 });
    egui::Frame::new()
        .fill(strip_fill)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(7)
        .inner_margin(egui::Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 2.0_f32).max(0.0_f32));
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("E{} → E{}", first.epoch, chosen.epoch))
                        .monospace()
                        .size(11.0_f32)
                        .strong()
                        .color(teal_ink),
                );
                ui.label(
                    RichText::new("EVOLUTION DELTA")
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted)
                        .extra_letter_spacing(0.9),
                );
            });
            if shifts.is_empty() {
                ui.small(RichText::new(if first.package == chosen.package {
                    "Rolled back to the first package · Δ 0.00"
                } else if first.numerical == chosen.numerical {
                    "Same numerical parameters as E1 · Δ 0.00"
                } else {
                    "No output shift on this situation · Δ 0.00"
                }).color(p.muted));
                return;
            }
            ui.add_space(4.0_f32);
            ui.horizontal_wrapped(|ui| {
                for &(axis_idx, axis_id, meaning, v1, vn, delta) in &shifts {
                    let tone = if delta >= 0.0 { TEAL } else { theme::ACCENT };
                    let badge_ink = p.ink(tone);
                    let selected = *focus == axis_idx;
                    let arrow = if delta >= 0.0 { "↑" } else { "↓" };
                    let chip_fill = badge_ink.gamma_multiply(if selected { 0.22 } else { 0.11 });
                    let chip_stroke = Stroke::new(
                        if selected { 1.2_f32 } else { 0.8_f32 },
                        badge_ink.gamma_multiply(if selected { 0.85 } else { 0.35 }),
                    );
                    let chip = egui::Frame::new()
                        .fill(chip_fill)
                        .stroke(chip_stroke)
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(7, 2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0_f32;
                                ui.label(
                                    RichText::new(title(axis_id))
                                        .size(theme::SMALL_TEXT)
                                        .strong()
                                        .color(badge_ink),
                                );
                                ui.label(
                                    RichText::new(format!("{arrow}{delta:+.2}"))
                                        .monospace()
                                        .size(12.0_f32)
                                        .color(badge_ink),
                                );
                            });
                        })
                        .response;
                    let hit = ui
                        .interact(
                            chip.rect,
                            ui.id().with(("evo-delta", axis_idx)),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(format!(
                            "{meaning}\nE{}: {v1:+.3} → E{}: {vn:+.3} (Δ {delta:+.3})\nClick to spotlight across all portraits",
                            first.epoch, chosen.epoch
                        ));
                    hit.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            selected,
                            title(axis_id),
                        )
                    });
                    if hit.clicked() {
                        *focus = axis_idx;
                    }
                }
            });
        });
}

fn origin(ui: &mut Ui, profile: &Profile, action: &mut Option<Action>) {
    ui.small(format!("Starting profile by {}", profile.seed_author));
    ui.add(egui::Label::new(&profile.seed).wrap());
    if ui
        .link("Original identity record")
        .on_hover_text(&profile.origin)
        .clicked()
    {
        *action = Some(Action::Inspect(profile.origin.clone()));
    }
}

/// One vertical axis per named output, in contract order (not elapsed time).
/// Shapes, text equivalents and a keyboard-operable selector accompany colour.
fn chart(
    ui: &mut Ui,
    contract: &FeatureContract,
    first: &Epoch,
    chosen: &Epoch,
    ink: Color32,
    focus: &mut usize,
) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 95.0_f32), egui::Sense::click());
    let p = theme::palette(ui);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0_f32, p.field);
    let left = rect.left() + 22.0_f32;
    let right = (rect.right() - 9.0_f32).max(left + 1.0_f32);
    let x = |i: usize| egui::lerp(left..=right, i as f32 / (contract.outputs.len() - 1) as f32);
    let y = |v: f64| {
        egui::lerp(
            rect.bottom() - 8.0_f32..=rect.top() + 8.0_f32,
            (v as f32 + 1.0_f32) / 2.0_f32,
        )
    };
    let nearest = |pos: egui::Pos2| {
        (((pos.x - left) / (right - left)).clamp(0.0_f32, 1.0_f32)
            * (contract.outputs.len() - 1) as f32)
            .round() as usize
    };
    if let Some(pos) = response
        .interact_pointer_pos()
        .filter(|_| response.clicked())
    {
        *focus = nearest(pos);
    }
    for (value, sign) in [(-1., "−1"), (0., "0"), (1., "+1")] {
        painter.text(
            egui::pos2(left - 4.0_f32, y(value)),
            egui::Align2::RIGHT_CENTER,
            sign,
            FontId::monospace(9.0_f32),
            p.muted,
        );
        painter.line_segment(
            [egui::pos2(left, y(value)), egui::pos2(right, y(value))],
            Stroke::new(1.0_f32, if value == 0. { p.border } else { p.hover }),
        );
    }
    painter.line_segment(
        [
            egui::pos2(x(*focus), rect.top() + 4.0_f32),
            egui::pos2(x(*focus), rect.bottom() - 4.0_f32),
        ],
        Stroke::new(1.2_f32, ink.gamma_multiply(0.55)),
    );
    let series = |e: &Epoch| {
        contract
            .outputs
            .iter()
            .enumerate()
            .map(|(i, a)| egui::pos2(x(i), y(e.inclinations[&a.id])))
            .collect::<Vec<_>>()
    };
    let active = series(chosen);
    let base = series(first);
    // A faint line joins the original hollow points. The smaller solid points
    // remain visible even when the two projections exactly coincide.
    for segment in base.windows(2) {
        painter.line_segment([segment[0], segment[1]], Stroke::new(1.0_f32, p.muted));
    }
    for segment in active.windows(2) {
        painter.line_segment([segment[0], segment[1]], Stroke::new(2.0_f32, ink));
    }
    for (i, (a, b)) in active.iter().zip(base).enumerate() {
        painter.circle_stroke(b, 4.0_f32, Stroke::new(1.0_f32, p.muted));
        if i == *focus {
            painter.circle_stroke(*a, 6.2_f32, Stroke::new(1.0_f32, ink.gamma_multiply(0.45)));
        }
        painter.circle_filled(*a, if i == *focus { 4.0_f32 } else { 2.2_f32 }, ink);
    }
    if let Some(pos) = response.hover_pos() {
        let axis = &contract.outputs[nearest(pos)].id;
        response
            .on_hover_cursor(egui::CursorIcon::Crosshair)
            .on_hover_text(format!(
                "{}\nFirst {:+.6}   Epoch {} {:+.6}\nClick to spotlight across portraits",
                title(axis),
                first.inclinations[axis],
                chosen.epoch,
                chosen.inclinations[axis]
            ));
    }
}
