//! Show the selected evidence in place using Studio's verified event journal.
use super::*;

pub(super) fn event<'a>(events: &'a [Value], reference: &str) -> Option<&'a Value> {
    Some(&events[super::super::home_navigation::event_position(events, reference)?])
}

pub(super) fn sender(status: &Value, e: &Value) -> String {
    let actor = s(e, "actor");
    if let Some(operator) = super::super::operator_desk::author(e) {
        format!("{operator} · operator")
    } else if e["invocation"].is_null() {
        actor.to_owned()
    } else {
        name(status, actor).to_owned()
    }
}

fn paint_participant_crest(
    ui: &Ui,
    rect: egui::Rect,
    status: &Value,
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
        spec.epoch = items(status, "personas")
            .find(|row| row["body"]["id"] == id)
            .and_then(|row| row["body"]["epoch"].as_u64())
            .unwrap_or(0);
        design::persona_sigil(ui, rect, name(status, id), persona_color(id), &spec);
    }
}

pub(super) fn show(
    ctx: &egui::Context,
    status: &Value,
    events: &[Value],
    stack: &mut Vec<String>,
    allow_escape: bool,
) -> Option<Action> {
    let reference = stack.last()?;
    let e = event(events, reference)?;
    let body = &e["body"];
    let actor_id = s(e, "actor");
    let sender_label = sender(status, e);
    let sender_is_operator =
        super::super::operator_desk::author(e).is_some() || e["invocation"].is_null();
    let target_id = s(e, "target");
    let target_is_room = target_id == "*";
    let target_is_persona =
        !target_is_room && target_id != "user" && items(status, "personas").any(|p| p["body"]["id"] == target_id);
    let target = match target_id {
        "*" => "Activity",
        "user" => "User inbox",
        id => name(status, id),
    };
    let mut visible = true;
    let popup_open_before = egui::Popup::is_any_open(ctx);
    let mut action = None;
    let mut back = false;

    let scrim_id = egui::Id::new("relationship-exchange-scrim");
    let win_id = egui::Id::new("relationship-exchange-reader");
    let scrim = design::backdrop_scrim(ctx, scrim_id, egui::Order::Foreground);
    if scrim.clicked() && !popup_open_before && !egui::Popup::is_any_open(ctx) {
        visible = false;
    }
    ctx.set_sublayer(
        egui::LayerId::new(egui::Order::Foreground, scrim_id),
        egui::LayerId::new(egui::Order::Foreground, win_id),
    );

    let pal = theme::Palette::new(ctx.style().visuals.dark_mode);
    let viewport = ctx.content_rect().shrink(12.0_f32);
    let room =
        (viewport.size() - theme::titled_window_chrome(ctx)).max(egui::vec2(240.0_f32, 160.0_f32));
    let win_frame = egui::Frame::window(&ctx.style())
        .fill(pal.canvas)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(egui::CornerRadius::same(9))
        .inner_margin(egui::Margin::same(14))
        .shadow(pal.elevated_shadow());

    egui::Window::new("Recorded exchange")
        .id(win_id)
        .order(egui::Order::Foreground)
        .frame(win_frame)
        .open(&mut visible)
        .collapsible(false)
        .constrain_to(viewport)
        .default_size(egui::vec2(580.0_f32, 460.0_f32).min(room))
        .min_size(egui::vec2(240.0_f32, 160.0_f32).min(room))
        .max_size(room)
        .resizable(true)
        .show(ctx, |ui| {
            let p = theme::palette(ui);
            ui.horizontal_wrapped(|ui| {
                theme::badge(ui, &title(s(e, "kind")), TEAL);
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
                paint_participant_crest(ui, s_rect, status, actor_id, sender_is_operator, false);
                let sender_col = if sender_is_operator {
                    p.text
                } else {
                    p.ink(persona_color(actor_id))
                };
                ui.label(
                    RichText::new(&sender_label)
                        .size(16.0_f32)
                        .strong()
                        .color(sender_col),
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
                    status,
                    target_id,
                    !target_is_persona && !target_is_room,
                    target_is_room,
                );
                let target_col = if target_is_persona {
                    p.ink(persona_color(target_id))
                } else {
                    p.text
                };
                ui.label(
                    RichText::new(target)
                        .size(16.0_f32)
                        .strong()
                        .color(target_col),
                )
                .on_hover_text(target_id);
            });
            let work = work_name(status, s(e, "work"));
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

            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(7)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .shadow(p.shadow())
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .max_height(scroll_max_h)
                        .id_salt(("exchange-text", reference))
                        .show(ui, |ui| {
                            if let Some(text) = body["text"].as_str() {
                                theme::message_body(ui, text);
                            } else if matches!(
                                s(e, "kind"),
                                "agreement_proposed" | "agreement_response"
                            ) {
                                ui.strong(s(body, "title"));
                                if let Some(position) = body["position"].as_str() {
                                    ui.label(format!("Position · {}", title(position)));
                                }
                                if let Some(edition) =
                                    body["agreement"].as_str().or(body["reference"].as_str())
                                {
                                    ui.add_space(4.0_f32);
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
                                        theme::message_body(ui, text);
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
    if visible
        && allow_escape
        && !popup_open_before
        && !egui::Popup::is_any_open(ctx)
        && ctx.memory(|m| m.top_modal_layer().is_none())
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        visible = false;
    }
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
    ui.small(if history["offset"] == 0 {
        "Recent"
    } else {
        "On this page"
    });
    for row in entries.iter().rev() {
        let (rect, response) = ui.allocate_exact_size(egui::vec2(17., 18.), egui::Sense::click());
        let c = rect.center();
        let (color, direction, sign) = match s(row, "direction") {
            "sent" => (pal.ink(TEAL), "Sent", 1.0_f32),
            "received" => (pal.ink(PURPLE), "Received", -1.0_f32),
            _ => (pal.muted, "Activity-wide", 0.0_f32),
        };
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, 3.0_f32, pal.hover);
        }
        if sign == 0. {
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(8., 8.)),
                2.0_f32,
                Stroke::new(1.4_f32, color),
                egui::StrokeKind::Inside,
            );
        } else {
            ui.painter().line_segment(
                [
                    c + egui::vec2(-5. * sign, 0.),
                    c + egui::vec2(4. * sign, 0.),
                ],
                Stroke::new(1.7_f32, color),
            );
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    c + egui::vec2(6. * sign, 0.),
                    c + egui::vec2(0., -4.),
                    c + egui::vec2(0., 4.),
                ],
                color,
                Stroke::NONE,
            ));
        }
        let label = format!(
            "{direction} · {} · {}",
            title(s(row, "kind")),
            s(row, "created_utc")
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), &label)
        });
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
            .clicked()
        {
            *action = Some(Action::Inspect(s(row, "reference").into()));
        }
    }
}
