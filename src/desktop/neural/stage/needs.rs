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
use eframe::egui::{self, Color32, CornerRadius, Pos2, RichText, Stroke};

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const TEAL_REVIEW: Color32 = Color32::from_rgb(103, 198, 185);
const MAX_VISIBLE: usize = 24;

/// Paint the strip as a bottom panel (sits above the timeline).
pub(super) fn show(ctx: &egui::Context, view: &View, focus: &mut Focus, actions: &mut Actions) {
    let urgent: Vec<&Need> = view
        .model
        .urgent_needs()
        .filter(|need| match view.scope_work {
            Some(w) => need.work.as_deref() == Some(w) || need.work.is_none(),
            None => true,
        })
        .collect();

    let dark = ctx.style().visuals.dark_mode;
    let p = theme::Palette::new(dark);

    if !urgent.is_empty() {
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
                        RichText::new(format!("NEEDS YOU · {}", urgent.len()))
                            .monospace()
                            .size(10.5_f32)
                            .strong()
                            .color(amber_ink)
                            .extra_letter_spacing(0.7_f32),
                    );
                    egui::ScrollArea::horizontal()
                        .id_salt("stage-needs-scroll")
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0_f32;
                                ui.spacing_mut().button_padding = egui::vec2(8.0_f32, 3.0_f32);
                                for (idx, need) in urgent.iter().take(MAX_VISIBLE).enumerate() {
                                    if idx > 0 {
                                        separator(ui, p);
                                    }
                                    item(ui, view, need, focus, actions, p, bg, dark);
                                }
                                let overflow = urgent.len().saturating_sub(MAX_VISIBLE);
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
    let partial_count = match view.scope_work {
        Some(sw) => view
            .model
            .deliveries
            .iter()
            .filter(|d| is_unreviewed_partial(d) && d.work == sw)
            .count(),
        None => view.model.unreviewed_partial_count(),
    };
    let is_quiet = !view.model.pulse.runner && view.model.pulse.live == 0;
    if !is_quiet || partial_count == 0 {
        return;
    }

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
        NeedKind::Review => (TEAL_REVIEW, "Review", Focus::Delivery(need.reference.clone())),
    };

    let who = need
        .persona
        .as_deref()
        .filter(|id| view.model.persona(id).is_some())
        .map(|id| view.model.label(id));
    let text = match need.kind {
        NeedKind::Paused => paused_label(view, need),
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
    } else if need.kind == NeedKind::Paused {
        text.as_str()
    } else {
        need.title.as_str()
    };

    let selected = target != Focus::None && *focus == target;
    if chip(ui, &text, tone, selected).on_hover_text(hover).clicked() && target != Focus::None {
        *focus = target.clone();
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

    let enabled = !view.busy || need.kind != NeedKind::Paused;
    if ui
        .add_enabled(enabled, btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        match need.kind {
            NeedKind::Request | NeedKind::Review => {
                *focus = target;
            }
            NeedKind::Paused => {
                actions.push(Action::Enable(need.reference.clone()));
            }
        }
    }
}
