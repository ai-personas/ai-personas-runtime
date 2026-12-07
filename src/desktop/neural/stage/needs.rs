//! Inline Needs-you strip with smart signal-to-noise:
//! - Shows urgent operator blockers (open requests, paused controls, complete
//!   deliveries awaiting review) in a warm-tinted inline strip with direct
//!   in-place actions.
//! - When urgent items are empty and the workspace is quiet, shows a single
//!   calm 28px strip for unreviewed partial deliveries.
//! - When actively running with no urgent blockers, renders nothing (0px).
use super::{
    chip,
    model::{clip, DeliveryNode, Need, NeedKind},
    Action, Actions, Focus, View,
};
use crate::desktop::theme;
use eframe::egui::{
    self, pos2, vec2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, TextStyle, TextWrapMode, WidgetText,
};

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const TEAL_REVIEW: Color32 = Color32::from_rgb(103, 198, 185);
const MAX_VISIBLE: usize = 24;

/// Paint the strip as a bottom panel (sits above the timeline).
pub(super) fn show(ctx: &egui::Context, view: &View, focus: &mut Focus, actions: &mut Actions) {
    let scope_work = view.scope_work;
    let mut urgent_iter = view
        .model
        .urgent_needs()
        .filter(move |need| match scope_work {
            Some(w) => need.work.as_deref() == Some(w) || need.work.is_none(),
            None => true,
        });

    if let Some(first_urgent) = urgent_iter.next() {
        let mut visible: Vec<&Need> =
            Vec::with_capacity(MAX_VISIBLE.min(view.model.needs.len().max(1)));
        visible.push(first_urgent);
        let mut total_urgent = 1usize;
        for need in urgent_iter {
            total_urgent += 1;
            if visible.len() < MAX_VISIBLE {
                visible.push(need);
            }
        }

        let dark = ctx.style().visuals.dark_mode;
        let p = theme::Palette::new(dark);
        let bg = p
            .panel
            .lerp_to_gamma(p.amber, if dark { 0.065_f32 } else { 0.055_f32 });
        let bar = egui::TopBottomPanel::bottom("stage-needs")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(bg)
                    .inner_margin(egui::Margin::symmetric(14, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0_f32;
                    let amber_ink = p.ink_on(p.amber, bg);
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(6.0_f32, 6.0_f32), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 3.0_f32, amber_ink);
                    ui.label(
                        RichText::new(format!("NEEDS YOU · {total_urgent}"))
                            .monospace()
                            .size(10.5_f32)
                            .strong()
                            .color(amber_ink)
                            .extra_letter_spacing(0.7_f32),
                    );
                    let scroll_out = egui::ScrollArea::horizontal()
                        .id_salt("stage-needs-scroll")
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                ui.spacing_mut().button_padding = egui::vec2(8.0_f32, 3.0_f32);
                                for (idx, need) in visible.iter().enumerate() {
                                    if idx > 0 {
                                        separator(ui, p);
                                    }
                                    item(ui, view, need, focus, actions, p, bg, dark);
                                }
                                let overflow = total_urgent.saturating_sub(MAX_VISIBLE);
                                if overflow > 0 {
                                    separator(ui, p);
                                    let more_ink = p.ink_on(p.muted, bg);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(format!("+{overflow} more"))
                                                .size(11.0_f32)
                                                .color(more_ink),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend)
                                        .selectable(false),
                                    );
                                }
                            });
                        });
                    let overflow_right = scroll_out.content_size.x
                        > scroll_out.inner_rect.width() + 2.0_f32
                        && scroll_out.state.offset.x + scroll_out.inner_rect.width()
                            < scroll_out.content_size.x - 2.0_f32;
                    if overflow_right {
                        paint_overflow_fade(ui.painter(), scroll_out.inner_rect, bg, amber_ink);
                    }
                });
            });
        let r = bar.response.rect;
        ctx.layer_painter(bar.response.layer_id).line_segment(
            [
                Pos2::new(r.left(), r.top() + 0.5_f32),
                Pos2::new(r.right(), r.top() + 0.5_f32),
            ],
            Stroke::new(1.0_f32, p.amber.gamma_multiply(if dark { 0.35_f32 } else { 0.28_f32 })),
        );
        return;
    }

    // No urgent blockers: stay completely silent (0px) while the ensemble is active.
    let is_quiet = !view.model.pulse.runner && view.model.pulse.live == 0;
    if !is_quiet {
        return;
    }

    let partial_count = match scope_work {
        Some(sw) => view
            .model
            .deliveries
            .iter()
            .filter(|d| is_unreviewed_partial(d) && d.work == sw)
            .count(),
        None => view.model.unreviewed_partial_count(),
    };
    if partial_count == 0 {
        return;
    }

    let dark = ctx.style().visuals.dark_mode;
    let p = theme::Palette::new(dark);
    let bg = p
        .panel
        .lerp_to_gamma(p.header, if dark { 0.28_f32 } else { 0.22_f32 });
    let bar = egui::TopBottomPanel::bottom("stage-needs-quiet")
        .resizable(false)
        .exact_height(28.0_f32)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(bg)
                .inner_margin(egui::Margin::symmetric(14, 4)),
        )
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0_f32;
                let muted_ink = p.ink_on(p.muted, bg);
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(5.0_f32, 5.0_f32), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 2.5_f32, muted_ink.gamma_multiply(0.8_f32));
                let summary = if partial_count == 1 {
                    "1 partial delivery available to review".to_owned()
                } else {
                    format!("{partial_count} partial deliveries available to review")
                };
                ui.label(RichText::new(summary).size(11.5_f32).color(muted_ink));

                let link_ink = p.ink_on(p.accent, bg);
                let link = ui
                    .add(
                        egui::Button::new(
                            RichText::new("Review latest →")
                                .size(11.5_f32)
                                .strong()
                                .color(link_ink),
                        )
                        .frame(false),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if link.clicked() {
                    let latest = view.model.deliveries.iter().find(|d| {
                        is_unreviewed_partial(d) && view.scope_work.is_none_or(|sw| d.work == sw)
                    });
                    if let Some(d) = latest {
                        *focus = Focus::Delivery(d.reference.clone());
                    }
                    actions.push(Action::FilterDeliveriesReview);
                }
            });
        });
    let r = bar.response.rect;
    ctx.layer_painter(bar.response.layer_id).line_segment(
        [
            Pos2::new(r.left(), r.top() + 0.5_f32),
            Pos2::new(r.right(), r.top() + 0.5_f32),
        ],
        Stroke::new(1.0_f32, p.hairline),
    );
}

fn is_unreviewed_partial(d: &DeliveryNode) -> bool {
    !d.reviewed
        && d.accepted.is_none()
        && !matches!(d.scope.as_str(), "complete" | "claimed_complete")
}

fn paint_overflow_fade(painter: &egui::Painter, rect: Rect, bg: Color32, cue_ink: Color32) {
    let fade_w = 30.0_f32.min(rect.width() * 0.4_f32);
    if fade_w < 6.0_f32 {
        return;
    }
    let fade_rect = Rect::from_min_max(pos2(rect.right() - fade_w, rect.top()), rect.max);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(fade_rect.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(fade_rect.right_top(), bg);
    mesh.colored_vertex(fade_rect.right_bottom(), bg);
    mesh.colored_vertex(fade_rect.left_bottom(), Color32::TRANSPARENT);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
    painter.text(
        pos2(fade_rect.right() - 5.0_f32, fade_rect.center().y),
        egui::Align2::CENTER_CENTER,
        "›",
        FontId::proportional(13.0_f32),
        cue_ink.gamma_multiply(0.85_f32),
    );
}

fn separator(ui: &mut egui::Ui, p: theme::Palette) {
    let (sep, _) = ui.allocate_exact_size(egui::vec2(5.0_f32, 16.0_f32), egui::Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(sep.center().x, sep.top() + 2.0_f32),
            Pos2::new(sep.center().x, sep.bottom() - 2.0_f32),
        ],
        Stroke::new(0.75_f32, p.hairline),
    );
}

fn paused_label(view: &View, need: &Need) -> String {
    if need.reference == "global" {
        "All scheduling paused".to_owned()
    } else if need.reference == "admission" {
        "New calls paused".to_owned()
    } else if let Some(id) = need.persona.as_deref().filter(|id| !id.is_empty()) {
        format!("{} paused", view.model.label(id))
    } else if let Some(w) = need.work.as_deref().filter(|w| !w.is_empty()) {
        format!("{} paused", clip(view.model.work_title(w), 36))
    } else {
        capitalize(&clip(&need.title, 44))
    }
}

fn capitalize(text: &str) -> String {
    let mut out = text.trim().to_owned();
    if let Some(first) = out.chars().next() {
        let upper = first.to_uppercase().to_string();
        out.replace_range(..first.len_utf8(), &upper);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn item(
    ui: &mut egui::Ui,
    view: &View,
    need: &Need,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    strip_bg: Color32,
    dark: bool,
) {
    let (tone, button_label, target) = match need.kind {
        NeedKind::Request => (p.amber, "Reply", Focus::Request(need.reference.clone())),
        NeedKind::Paused => (
            CORAL,
            "Resume",
            if let Some(id) = need.persona.as_deref().filter(|id| !id.is_empty()) {
                Focus::Persona(id.to_owned())
            } else if let Some(w) = need.work.as_deref().filter(|w| !w.is_empty()) {
                Focus::Work(w.to_owned())
            } else {
                Focus::None
            },
        ),
        NeedKind::RejectionLoop { seq, .. } => (
            CORAL,
            if seq.is_some() { "Inspect" } else { "Focus" },
            need.persona
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| Focus::Persona(id.to_owned()))
                .unwrap_or(Focus::None),
        ),
        NeedKind::Review => (TEAL_REVIEW, "Review", Focus::Delivery(need.reference.clone())),
    };

    let who = need
        .persona
        .as_deref()
        .filter(|id| view.model.persona(id).is_some())
        .map(|id| view.model.label(id));
    let text = match need.kind {
        NeedKind::Paused => paused_label(view, need),
        NeedKind::RejectionLoop { count, .. } => match who {
            Some(who) => format!("{who} · {count} rejected"),
            None => clip(&need.title, 48),
        },
        NeedKind::Request => match who {
            Some(who) => format!("{who} asks · {}", clip(&need.title, 44)),
            None => clip(&need.title, 48),
        },
        NeedKind::Review => match who {
            Some(who) => format!("{who} delivered · {}", clip(&need.title, 40)),
            None => clip(&need.title, 48),
        },
    };
    let hover = if !need.detail.is_empty() {
        need.detail.as_str()
    } else if matches!(need.kind, NeedKind::Paused | NeedKind::RejectionLoop { .. }) {
        text.as_str()
    } else {
        need.title.as_str()
    };

    let selected = target != Focus::None && *focus == target;

    // RejectionLoop: compound coral pill (`[dot] Persona · N rejected | Inspect →`) with 1-click inspect.
    if let NeedKind::RejectionLoop { seq, .. } = need.kind {
        let cta = if seq.is_some() {
            "Inspect →"
        } else {
            "Focus →"
        };
        if paint_compound_need_pill(ui, &text, cta, tone, selected, hover, p, strip_bg, dark) {
            if target != Focus::None {
                *focus = target;
            }
            if let Some(rej_seq) = seq {
                actions.push(Action::OpenRejection(rej_seq));
            }
        }
        return;
    }

    // Combine Request & Review into ONE sleek compound clickable pill (`[dot] Name asks · … | Reply →`).
    if matches!(need.kind, NeedKind::Request | NeedKind::Review) {
        let cta = if need.kind == NeedKind::Request {
            "Reply →"
        } else {
            "Review →"
        };
        if paint_compound_need_pill(ui, &text, cta, tone, selected, hover, p, strip_bg, dark)
            && target != Focus::None
        {
            *focus = target;
        }
        return;
    }

    // NeedKind::Paused keeps the focus chip + separate Resume action button (since Resume mutates scheduling).
    if chip(ui, &text, tone, selected).on_hover_text(hover).clicked() && target != Focus::None {
        *focus = target;
    }

    let btn_fill = strip_bg.lerp_to_gamma(tone, if dark { 0.22_f32 } else { 0.14_f32 });
    let btn_ink = p.ink_on(tone, btn_fill);
    let btn = egui::Button::new(
        RichText::new(button_label)
            .size(11.5_f32)
            .strong()
            .color(btn_ink),
    )
    .fill(btn_fill)
    .stroke(Stroke::new(0.85_f32, btn_ink.gamma_multiply(0.5_f32)))
    .corner_radius(CornerRadius::same(7))
    .wrap_mode(egui::TextWrapMode::Extend);

    if ui
        .add_enabled(!view.busy, btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::Enable(need.reference.clone()));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_compound_need_pill(
    ui: &mut egui::Ui,
    summary: &str,
    cta: &str,
    tone: Color32,
    selected: bool,
    hover: &str,
    p: theme::Palette,
    strip_bg: Color32,
    dark: bool,
) -> bool {
    let base_fill = if selected {
        p.selection
    } else {
        strip_bg.lerp_to_gamma(tone, if dark { 0.14_f32 } else { 0.09_f32 })
    };
    let summary_galley = WidgetText::from(RichText::new(summary).size(11.5_f32))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let cta_galley = WidgetText::from(RichText::new(cta).size(11.0_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);

    let left_pad = 8.0_f32;
    let dot_zone = 11.0_f32;
    let div_pad = 7.0_f32;
    let right_pad = 9.0_f32;
    let pill_w =
        left_pad + dot_zone + summary_galley.size().x + div_pad * 2.0_f32 + 1.0_f32 + cta_galley.size().x + right_pad;
    let pill_h = summary_galley
        .size()
        .y
        .max(cta_galley.size().y)
        .max(14.0_f32)
        + 7.0_f32;

    let (rect, resp) = ui.allocate_exact_size(vec2(pill_w.ceil(), pill_h.ceil()), Sense::click());
    let hovered = resp.hovered() || resp.has_focus();
    let fill = if selected {
        p.selection
    } else if hovered {
        strip_bg.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.16_f32 })
    } else {
        base_fill
    };
    let ink = p.ink_on(tone, fill);
    let summary_col = if selected { p.text } else { ink };
    let border_col = if selected {
        ink.gamma_multiply(0.92_f32)
    } else if hovered {
        ink.gamma_multiply(0.75_f32)
    } else {
        ink.gamma_multiply(0.45_f32)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(if selected { 1.4_f32 } else { 0.85_f32 }, border_col),
        StrokeKind::Inside,
    );

    let cy = rect.center().y;
    let mut x = rect.left() + left_pad;
    painter.circle_filled(pos2(x + 2.8_f32, cy), 2.8_f32, ink);
    x += dot_zone;

    let s_sz = summary_galley.size();
    painter.galley(pos2(x, cy - s_sz.y * 0.5_f32), summary_galley, summary_col);
    x += s_sz.x + div_pad;

    painter.line_segment(
        [pos2(x, rect.top() + 4.5_f32), pos2(x, rect.bottom() - 4.5_f32)],
        Stroke::new(0.8_f32, ink.gamma_multiply(0.35_f32)),
    );
    x += 1.0_f32 + div_pad;

    let c_sz = cta_galley.size();
    painter.galley(pos2(x, cy - c_sz.y * 0.5_f32), cta_galley, ink);

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover)
        .clicked()
}
