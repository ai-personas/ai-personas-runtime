//! Inline writing sheet composer and team agreements consensus cards for the
//! right Focus drawer.
use super::{
    compact_action_button, editorial_card, hairline_divider, humanize_token, mono_badge, non_empty,
    secondary_link, status_pill, State, CORAL,
};
use super::super::{
    model::{clip, AgreementSummary, NowState, WorkNode},
    Action, Actions, Tool, View,
};
use super::super::super::widgets::{dual_border, dual_wash, palette_is_dark};
use crate::desktop::{design, theme};
use eframe::egui::{self, pos2, vec2, Color32, FontId, RichText, Sense, Stroke, Ui};

/// Compact amber notice shown inside a writing sheet when the addressed
/// persona(s) are currently `Stopped`, paired with a direct `Wake / Resume…` action.
fn paint_stopped_recipient_notice(
    ui: &mut Ui,
    message: &str,
    render_tip: impl Fn(&mut Ui),
    enabled: bool,
    on_wake: impl FnOnce() -> Action,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = p
        .canvas
        .lerp_to_gamma(p.amber, if dark { 0.085_f32 } else { 0.055_f32 });
    let ink = p.ink_on(p.amber, fill);
    hairline_divider(ui);
    let frame_resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(5)
        .inner_margin(egui::Margin {
            left: 10,
            right: 8,
            top: 5,
            bottom: 5,
        })
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            ui.set_width(avail_w);
            let btn_galley = egui::WidgetText::from(design::semibold("Wake / Resume…", 11.5_f32))
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Button,
                );
            let btn_w = (btn_galley.size().x + ui.spacing().button_padding.x * 2.0_f32 + 4.0_f32)
                .ceil();
            let gap = 8.0_f32;
            if avail_w >= btn_w + gap + 150.0_f32 {
                let text_w = (avail_w - btn_w - gap).max(120.0_f32);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        vec2(text_w, 0.0_f32),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.set_width(text_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(message).size(11.0_f32).color(ink),
                                )
                                .wrap(),
                            );
                        },
                    );
                    if compact_action_button(ui, "Wake / Resume…", p.amber, enabled)
                        .on_hover_ui(|ui| render_tip(ui))
                        .clicked()
                    {
                        actions.push(on_wake());
                    }
                });
            } else {
                ui.add(
                    egui::Label::new(RichText::new(message).size(11.0_f32).color(ink)).wrap(),
                );
                ui.add_space(4.0_f32);
                if compact_action_button(ui, "Wake / Resume…", p.amber, enabled)
                    .on_hover_ui(|ui| render_tip(ui))
                    .clicked()
                {
                    actions.push(on_wake());
                }
            }
        })
        .response;
    let r = frame_resp.rect;
    let spine = egui::Rect::from_min_max(
        pos2(r.left() + 1.0_f32, r.top() + 3.0_f32),
        pos2(r.left() + 3.5_f32, r.bottom() - 3.0_f32),
    );
    ui.painter()
        .rect_filled(spine, egui::CornerRadius::same(1), ink);
}

/// Tactile selectable recipient chip with optional 14px Astrolabe micro-sigil.
fn composer_recipient_chip(
    ui: &mut Ui,
    view: &View,
    persona_id: Option<&str>,
    label: &str,
    tone: Color32,
    selected: bool,
    p: theme::Palette,
    dark: bool,
) -> egui::Response {
    let fill = if selected {
        dual_wash(p, dark, tone)
    } else {
        p.field
    };
    let border = if selected {
        Stroke::new(1.0_f32, dual_border(p, dark, tone))
    } else {
        Stroke::new(0.75_f32, p.hairline)
    };
    let ink = if selected {
        p.ink_on(tone, fill)
    } else {
        p.muted
    };
    let clipped = clip(label, 16);
    let rt = if selected {
        design::semibold(&clipped, 11.0_f32).color(ink)
    } else {
        design::medium(&clipped, 11.0_f32).color(ink)
    };
    let galley = egui::WidgetText::from(rt).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let has_sigil = persona_id.is_some();
    let sigil_w = if has_sigil { 14.0_f32 } else { 0.0_f32 };
    let sigil_gap = if has_sigil { 5.0_f32 } else { 0.0_f32 };
    let pad_l = if has_sigil { 5.0_f32 } else { 9.0_f32 };
    let pad_r = 9.0_f32;
    let w = pad_l + sigil_w + sigil_gap + galley.size().x.ceil() + pad_r;
    let h = 22.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = resp.hovered() || resp.has_focus();
        let draw_fill = if !selected && hovered {
            p.panel.lerp_to_gamma(p.hover, 0.72_f32)
        } else {
            fill
        };
        let draw_border = if !selected && hovered {
            Stroke::new(0.85_f32, p.border_for(tone))
        } else {
            border
        };
        ui.painter().rect(
            rect,
            egui::CornerRadius::same(11),
            draw_fill,
            draw_border,
            egui::StrokeKind::Inside,
        );
        if let Some(pid) = persona_id {
            let sig_rect = egui::Rect::from_center_size(
                pos2(rect.left() + pad_l + sigil_w * 0.5_f32, rect.center().y),
                vec2(sigil_w, sigil_w),
            );
            view.paint_sigil(ui, sig_rect, pid);
        }
        let text_x = rect.left() + pad_l + sigil_w + sigil_gap;
        let text_col = if !selected && hovered { p.text } else { ink };
        ui.painter().galley(
            pos2(text_x, rect.center().y - galley.size().y * 0.5_f32),
            galley,
            text_col,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Shared inline team / room composer framed in an accented `editorial_card`
/// with tactile persona-sigil recipient chips, recessed `p.field` input well,
/// crisp `13.5pt` text input, sculpted keycap hint, and Cmd/Ctrl+Enter send.
pub(super) fn room_composer(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    context_key: &str,
    work_node: &WorkNode,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);

    if state.msg_work != context_key {
        state.msg_work = context_key.to_owned();
        state.msg_target = "*".to_owned();
        state.msg_draft.clear();
    }
    if state.msg_target != "*"
        && !work_node.members.iter().any(|m| m == &state.msg_target)
    {
        state.msg_target = "*".to_owned();
    }

    let recipient_tone = if state.msg_target == "*" {
        p.accent
    } else {
        view.color(&state.msg_target)
    };

    let edit_id = ui.make_persistent_id(("drawer-composer", context_key));
    let has_focus = ui.memory(|m| m.has_focus(edit_id));
    let send_shortcut =
        egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
    let shortcut_pressed = has_focus && ui.input_mut(|i| i.consume_shortcut(&send_shortcut));

    let multi_peer = work_node.members.len() > 1;
    let hint = if state.msg_target == "*" {
        let clipped = clip(&work_node.title, 34);
        if clipped.ends_with('…') || clipped.ends_with("...") {
            format!("Message everyone on {clipped}")
        } else {
            format!("Message everyone on {clipped}…")
        }
    } else if multi_peer {
        format!(
            "Addressed to {} · visible to peers in this work…",
            view.model.label(&state.msg_target)
        )
    } else {
        format!("Message {}…", view.model.label(&state.msg_target))
    };

    let can_send = !view.busy && !state.msg_draft.trim().is_empty();
    let mut trigger_send = shortcut_pressed && can_send;

    editorial_card(ui, Some(recipient_tone), |ui| {
        // Recipient pills: Everyone + work members with 14px Astrolabe micro-sigils
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
            ui.label(design::caption("to", p.muted));
            let all_selected = state.msg_target == "*";
            if composer_recipient_chip(
                ui,
                view,
                None,
                "Everyone",
                p.accent,
                all_selected,
                p,
                dark,
            )
            .on_hover_text("Address everyone (*) in this work")
            .clicked()
            {
                state.msg_target = "*".to_owned();
            }
            for m in &work_node.members {
                let sel = state.msg_target == *m;
                let member_label = view.model.label(m);
                let chip_tip = if multi_peer {
                    format!("Addressed to {member_label} · visible to peers in this work")
                } else {
                    format!("Address {member_label}")
                };
                if composer_recipient_chip(
                    ui,
                    view,
                    Some(m.as_str()),
                    member_label,
                    view.color(m),
                    sel,
                    p,
                    dark,
                )
                .on_hover_text(chip_tip)
                .clicked()
                {
                    state.msg_target = m.clone();
                }
            }
        });
        if state.msg_target != "*" && multi_peer {
            ui.add_space(3.0_f32);
            ui.label(
                RichText::new(format!(
                    "Addressed to {} · visible to peers in this work",
                    view.model.label(&state.msg_target)
                ))
                .size(10.5_f32)
                .color(p.muted),
            );
            ui.add_space(5.0_f32);
        } else {
            ui.add_space(7.0_f32);
        }

        let shell_stroke = if has_focus {
            Stroke::new(1.3_f32, p.ink(recipient_tone))
        } else {
            Stroke::new(0.85_f32, p.border)
        };
        let shell_resp = egui::Frame::new()
            .fill(p.field)
            .stroke(shell_stroke)
            .corner_radius(egui::CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(9, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.scope(|ui| {
                    ui.style_mut()
                        .text_styles
                        .insert(egui::TextStyle::Body, FontId::proportional(13.5_f32));
                    ui.add(
                        egui::TextEdit::multiline(&mut state.msg_draft)
                            .id(edit_id)
                            .frame(false)
                            .font(FontId::proportional(13.5_f32))
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text(RichText::new(hint).size(13.5_f32)),
                    );
                });
                ui.add_space(5.0_f32);
                let (div_r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 1.0_f32), Sense::hover());
                ui.painter().line_segment(
                    [
                        pos2(div_r.left(), div_r.center().y),
                        pos2(div_r.right(), div_r.center().y),
                    ],
                    Stroke::new(0.75_f32, p.hairline),
                );
                ui.add_space(5.0_f32);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0_f32;
                    design::paint_keycap(
                        ui,
                        if cfg!(target_os = "macos") {
                            "⌘↵"
                        } else {
                            "Ctrl+↵"
                        },
                        p,
                    );
                    ui.label(RichText::new("send").size(10.5_f32).color(p.muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let send_tip = if state.msg_target == "*" {
                            "Send to everyone (*) in this work".to_owned()
                        } else if multi_peer {
                            format!(
                                "Send addressed to {} · visible to peers in this work",
                                view.model.label(&state.msg_target)
                            )
                        } else {
                            format!("Send to {}", view.model.label(&state.msg_target))
                        };
                        ui.add_enabled_ui(can_send, |ui| {
                            if theme::primary_btn(ui, "Send")
                                .on_hover_text(send_tip)
                                .clicked()
                            {
                                trigger_send = true;
                            }
                        });
                    });
                });
            })
            .response;
        if has_focus {
            ui.painter().rect_stroke(
                shell_resp.rect.expand(1.5_f32),
                egui::CornerRadius::same(10),
                Stroke::new(2.0_f32, p.ink(recipient_tone).gamma_multiply(0.16_f32)),
                egui::StrokeKind::Outside,
            );
        }

        if trigger_send {
            let text = state.msg_draft.trim().to_owned();
            let recipient = state.msg_target.clone();
            actions.push(Action::SendMessage {
                work: work_node.id.clone(),
                persona: recipient,
                text,
            });
            state.msg_draft.clear();
        }

        if state.msg_target == "*" {
            let stopped: Vec<&str> = work_node
                .members
                .iter()
                .map(String::as_str)
                .filter(|m| {
                    view.model
                        .persona(m)
                        .is_some_and(|pr| pr.state == NowState::Stopped)
                })
                .collect();
            if !stopped.is_empty() {
                let message = if stopped.len() == 1 {
                    format!(
                        "{} is stopped · messages alone won't wake a stopped persona",
                        view.model.label(stopped[0])
                    )
                } else {
                    format!(
                        "{} stopped · messages alone don't wake stopped personas",
                        stopped.len()
                    )
                };
                paint_stopped_recipient_notice(
                    ui,
                    &message,
                    |ui| {
                        ui.label("Review waiting or stopped personas and request fresh decisions");
                    },
                    !view.busy,
                    || Action::ResumeWork(work_node.id.clone()),
                    actions,
                );
            }
        } else if view
            .model
            .persona(&state.msg_target)
            .is_some_and(|pr| pr.state == NowState::Stopped)
        {
            let recipient_label = view.model.label(&state.msg_target);
            let message = format!(
                "{recipient_label} is stopped · messages alone won't wake a stopped persona"
            );
            let target_id = state.msg_target.clone();
            paint_stopped_recipient_notice(
                ui,
                &message,
                |ui| {
                    ui.label(format!(
                        "Review stop and request a fresh decision from {recipient_label}"
                    ));
                },
                !view.busy,
                || Action::ResumePersonaIn {
                    work: work_node.id.clone(),
                    persona: target_id,
                },
                actions,
            );
        }
    });
}

/// Compact above-the-fold direct inline `Message <Persona>… [Send]` bar for
/// `Focus::Persona`'s `Voice & Now` tab (matching `10dac3c` with `13.5pt` text).
#[allow(clippy::too_many_arguments)]
pub(super) fn direct_inline_composer(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    work_id: &str,
    persona_id: &str,
    persona_label: &str,
    persona_state: NowState,
    actions: &mut Actions,
) {
    let ctx_key = format!("persona:{persona_id}@{work_id}");
    if state.msg_work != ctx_key {
        state.msg_work = ctx_key;
        state.msg_target = persona_id.to_owned();
        state.msg_draft.clear();
    }
    let multi_peer = view
        .model
        .work(work_id)
        .is_some_and(|w| w.members.len() > 1);
    editorial_card(ui, None, |ui| {
        let can_send = !view.busy && !state.msg_draft.trim().is_empty();
        let mut trigger_send = false;
        let row_h = ui.spacing().interact_size.y.max(28.0_f32);
        let row = vec2(ui.available_width(), row_h);
        let send_tip = if multi_peer {
            format!("Addressed to {persona_label} · visible to peers in this work")
        } else {
            format!("Send to {persona_label}")
        };
        ui.allocate_ui_with_layout(
            row,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if secondary_link(ui, "↗")
                    .on_hover_text("Open full composer in Activity board")
                    .clicked()
                {
                    actions.push(Action::Message {
                        work: work_id.to_owned(),
                        persona: persona_id.to_owned(),
                    });
                }
                ui.add_enabled_ui(can_send, |ui| {
                    if theme::primary_btn(ui, "Send")
                        .on_hover_text(send_tip.as_str())
                        .clicked()
                    {
                        trigger_send = true;
                    }
                });
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.scope(|ui| {
                        ui.style_mut()
                            .text_styles
                            .insert(egui::TextStyle::Body, FontId::proportional(13.5_f32));
                        let hint = format!("Message {persona_label}…");
                        let mut resp = ui.add(
                            egui::TextEdit::singleline(&mut state.msg_draft)
                                .id(ui.make_persistent_id(("persona-dm", persona_id)))
                                .font(FontId::proportional(13.5_f32))
                                .hint_text(RichText::new(hint).size(13.5_f32))
                                .margin(egui::Margin::symmetric(8, 5))
                                .desired_width(f32::INFINITY),
                        );
                        if multi_peer {
                            resp = resp.on_hover_text(send_tip.as_str());
                        }
                        if resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && can_send
                        {
                            trigger_send = true;
                        }
                    });
                });
            },
        );
        if multi_peer {
            ui.add_space(3.0_f32);
            ui.label(
                RichText::new(format!(
                    "Addressed to {persona_label} · visible to peers in this work"
                ))
                .size(10.5_f32)
                .color(theme::palette(ui).muted),
            );
        }
        if trigger_send {
            let text = state.msg_draft.trim().to_owned();
            actions.push(Action::SendMessage {
                work: work_id.to_owned(),
                persona: persona_id.to_owned(),
                text,
            });
            state.msg_draft.clear();
        }
        if persona_state == NowState::Stopped {
            let message = format!(
                "{persona_label} is stopped · messages alone won't wake a stopped persona"
            );
            paint_stopped_recipient_notice(
                ui,
                &message,
                |ui| {
                    ui.label(format!(
                        "Review stop and request a fresh decision from {persona_label}"
                    ));
                },
                !view.busy,
                || Action::ResumePersonaIn {
                    work: work_id.to_owned(),
                    persona: persona_id.to_owned(),
                },
                actions,
            );
        }
    });
}

fn paint_agreement_hover_ui(
    ui: &mut Ui,
    view: &View,
    w: &WorkNode,
    ag: &AgreementSummary,
    multi_work: bool,
    withdrawn: bool,
) {
    if let Some(full_title) = non_empty(&ag.title) {
        ui.label(full_title);
    } else {
        ui.label(&ag.reference);
    }
    if multi_work && !w.title.trim().is_empty() {
        ui.label(format!("Work: {}", w.title.trim()));
    }
    let author_part = non_empty(&ag.author).map(|a| format!("By {}", view.model.label(a)));
    let scope_part = non_empty(&ag.scope).map(humanize_token);
    match (author_part, scope_part) {
        (Some(a), Some(s)) => {
            ui.label(format!("{a} · {s}"));
        }
        (Some(a), None) => {
            ui.label(a);
        }
        (None, Some(s)) => {
            ui.label(s);
        }
        (None, None) => {}
    }
    if withdrawn {
        if ag.withdrew > 0 {
            ui.label(format!("Withdrawn · {} withdrew", ag.withdrew));
        } else {
            ui.label("Withdrawn");
        }
    } else {
        let signed = ag
            .endorsed
            .saturating_add(ag.dissented)
            .saturating_add(ag.withdrew);
        let denom = ag.participants.max(signed);
        let unsigned = denom.saturating_sub(signed);
        ui.label(format!(
            "{} endorsed · {} dissented · {} withdrew · {} unsigned (of {} seats)",
            ag.endorsed, ag.dissented, ag.withdrew, unsigned, denom
        ));
    }
    if !ag.current_brief {
        ui.label("Recorded under an earlier brief edition");
    }
}

fn paint_agreement_consensus_bar(
    ui: &mut Ui,
    ag: &AgreementSummary,
    on_hover: impl FnOnce(&mut Ui),
    p: theme::Palette,
    dark: bool,
) {
    let width = ui.available_width().max(48.0_f32);
    let height = 6.0_f32;
    let (bar, resp) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let radius = 3u8;
    let painter = ui.painter();
    painter.rect(
        bar,
        radius,
        p.plinth,
        Stroke::new(0.75_f32, p.border),
        egui::StrokeKind::Inside,
    );

    let inner = bar.shrink(1.0_f32);
    let signed = ag
        .endorsed
        .saturating_add(ag.dissented)
        .saturating_add(ag.withdrew);
    let denom = ag.participants.max(signed);
    let unsigned = denom.saturating_sub(signed);

    if denom > 0 && inner.width() > 2.0_f32 && inner.height() > 1.0_f32 {
        let mut segments = [(0usize, Color32::TRANSPARENT); 3];
        let mut seg_len = 0usize;
        for (count, col) in [
            (ag.endorsed, p.ink(theme::GREEN)),
            (ag.dissented, p.ink(CORAL)),
            (ag.withdrew, p.muted.gamma_multiply(0.70_f32)),
        ] {
            if count > 0 {
                segments[seg_len] = (count, col);
                seg_len += 1;
            }
        }
        let gap = if seg_len > 1 && inner.width() > 36.0_f32 {
            1.0_f32
        } else {
            0.0_f32
        };
        let usable = (inner.width() - gap * (seg_len.saturating_sub(1) as f32)).max(0.0_f32);
        let seg_r = radius.saturating_sub(1).max(1);
        let mut x = inner.left();
        for (idx, &(count, col)) in segments[..seg_len].iter().enumerate() {
            let is_last_filled = idx + 1 == seg_len && unsigned == 0;
            let seg_w = if is_last_filled {
                (inner.right() - x).max(0.0_f32)
            } else {
                (usable * (count as f32 / denom as f32)).max(2.0_f32)
            };
            if x < inner.right() && seg_w > 0.0_f32 {
                let x_end = (x + seg_w).min(inner.right());
                let seg_rect = egui::Rect::from_min_max(
                    pos2(x, inner.top()),
                    pos2(x_end, inner.bottom()),
                );
                let corners = egui::CornerRadius {
                    nw: if idx == 0 { seg_r } else { 1 },
                    sw: if idx == 0 { seg_r } else { 1 },
                    ne: if is_last_filled { seg_r } else { 1 },
                    se: if is_last_filled { seg_r } else { 1 },
                };
                painter.rect_filled(seg_rect, corners, col);
            }
            x += seg_w + gap;
        }
        if unsigned > 0 && x < inner.right() - 2.0_f32 {
            let hatch_col = p
                .hairline
                .gamma_multiply(if dark { 0.95_f32 } else { 0.85_f32 });
            let mut hx = x + 3.0_f32;
            let dy = inner.height();
            while hx < inner.right() - 1.0_f32 {
                let x0 = hx.min(inner.right() - 0.8_f32);
                let x1 = (hx - dy * 0.65_f32).max(x + 0.8_f32);
                painter.line_segment(
                    [
                        pos2(x0, inner.top() + 0.4_f32),
                        pos2(x1, inner.bottom() - 0.4_f32),
                    ],
                    Stroke::new(0.65_f32, hatch_col),
                );
                hx += 5.0_f32;
            }
        }
        if denom > 1 && denom <= 12 {
            let tick_col = if dark {
                p.canvas.gamma_multiply(0.65_f32)
            } else {
                p.text.gamma_multiply(0.22_f32)
            };
            for seat in 1..denom {
                let tx = inner.left() + inner.width() * (seat as f32 / denom as f32);
                painter.line_segment(
                    [pos2(tx, inner.top()), pos2(tx, inner.bottom())],
                    Stroke::new(0.75_f32, tick_col),
                );
            }
        }
    }

    resp.on_hover_ui(on_hover);
}

pub(super) fn paint_team_agreements_section(
    ui: &mut Ui,
    view: &View,
    works: &[&WorkNode],
    max_visible: usize,
    actions: &mut Actions,
) {
    let items: Vec<(&WorkNode, &AgreementSummary)> = works
        .iter()
        .flat_map(|&w| w.agreements.iter().map(move |ag| (w, ag)))
        .collect();
    if items.is_empty() {
        return;
    }

    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let multi_work = works.len() > 1;
    let (active_items, withdrawn_items): (
        Vec<(&WorkNode, &AgreementSummary)>,
        Vec<(&WorkNode, &AgreementSummary)>,
    ) = items.into_iter().partition(|(_, ag)| !ag.is_withdrawn());

    let active_total = active_items.len();
    let withdrawn_total = withdrawn_items.len();
    let dissented_agreements = active_items
        .iter()
        .filter(|(_, ag)| ag.dissented > 0)
        .count();
    let consensus_agreements = active_items
        .iter()
        .filter(|(_, ag)| ag.has_consensus())
        .count();

    let (primary_meta, primary_meta_col, card_tone) = if active_total == 0 {
        (format!("{withdrawn_total} withdrawn"), p.muted, None)
    } else if dissented_agreements > 0 {
        (
            format!("{active_total} · ! {dissented_agreements} dissent"),
            p.ink(CORAL),
            Some(CORAL),
        )
    } else if consensus_agreements == active_total {
        (
            format!("✓ {active_total} consensus"),
            p.ink(theme::GREEN),
            Some(theme::GREEN),
        )
    } else {
        (
            format!("{consensus_agreements}/{active_total} consensus"),
            p.muted,
            None,
        )
    };

    ui.add_space(12.0_f32);
    ui.horizontal(|ui| {
        design::quiet_section_label(ui, "Team agreements");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &primary_meta,
                0.0_f32,
                egui::TextFormat {
                    font_id: FontId::monospace(10.0_f32),
                    color: primary_meta_col,
                    ..Default::default()
                },
            );
            if active_total > 0 && withdrawn_total > 0 {
                job.append(
                    &format!(" · {withdrawn_total} withdrawn"),
                    0.0_f32,
                    egui::TextFormat {
                        font_id: FontId::monospace(10.0_f32),
                        color: p.muted,
                        ..Default::default()
                    },
                );
            }
            ui.label(job);
        });
    });
    ui.add_space(4.0_f32);

    editorial_card(ui, card_tone, |ui| {
        let shown_count = active_total.min(max_visible);
        for (idx, &(w, ag)) in active_items.iter().take(shown_count).enumerate() {
            if idx > 0 {
                hairline_divider(ui);
            }
            let signed = ag
                .endorsed
                .saturating_add(ag.dissented)
                .saturating_add(ag.withdrew);
            let denom = ag.participants.max(signed);
            let ratio_denom = if ag.participants > 0 {
                ag.participants
            } else {
                denom
            };
            let has_consensus = ag.has_consensus();
            let title = non_empty(&ag.title)
                .map(|t| clip(t, 64))
                .unwrap_or_else(|| clip(&ag.reference, 40));

            if multi_work && !w.title.trim().is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(clip(&w.title, 38))
                            .monospace()
                            .size(9.5_f32)
                            .color(p.muted),
                    )
                    .truncate(),
                );
            }

            ui.add(egui::Label::new(design::semibold(&title, 12.0_f32).color(p.text)).wrap())
                .on_hover_ui(|ui| paint_agreement_hover_ui(ui, view, w, ag, multi_work, false));

            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5.0_f32, 3.0_f32);
                let ratio_col = if ag.dissented > 0 {
                    p.ink(CORAL)
                } else if has_consensus {
                    p.ink(theme::GREEN)
                } else {
                    p.muted
                };
                ui.label(
                    design::mono_bold(format!("{}/{ratio_denom}", ag.endorsed), 10.5_f32)
                        .color(ratio_col),
                )
                .on_hover_ui(|ui| paint_agreement_hover_ui(ui, view, w, ag, multi_work, false));

                if ag.dissented > 0 {
                    status_pill(ui, &format!("! {} dissent", ag.dissented), CORAL, false);
                } else if has_consensus {
                    status_pill(ui, "✓ consensus", theme::GREEN, false);
                }
                if ag.withdrew > 0 {
                    mono_badge(ui, &format!("{} withdrew", ag.withdrew), p.muted);
                }
                if !ag.current_brief {
                    mono_badge(ui, "prior brief", p.amber);
                }
            });

            ui.add_space(4.0_f32);
            paint_agreement_consensus_bar(
                ui,
                ag,
                |ui| paint_agreement_hover_ui(ui, view, w, ag, multi_work, false),
                p,
                dark,
            );
        }

        if !withdrawn_items.is_empty() {
            if shown_count > 0 {
                hairline_divider(ui);
            }
            let withdrawn_scope_id = if works.len() == 1 {
                works[0].id.clone()
            } else if let Some(wid) = view.scope_work {
                wid.to_owned()
            } else {
                let mut ids: Vec<&str> = works.iter().map(|w| w.id.as_str()).collect();
                ids.sort_unstable();
                ids.join(",")
            };
            egui::CollapsingHeader::new(
                RichText::new(format!("Withdrawn proposals ({withdrawn_total})"))
                    .size(11.5_f32)
                    .color(p.muted),
            )
            .id_salt(("team-agreements-withdrawn", withdrawn_scope_id))
            .default_open(active_items.is_empty())
            .show(ui, |ui| {
                for (idx, &(w, ag)) in withdrawn_items.iter().enumerate() {
                    if idx > 0 {
                        hairline_divider(ui);
                    }
                    let title = non_empty(&ag.title)
                        .map(|t| clip(t, 64))
                        .unwrap_or_else(|| clip(&ag.reference, 40));

                    if multi_work && !w.title.trim().is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(clip(&w.title, 38))
                                    .monospace()
                                    .size(9.5_f32)
                                    .color(p.muted),
                            )
                            .truncate(),
                        );
                    }

                    ui.add(
                        egui::Label::new(RichText::new(&title).size(11.5_f32).color(p.muted))
                            .wrap(),
                    )
                    .on_hover_ui(|ui| paint_agreement_hover_ui(ui, view, w, ag, multi_work, true));

                    ui.add_space(2.0_f32);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(5.0_f32, 3.0_f32);
                        status_pill(ui, "withdrawn", p.muted, false);
                        if let Some(author) = non_empty(&ag.author) {
                            ui.label(
                                RichText::new(view.model.label(author))
                                    .size(10.5_f32)
                                    .color(p.muted),
                            )
                            .on_hover_ui(|ui| {
                                paint_agreement_hover_ui(ui, view, w, ag, multi_work, true)
                            });
                        }
                        if ag.withdrew > 0 {
                            mono_badge(ui, &format!("{} withdrew", ag.withdrew), p.muted);
                        }
                        if !ag.current_brief {
                            mono_badge(ui, "prior brief", p.muted);
                        }
                    });
                }
            });
        }

        hairline_divider(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
            if compact_action_button(ui, "Agreement book ↗", p.accent, true)
                .on_hover_text("Open Agreement book to inspect terms and positions")
                .clicked()
            {
                actions.push(Action::OpenTool(Tool::Agreements));
            }
            if active_total > shown_count {
                let rem = active_total - shown_count;
                ui.label(
                    RichText::new(format!("+{rem} more"))
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted),
                );
            }
        });
    });
}
