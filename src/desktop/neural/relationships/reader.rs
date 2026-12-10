//! Show the selected evidence in place using Studio's verified event journal.
use super::*;

pub(super) fn event<'a>(events: &'a [Value], reference: &str) -> Option<&'a Value> {
    Some(&events[super::super::home_navigation::event_position(events, reference)?])
}

pub(super) fn sender(names: &NameCache, e: &Value) -> String {
    let actor = s(e, "actor");
    if let Some(operator) = super::super::operator_desk::author(e) {
        format!("{operator} · operator")
    } else if e["invocation"].is_null() {
        actor.to_owned()
    } else {
        names.persona(actor).to_owned()
    }
}

fn paint_participant_crest(
    ui: &Ui,
    rect: egui::Rect,
    names: &NameCache,
    id: &str,
    is_operator: bool,
    is_room: bool,
) {
    let p = theme::palette(ui);
    let painter = ui.painter();
    let center = rect.center();
    let r = (rect.width().min(rect.height()) * 0.5_f32).max(4.0_f32);
    if is_room {
        let teal = p.ink(TEAL);
        painter.circle_filled(center, r, p.plinth);
        painter.circle_stroke(
            center,
            r - 0.75_f32,
            Stroke::new(1.2_f32, teal.gamma_multiply(0.70_f32)),
        );
        theme::paint_icon(
            painter,
            egui::Rect::from_center_size(center, egui::Vec2::splat(r * 1.12_f32)),
            theme::Icon::Activity,
            teal,
        );
    } else if is_operator {
        let blue = p.ink(theme::BLUE);
        painter.circle_filled(center, r, p.plinth);
        painter.circle_stroke(
            center,
            r - 0.75_f32,
            Stroke::new(1.2_f32, blue.gamma_multiply(0.70_f32)),
        );
        theme::paint_icon(
            painter,
            egui::Rect::from_center_size(center, egui::Vec2::splat(r * 1.12_f32)),
            theme::Icon::People,
            blue,
        );
    } else {
        let mut spec = design::PersonaSigilSpec::seeded(id);
        spec.epoch = names.persona_epoch(id);
        design::persona_sigil(ui, rect, names.persona(id), persona_color(id), &spec);
    }
}

pub(super) fn show(
    ctx: &egui::Context,
    names: &NameCache,
    events: &[Value],
    stack: &mut Vec<String>,
    allow_escape: bool,
) -> Option<Action> {
    let reference = stack.last()?;
    let e = event(events, reference)?;
    let body = &e["body"];
    let actor_id = s(e, "actor");
    let sender_label = sender(names, e);
    let sender_is_operator =
        super::super::operator_desk::author(e).is_some() || e["invocation"].is_null();
    let target_id = s(e, "target");
    let target_is_room = target_id == "*";
    let target_is_persona =
        !target_is_room && target_id != "user" && names.has_persona(target_id);
    let target = match target_id {
        "*" => "Activity",
        "user" => "User inbox",
        id => names.persona(id),
    };
    let mut visible = true;
    let mut action = None;
    let mut back = false;
    let spec = design::ModalSheetSpec::new("relationship-exchange-reader", "Recorded exchange")
        .surface(design::ModalSurface::Panel)
        .chrome(design::ModalChrome::Accent(theme::TEAL))
        .viewport_margin(12.0_f32)
        .default_size(egui::vec2(580.0_f32, 460.0_f32))
        .min_size(egui::vec2(240.0_f32, 160.0_f32))
        .close_on_escape(allow_escape)
        .escape_while_typing(true);

    design::modal_sheet(ctx, &mut visible, spec, |ui| {
            let p = theme::palette(ui);
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, &title(s(e, "kind")), theme::TEAL);
                ui.label(
                    RichText::new(s(e, "created_utc"))
                        .monospace()
                        .size(11.5_f32)
                        .color(p.muted),
                );
            });
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                let (s_rect, _) =
                    ui.allocate_exact_size(egui::vec2(26.0_f32, 26.0_f32), egui::Sense::hover());
                paint_participant_crest(ui, s_rect, names, actor_id, sender_is_operator, false);
                let sender_col = if sender_is_operator {
                    p.text
                } else {
                    p.ink(persona_color(actor_id))
                };
                ui.label(
                    design::semibold(sender_label.as_str(), 16.0_f32).color(sender_col),
                )
                .on_hover_text(actor_id);
                ui.label(
                    RichText::new("→")
                        .monospace()
                        .size(13.0_f32)
                        .color(p.muted),
                );
                let (t_rect, _) =
                    ui.allocate_exact_size(egui::vec2(26.0_f32, 26.0_f32), egui::Sense::hover());
                paint_participant_crest(
                    ui,
                    t_rect,
                    names,
                    target_id,
                    !target_is_persona && !target_is_room,
                    target_is_room,
                );
                let target_col = if target_is_persona {
                    p.ink(persona_color(target_id))
                } else {
                    p.text
                };
                ui.label(design::semibold(target, 16.0_f32).color(target_col))
                    .on_hover_text(target_id);
            });
            let work = names.work(s(e, "work"));
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(excerpt(work, 105))
                        .size(theme::SMALL_TEXT)
                        .color(p.muted),
                )
                .truncate(),
            )
            .on_hover_text(work);
            ui.add_space(6.0_f32);
            design::divider_h(ui);
            ui.add_space(8.0_f32);

            let refs: Vec<&str> = items(body, "references").filter_map(Value::as_str).collect();
            let item_gap = ui.spacing().item_spacing.y;
            let row_h = ui.spacing().interact_size.y.max(24.0_f32);
            let avail_w = ui.available_width().max(1.0_f32);
            let h_gap = ui.spacing().item_spacing.x;
            let btn_pad_x = ui.spacing().button_padding.x * 2.0_f32;
            let ref_rows = {
                let mut rows = 0_usize;
                let mut line_w = 0.0_f32;
                let mut push_chip = |chars: usize| {
                    let chip_w = (chars as f32 * 8.5_f32 + btn_pad_x).min(avail_w);
                    if rows == 0 {
                        rows = 1;
                        line_w = chip_w;
                    } else if line_w + h_gap + chip_w > avail_w {
                        rows += 1;
                        line_w = chip_w;
                    } else {
                        line_w += h_gap + chip_w;
                    }
                };
                if body["reply_to"].is_string() {
                    push_chip("Read the earlier exchange".len());
                }
                for &source in &refs {
                    let (kind, detail) = source.split_once(':').unwrap_or(("source", source));
                    push_chip(kind.chars().count() + 3 + detail.chars().count().min(32));
                }
                rows
            };
            let refs_reserve = if ref_rows == 0 {
                0.0_f32
            } else {
                8.0_f32 + ref_rows as f32 * (row_h + item_gap)
            };
            let footer_rows = if stack.len() > 1 && avail_w < 260.0_f32 {
                2.0_f32
            } else {
                1.0_f32
            };
            let actions_reserve = 8.0_f32
                + 1.0_f32
                + item_gap
                + 6.0_f32
                + footer_rows * row_h
                + (footer_rows - 1.0_f32) * item_gap;
            let footer_reserve = 24.0_f32 + item_gap + 6.0_f32 + refs_reserve + actions_reserve;
            let scroll_max_h = (ui.available_height() - footer_reserve).clamp(80.0_f32, 360.0_f32);

            let body_fill = if p.dark { p.field } else { p.canvas };
            egui::Frame::new()
                .fill(body_fill)
                .stroke(Stroke::new(1.0_f32, p.hairline))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .max_height(scroll_max_h)
                        .id_salt(("exchange-text", reference))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if let Some(text) = body["text"].as_str() {
                                document::message_markdown(ui, text);
                            } else if matches!(
                                s(e, "kind"),
                                "agreement_proposed" | "agreement_response"
                            ) {
                                let ag_title = s(body, "title");
                                if !ag_title.trim().is_empty() {
                                    ui.label(design::semibold(ag_title, 14.5_f32).color(p.text));
                                }
                                if let Some(position) = body["position"].as_str() {
                                    ui.label(
                                        RichText::new(format!("Position · {}", title(position)))
                                            .size(12.5_f32)
                                            .color(p.muted),
                                    );
                                }
                                for (lbl, key) in [
                                    ("Terms", "terms"),
                                    ("Rationale", "rationale"),
                                    ("Reason", "reason"),
                                ] {
                                    if let Some(prose) = body[key]
                                        .as_str()
                                        .filter(|t| !t.trim().is_empty())
                                    {
                                        ui.add_space(5.0_f32);
                                        eyebrow(ui, lbl);
                                        document::message_markdown(ui, prose);
                                    }
                                }
                                if let Some(edition) =
                                    body["agreement"].as_str().or(body["reference"].as_str())
                                {
                                    ui.add_space(6.0_f32);
                                    if ui
                                        .button("Open agreement edition")
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        action = Some(Action::Agreement {
                                            work: s(e, "work").into(),
                                            edition: edition.into(),
                                        });
                                    }
                                }
                            } else {
                                let mut rendered = false;
                                for (label, value) in [
                                    ("Contribution", &body["contribution"]),
                                    ("Reason", &body["reason"]),
                                    ("Finding", &body["finding"]),
                                    ("Description", &body["description"]),
                                    ("Commitment", &body["commitment"]),
                                    ("Human review", &body["decision"]["reason"]),
                                ] {
                                    if let Some(text) = value.as_str() {
                                        if rendered {
                                            ui.add_space(6.0_f32);
                                        }
                                        eyebrow(ui, label);
                                        document::message_markdown(ui, text);
                                        rendered = true;
                                    }
                                }
                                if !rendered {
                                    if let Ok(json) = serde_json::to_string_pretty(body) {
                                        design::code_block(ui, Some("Event payload"), &json, true);
                                    }
                                }
                            }
                        });
                });

            if body["reply_to"].is_string() || !refs.is_empty() {
                ui.add_space(8.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if let Some(parent) = body["reply_to"].as_str() {
                        if ui
                            .small_button("Read the earlier exchange")
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(parent)
                            .clicked()
                        {
                            action = Some(Action::Inspect(parent.into()));
                        }
                    }
                    for source in refs {
                        let (kind, detail) = source.split_once(':').unwrap_or(("source", source));
                        if ui
                            .small_button(format!("{} · {}", title(kind), excerpt(detail, 32)))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(source)
                            .clicked()
                        {
                            action = Some(Action::Inspect(source.into()));
                        }
                    }
                });
            }

            ui.add_space(8.0_f32);
            design::divider_h(ui);
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                if stack.len() > 1 {
                    back = ui
                        .small_button("← Back")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked();
                }
                if ui
                    .small_button("Open full record ↗")
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(reference)
                    .clicked()
                {
                    action = Some(Action::Raw(reference.clone()));
                }
            });
        });
    if back {
        stack.pop();
    }
    if !visible {
        stack.clear();
    }
    action
}

pub(super) fn markers(ui: &mut Ui, history: &Value, action: &mut Option<Action>) {
    let Some(entries) = history["encounters"].as_array().filter(|e| !e.is_empty()) else {
        return;
    };
    let pal = theme::palette(ui);
    ui.label(
        RichText::new(if history["offset"] == 0 {
            "Recent"
        } else {
            "On this page"
        })
        .size(11.0_f32)
        .color(pal.muted),
    );
    for row in entries.iter().rev() {
        let (tone, tag, direction) = match s(row, "direction") {
            "sent" => (TEAL, "→ Sent", "Sent"),
            "received" => (PURPLE, "← Recv", "Received"),
            _ => (theme::BLUE, "• Shared", "Activity-wide"),
        };
        let fill_rest = pal.wash(tone);
        let ink = pal.ink_on(tone, fill_rest);
        let galley = ui.painter().layout_no_wrap(
            tag.to_owned(),
            FontId::proportional(10.5_f32),
            ink,
        );
        let sz = galley.size();
        let chip_w = (sz.x + 10.0_f32).max(40.0_f32);
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(chip_w, 18.0_f32), egui::Sense::click());
        let hovered = response.hovered() || response.has_focus();
        let fill = if hovered {
            fill_rest.lerp_to_gamma(pal.hover, 0.45_f32)
        } else {
            fill_rest
        };
        let border = if hovered {
            Stroke::new(1.0_f32, ink.gamma_multiply(0.8_f32))
        } else {
            Stroke::new(0.8_f32, pal.border_for(tone))
        };
        ui.painter().rect(rect, 4.0_f32, fill, border, egui::StrokeKind::Inside);
        ui.painter().galley(
            egui::pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
            galley,
            ink,
        );
        let kind = s(row, "kind");
        let created_utc = s(row, "created_utc");
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                ui.is_enabled(),
                format!("{direction} · {} · {created_utc}", title(kind)),
            )
        });
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.label(format!("{direction} · {} · {created_utc}", title(kind)));
            })
            .clicked()
        {
            *action = Some(Action::Inspect(s(row, "reference").into()));
        }
    }
}
