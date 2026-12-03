//! Right Focus drawer: everyday collaboration without leaving the Stage.
//! Inspects whatever is focused — holistic workspace pulse, live persona mind
//! & direct message channel, work & outcomes hub, outcome detail, delivery
//! review & direct artifact launcher, full event reader, or inline human
//! request responder — while deep tools stay one quiet click away.
use super::{
    chip, clock,
    model::{
        clip, DeliveryNode, Entry, EntryKind, NeedKind, Node, NowState, PersonaNow, StageModel,
        WorkNode,
    },
    state_color, Action, Actions, Focus, Tool, View,
};
use super::super::widgets::{
    dual_border, dual_wash, paint_dashed_circle, palette_is_dark, radar_zero_dashes,
    RADAR_ZERO_RATIO,
};
use crate::desktop::theme;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Pos2, RichText, Sense, Stroke, Ui};
use std::collections::BTreeSet;

const CORAL: Color32 = Color32::from_rgb(237, 133, 130);
const TEAL: Color32 = Color32::from_rgb(103, 198, 185);
const WORK_LIST_PAGE_SIZE: usize = 12;
const WORK_DELIVERY_SEARCH_CAP: usize = 40;

struct TimelineCache {
    generation: u64,
    focus: Focus,
    limit: usize,
    indices: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct State {
    msg_draft: String,
    msg_target: String,
    msg_work: String,
    return_open: bool,
    return_note: String,
    return_delivery: String,
    request_reply: String,
    request_ref: String,
    delivery_search: String,
    delivery_search_work: String,
    show_all_outcomes_work: String,
    show_all_deliveries_work: String,
    timeline_cache: Option<TimelineCache>,
}

impl State {
    fn cached_timeline(
        &mut self,
        generation: u64,
        key_focus: &Focus,
        limit: usize,
        compute: impl FnOnce() -> Vec<usize>,
    ) -> &[usize] {
        let hit = self.timeline_cache.as_ref().is_some_and(|c| {
            c.generation == generation && c.focus == *key_focus && c.limit == limit
        });
        if !hit {
            self.timeline_cache = Some(TimelineCache {
                generation,
                focus: key_focus.clone(),
                limit,
                indices: compute(),
            });
        }
        self.timeline_cache
            .as_ref()
            .map_or(&[], |c| c.indices.as_slice())
    }
}

/// Paint the drawer contents (the caller owns the side panel).
pub(super) fn show(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    egui::ScrollArea::vertical()
        .id_salt("stage-drawer")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 0,
                    right: 10,
                    top: 0,
                    bottom: 8,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(0.0_f32));
                    match focus.clone() {
                        Focus::None => overview(ui, view, state, focus, actions),
                        Focus::Persona(id) => persona(ui, view, state, &id, focus, actions),
                        Focus::Work(id) => work(ui, view, state, &id, focus, actions),
                        Focus::Outcome(r) => outcome(ui, view, state, &r, focus),
                        Focus::Delivery(r) => delivery(ui, view, state, &r, focus, actions),
                        Focus::Event(seq) => event(ui, view, seq, focus, actions),
                        Focus::Request(r) => request(ui, view, state, &r, focus, actions),
                    }
                    ui.add_space(4.0_f32);
                });
        });
}

fn non_empty(s: &str) -> Option<&str> {
    let t = s.trim();
    (!t.is_empty()).then_some(t)
}

fn count_label(n: usize, singular: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { singular } else { plural })
}

// ---------------------------------------------------------------------------
// Editorial framing primitives (WCAG AA compliant in Graphite Dark & Paper Light)
// ---------------------------------------------------------------------------

fn heading(
    ui: &mut Ui,
    eyebrow: &str,
    eyebrow_tone: Option<Color32>,
    breadcrumb: Option<&str>,
    title: &str,
    focus: &mut Focus,
    show_clear: bool,
) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    ui.horizontal(|ui| {
        let eye_col = eyebrow_tone.map_or(p.muted, |c| p.ink(c));
        ui.label(
            RichText::new(eyebrow.to_uppercase())
                .monospace()
                .size(10.0_f32)
                .color(eye_col)
                .extra_letter_spacing(1.2_f32),
        );
        if let Some(crumb) = breadcrumb.filter(|s| !s.trim().is_empty()) {
            let fill = p.header;
            let ink = p.ink_on(p.muted, fill);
            pill_label(ui, &clip(crumb, 24), fill, p.border, ink, None);
        }
        if show_clear {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let btn = egui::Button::new(RichText::new("×").size(13.5_f32).color(p.muted))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(0.8_f32, if dark { p.hairline } else { p.border }))
                    .corner_radius(5)
                    .min_size(vec2(22.0_f32, 20.0_f32));
                if ui
                    .add(btn)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Clear focus (Esc)")
                    .clicked()
                {
                    *focus = Focus::None;
                }
            });
        }
    });
    if !title.is_empty() {
        ui.add_space(2.0_f32);
        ui.add(egui::Label::new(RichText::new(title).size(18.5_f32).strong().color(p.text)).wrap());
    }
    ui.add_space(6.0_f32);
}

fn section(ui: &mut Ui, label: &str) {
    section_with_meta(ui, label, None);
}

fn section_with_meta(ui: &mut Ui, label: &str, meta: Option<&str>) {
    let p = theme::palette(ui);
    ui.add_space(12.0_f32);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label.to_uppercase())
                .monospace()
                .size(10.0_f32)
                .color(p.muted)
                .extra_letter_spacing(1.2_f32),
        );
        if let Some(m) = meta.filter(|s| !s.is_empty()) {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(m).monospace().size(10.0_f32).color(p.muted));
            });
        }
    });
    ui.add_space(4.0_f32);
}

fn editorial_card(ui: &mut Ui, tone: Option<Color32>, body: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = match tone {
        Some(c) => p.canvas.lerp_to_gamma(c, if dark { 0.06_f32 } else { 0.04_f32 }),
        None => p.canvas,
    };
    let stroke = match tone {
        Some(c) => Stroke::new(1.0_f32, dual_border(p, dark, c)),
        None => Stroke::new(1.0_f32, p.border),
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

fn clickable_card(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    tone: Option<Color32>,
    selected: bool,
    body: impl FnOnce(&mut Ui),
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let base_fill = if selected {
        p.selection
    } else {
        match tone {
            Some(c) => p.canvas.lerp_to_gamma(c, if dark { 0.04_f32 } else { 0.025_f32 }),
            None => p.canvas,
        }
    };
    let base_stroke = if selected {
        Stroke::new(1.25_f32, tone.map_or(p.accent, |c| p.ink(c)))
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    let inner = egui::Frame::new()
        .fill(base_fill)
        .stroke(base_stroke)
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
    let rect = inner.response.rect;
    let id = ui.make_persistent_id(id_salt);
    let resp = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if !selected && (resp.hovered() || resp.has_focus()) {
        let hover_tint = tone.unwrap_or(p.accent);
        ui.painter().rect_filled(
            rect,
            8,
            hover_tint.gamma_multiply(if dark { 0.08_f32 } else { 0.05_f32 }),
        );
        let hover_border = tone
            .map(|c| dual_border(p, dark, c))
            .unwrap_or_else(|| p.border.lerp_to_gamma(p.muted, 0.55_f32));
        ui.painter().rect_stroke(
            rect,
            8,
            Stroke::new(1.0_f32, hover_border),
            egui::StrokeKind::Inside,
        );
    }
    resp
}

fn status_pill(ui: &mut Ui, text: &str, tone: Color32, with_dot: bool) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = dual_wash(p, dark, tone);
    let border = dual_border(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    pill_label(ui, text, fill, border, ink, with_dot.then_some(ink));
}

fn pill_label(
    ui: &mut Ui,
    text: &str,
    fill: Color32,
    border: Color32,
    ink: Color32,
    dot: Option<Color32>,
) {
    let rich = RichText::new(text).size(11.0_f32).strong().color(ink);
    let pad_l = if dot.is_some() { 14.0_f32 } else { 7.0_f32 };
    let pad_r = 7.0_f32;
    let pad_y = 2.0_f32;
    let max_text_w = (ui.max_rect().width() - pad_l - pad_r).max(36.0_f32);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_text_w,
        egui::FontSelection::Default,
    );
    let size = vec2(
        (galley.size().x + pad_l + pad_r).ceil(),
        (galley.size().y + pad_y * 2.0_f32).ceil(),
    );
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect(
        rect,
        6,
        fill,
        Stroke::new(0.8_f32, border),
        egui::StrokeKind::Inside,
    );
    if let Some(dc) = dot {
        let c = pos2(rect.left() + 7.5_f32, rect.center().y);
        painter.circle_filled(c, 3.6_f32, dc.gamma_multiply(0.22_f32));
        painter.circle_filled(c, 2.2_f32, dc);
    }
    painter.galley(
        pos2(rect.left() + pad_l, rect.center().y - galley.size().y * 0.5_f32),
        galley,
        ink,
    );
}

fn mono_badge(ui: &mut Ui, text: &str, tone: Color32) {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = dual_wash(p, dark, tone);
    let border = dual_border(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let rich = RichText::new(text).monospace().size(10.0_f32).strong().color(ink);
    let max_w = (ui.max_rect().width() - 12.0_f32).max(32.0_f32);
    let galley = egui::WidgetText::from(rich).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_w,
        egui::FontSelection::Default,
    );
    let size = vec2((galley.size().x + 10.0_f32).ceil(), (galley.size().y + 4.0_f32).ceil());
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        4,
        fill,
        Stroke::new(0.75_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        pos2(rect.left() + 5.0_f32, rect.center().y - galley.size().y * 0.5_f32),
        galley,
        ink,
    );
}

fn secondary_link(ui: &mut Ui, label: &str) -> egui::Response {
    let p = theme::palette(ui);
    let btn = egui::Button::new(RichText::new(label).size(11.5_f32).color(p.muted))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE)
        .corner_radius(5);
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn subtle_expand_button(ui: &mut Ui, label: &str) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let btn = egui::Button::new(RichText::new(label).size(11.5_f32).color(p.muted))
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(0.85_f32, if dark { p.hairline } else { p.border }))
        .corner_radius(6)
        .min_size(vec2(ui.available_width(), 24.0_f32));
    ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn compact_action_button(
    ui: &mut Ui,
    label: &str,
    tone: Color32,
    enabled: bool,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let fill = dual_wash(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let btn = egui::Button::new(RichText::new(label).size(11.5_f32).strong().color(ink))
        .fill(fill)
        .stroke(Stroke::new(0.85_f32, dual_border(p, dark, tone)))
        .corner_radius(6)
        .wrap_mode(egui::TextWrapMode::Extend);
    let resp = ui.add_enabled(enabled, btn);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

fn hairline_divider(ui: &mut Ui) {
    let p = theme::palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0_f32), Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [pos2(rect.left(), y), pos2(rect.right(), y)],
        Stroke::new(0.75_f32, p.hairline),
    );
}

fn work_chip(ui: &mut Ui, model: &StageModel, id: &str, focus: &mut Focus) {
    let p = theme::palette(ui);
    if chip(ui, model.work_title(id), p.accent, false)
        .on_hover_text(model.work(id).map_or(id, |w| w.title.as_str()))
        .clicked()
    {
        *focus = Focus::Work(id.to_owned());
    }
}

fn persona_chip(ui: &mut Ui, view: &View, id: &str, focus: &mut Focus) {
    if chip(ui, view.model.label(id), view.color(id), false).clicked() {
        *focus = Focus::Persona(id.to_owned());
    }
}

fn humanize_token(raw: &str) -> String {
    let clean = raw.trim().replace('_', " ");
    let mut chars = clean.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
    }
}

fn outcome_state_color(state: &str, p: theme::Palette) -> Color32 {
    match state {
        "complete" | "completed" | "claimed_complete" | "done" | "met" | "verified"
        | "accepted" => theme::GREEN,
        "in_progress" | "active" | "working" | "partial" => TEAL,
        "blocked" | "failed" | "abandoned" | "cancelled" => CORAL,
        "waiting" | "pending" | "open" | "needs_review" => p.amber,
        _ => p.muted,
    }
}

fn ownership_state_color(state: &str, p: theme::Palette) -> Color32 {
    match state {
        "owned" | "accepted" | "claimed" | "claimed_complete" | "committed" => theme::GREEN,
        "waiting_owner" | "pending" | "invited" | "proposed" => p.amber,
        "unowned" | "unclaimed" | "declined" | "disputed" => CORAL,
        _ => p.muted,
    }
}

fn delivery_verdict(d: &DeliveryNode, p: theme::Palette) -> (&'static str, Color32) {
    match d.accepted {
        Some(true) => ("Accepted", theme::GREEN),
        Some(false) => ("Returned", CORAL),
        None if d.reviewed => ("Reviewed", p.muted),
        None => ("Awaiting review", p.amber),
    }
}

// ---------------------------------------------------------------------------
// Shared cards: delivery, outcome, timeline, inline team composer
// ---------------------------------------------------------------------------

fn delivery_card(ui: &mut Ui, view: &View, reference: &str, focus: &mut Focus) {
    let model = view.model;
    let Some(d) = model.delivery(reference) else {
        return;
    };
    let p = theme::palette(ui);
    let (verdict_label, verdict_tone) = delivery_verdict(d, p);
    let selected = *focus == Focus::Delivery(reference.to_owned());
    let card_tone = if d.checks_failed > 0 && d.accepted != Some(true) {
        Some(CORAL)
    } else if d.accepted == Some(true) {
        Some(theme::GREEN)
    } else {
        None
    };

    let resp = clickable_card(ui, ("drawer-delivery", reference), card_tone, selected, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(&d.title)
                    .size(12.5_f32)
                    .strong()
                    .color(p.text),
            )
            .wrap(),
        );
        ui.add_space(4.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0_f32, 3.0_f32);
            status_pill(ui, verdict_label, verdict_tone, false);
            if d.checks > 0 {
                if d.checks_failed > 0 {
                    status_pill(ui, &format!("! {} failed", d.checks_failed), CORAL, false);
                } else if d.checks_passed > 0 {
                    status_pill(ui, &format!("✓ {} passed", d.checks_passed), theme::GREEN, false);
                } else {
                    status_pill(ui, &count_label(d.checks, "check", "checks"), p.muted, false);
                }
            }
            if !d.artifacts.is_empty() {
                ui.label(
                    RichText::new(count_label(d.artifacts.len(), "file", "files"))
                        .monospace()
                        .size(10.5_f32)
                        .color(p.muted),
                );
            }
            if !d.owner.is_empty() {
                ui.label(
                    RichText::new(model.label(&d.owner))
                        .size(11.0_f32)
                        .color(p.ink_on(
                            view.color(&d.owner),
                            if selected { p.selection } else { p.canvas },
                        )),
                );
            }
        });
    });
    if resp.on_hover_text(&d.title).clicked() {
        *focus = Focus::Delivery(reference.to_owned());
    }
    ui.add_space(4.0_f32);
}

fn outcome_row(
    ui: &mut Ui,
    view: &View,
    reference: &str,
    focus: &mut Focus,
    show_owner: bool,
    show_desc: bool,
) {
    let model = view.model;
    let Some(o) = model.outcome(reference) else {
        return;
    };
    let p = theme::palette(ui);
    let tone = outcome_state_color(&o.state, p);
    let selected = *focus == Focus::Outcome(reference.to_owned());
    let title = non_empty(&o.short_title)
        .map(str::to_owned)
        .unwrap_or_else(|| clip(&o.description, 64));
    let owner = non_empty(&o.owner);

    let resp = clickable_card(ui, ("drawer-outcome", reference), Some(tone), selected, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
            let state_label = humanize_token(&o.state);
            if !state_label.is_empty() {
                status_pill(ui, &state_label, tone, false);
            }
            if show_owner {
                if let Some(ow) = owner {
                    let ow_col = view.color(ow);
                    status_pill(ui, model.label(ow), ow_col, false);
                }
            }
            if let Some(own_state) = non_empty(&o.ownership_state) {
                if own_state != "owned" && own_state != "accepted" {
                    let ost = ownership_state_color(own_state, p);
                    mono_badge(ui, &humanize_token(own_state), ost);
                }
            }
        });
        ui.add_space(3.0_f32);
        ui.add(
            egui::Label::new(RichText::new(&title).size(12.5_f32).strong().color(p.text)).wrap(),
        );
        if show_desc && !o.description.trim().is_empty() && o.description.trim() != title.trim() {
            ui.add_space(2.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(clip(&o.description, 120))
                        .size(11.5_f32)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
    });
    if resp.clicked() {
        *focus = Focus::Outcome(reference.to_owned());
    }
    ui.add_space(4.0_f32);
}

fn timeline_entry_index(model: &StageModel, entry: &Entry) -> Option<usize> {
    model
        .timeline
        .binary_search_by_key(&entry.seq, |row| row.seq)
        .ok()
}

fn timeline_list(ui: &mut Ui, view: &View, indices: &[usize], focus: &mut Focus) {
    let p = theme::palette(ui);
    let timeline = &view.model.timeline;
    if indices.is_empty() || !indices.iter().any(|&i| i < timeline.len()) {
        ui.label(RichText::new("Nothing recorded yet.").size(12.0_f32).color(p.muted));
        return;
    }
    editorial_card(ui, None, |ui| {
        let mut shown = 0usize;
        for &idx in indices {
            let Some(entry) = timeline.get(idx) else {
                continue;
            };
            if shown > 0 {
                hairline_divider(ui);
            }
            entry_row(ui, view, entry, focus, p);
            shown += 1;
        }
    });
}

fn timeline_for_node(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    node: &Node,
    focus: &mut Focus,
    limit: usize,
) {
    let model = view.model;
    let key_focus = match node {
        Node::Persona(id) => Focus::Persona(id.clone()),
        Node::Work(id) => Focus::Work(id.clone()),
        Node::Delivery(r) => Focus::Delivery(r.clone()),
        Node::Outcome(r) => Focus::Outcome(r.clone()),
        Node::User => Focus::None,
    };
    let indices = state.cached_timeline(model.generation, &key_focus, limit, || {
        model
            .timeline_for(node)
            .filter(|e| !e.is_quiet())
            .take(limit)
            .filter_map(|e| timeline_entry_index(model, e))
            .collect()
    });
    timeline_list(ui, view, indices, focus);
}

fn entry_row(ui: &mut Ui, view: &View, entry: &Entry, focus: &mut Focus, p: theme::Palette) {
    let selected = *focus == Focus::Event(entry.seq);
    let inner = ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
            if entry.created > 0 {
                ui.label(
                    RichText::new(clock(entry.created))
                        .monospace()
                        .size(10.5_f32)
                        .color(p.muted),
                );
            }
            let actor_col = p.ink(view.color(&entry.actor));
            ui.label(
                RichText::new(view.model.label(&entry.actor))
                    .size(11.5_f32)
                    .strong()
                    .color(actor_col),
            );
            if !entry.target.is_empty() && entry.target != entry.actor {
                ui.label(RichText::new("→").size(11.0_f32).color(p.muted));
                let target_col = if view.model.persona(&entry.target).is_some() {
                    p.ink(view.color(&entry.target))
                } else {
                    p.muted
                };
                ui.label(
                    RichText::new(view.model.label(&entry.target))
                        .size(11.5_f32)
                        .color(target_col),
                );
            }
        });
        ui.add(
            egui::Label::new(
                RichText::new(&entry.summary)
                    .size(12.0_f32)
                    .color(if selected { p.text } else { p.muted }),
            )
            .wrap(),
        );
    });
    let rect = inner.response.rect.expand2(vec2(3.0_f32, 2.0_f32));
    let resp = ui
        .interact(rect, ui.make_persistent_id(("drawer-entry", entry.seq)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if selected || resp.hovered() {
        ui.painter().rect_stroke(
            rect,
            5,
            Stroke::new(0.85_f32, if selected { p.accent } else { p.border }),
            egui::StrokeKind::Inside,
        );
    }
    if resp.clicked() {
        *focus = Focus::Event(entry.seq);
    }
}

/// Shared inline team / room composer with recipient pills and Cmd/Ctrl+Enter send.
fn room_composer(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    context_key: &str,
    work_node: &WorkNode,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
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

    editorial_card(ui, None, |ui| {
        // Recipient pills: Everyone + work members
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
            ui.label(RichText::new("To").size(11.0_f32).color(p.muted));
            let all_selected = state.msg_target == "*";
            if chip(ui, "Everyone", p.accent, all_selected).clicked() {
                state.msg_target = "*".to_owned();
            }
            for m in &work_node.members {
                let sel = state.msg_target == *m;
                if chip(ui, view.model.label(m), view.color(m), sel).clicked() {
                    state.msg_target = m.clone();
                }
            }
        });
        ui.add_space(6.0_f32);

        let edit_id = ui.make_persistent_id(("drawer-room-composer", context_key));
        let has_focus = ui.memory(|m| m.has_focus(edit_id));
        let send_shortcut =
            egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
        let shortcut_pressed =
            has_focus && ui.input_mut(|i| i.consume_shortcut(&send_shortcut));

        let hint = if state.msg_target == "*" {
            let clipped = clip(&work_node.title, 34);
            if clipped.ends_with('…') || clipped.ends_with("...") {
                format!("Message everyone on {clipped}")
            } else {
                format!("Message everyone on {clipped}…")
            }
        } else {
            format!("Message {}…", view.model.label(&state.msg_target))
        };

        ui.add(
            egui::TextEdit::multiline(&mut state.msg_draft)
                .id(edit_id)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(8, 6))
                .hint_text(hint),
        );
        ui.add_space(6.0_f32);

        let can_send = !view.busy && !state.msg_draft.trim().is_empty();
        let mut trigger_send = shortcut_pressed && can_send;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} to send", ui.ctx().format_shortcut(&send_shortcut)))
                    .monospace()
                    .size(10.0_f32)
                    .color(p.muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(can_send, theme::primary("Send")).clicked() {
                    trigger_send = true;
                }
            });
        });

        if trigger_send {
            let text = state.msg_draft.trim().to_owned();
            let target = state.msg_target.clone();
            actions.push(Action::SendMessage {
                work: work_node.id.clone(),
                persona: target,
                text,
            });
            state.msg_draft.clear();
        }
    });
}

// ---------------------------------------------------------------------------
// 1. Focus::None — Holistic Ensemble Overview
// ---------------------------------------------------------------------------

fn overview(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let p = theme::palette(ui);
    let scoped_works: Vec<&WorkNode> = match view.scope_work {
        Some(wid) => model.works.iter().filter(|w| w.id == wid).collect(),
        None => model.works.iter().collect(),
    };
    let open_works: Vec<&WorkNode> = scoped_works
        .iter()
        .copied()
        .filter(|w| w.is_open())
        .collect();
    let scoped_deliveries: Vec<&DeliveryNode> = match view.scope_work {
        Some(wid) => model.deliveries.iter().filter(|d| d.work == wid).collect(),
        None => model.deliveries.iter().collect(),
    };
    let scoped_outcomes_count = match view.scope_work {
        Some(wid) => model.outcomes.iter().filter(|o| o.work == wid).count(),
        None => model.outcomes.len(),
    };
    let scoped_personas: Vec<&PersonaNow> = match view.scope_work {
        Some(wid) => {
            let member_ids: BTreeSet<&str> = model
                .work(wid)
                .map(|w| w.members.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let delivery_owners: BTreeSet<&str> = scoped_deliveries
                .iter()
                .map(|d| d.owner.as_str())
                .collect();
            model
                .personas
                .iter()
                .filter(|person| {
                    person.work.as_deref() == Some(wid)
                        || person.works.iter().any(|w| w == wid)
                        || member_ids.contains(person.id.as_str())
                        || delivery_owners.contains(person.id.as_str())
                })
                .collect()
        }
        None => model.personas.iter().collect(),
    };
    let scoped_live = scoped_personas.iter().filter(|person| person.live).count();
    let scoped_paused = scoped_personas
        .iter()
        .filter(|person| person.state == NowState::Paused)
        .count();
    let scoped_waiting_or_stopped = scoped_personas
        .iter()
        .filter(|person| matches!(person.state, NowState::Waiting | NowState::Stopped))
        .count();

    let scope_crumb = view
        .scope_work
        .and_then(|wid| model.work(wid))
        .map(|w| w.title.as_str());
    heading(
        ui,
        "Ensemble pulse",
        (scoped_live > 0).then_some(TEAL),
        scope_crumb,
        "Living workspace",
        focus,
        false,
    );

    // Compact stat strip
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
        let stats = format!(
            "{} · {} · {} · {}",
            count_label(scoped_personas.len(), "persona", "personas"),
            count_label(open_works.len(), "open work", "open works"),
            count_label(scoped_outcomes_count, "outcome", "outcomes"),
            count_label(scoped_deliveries.len(), "delivery", "deliveries"),
        );
        ui.label(RichText::new(stats).size(11.5_f32).color(p.muted));
        if scoped_live > 0 {
            status_pill(ui, &format!("{scoped_live} live"), TEAL, true);
        }
    });

    // Happening Right Now
    let active_people: Vec<&PersonaNow> = scoped_personas
        .iter()
        .copied()
        .filter(|person| {
            matches!(
                person.state,
                NowState::Thinking | NowState::Acting | NowState::Ready
            )
        })
        .collect();

    let now_meta = if scoped_personas.is_empty() {
        "none".to_owned()
    } else if !active_people.is_empty() {
        format!("{} active", active_people.len())
    } else if scoped_paused > 0 {
        format!("{scoped_paused} paused")
    } else if scoped_personas
        .iter()
        .all(|person| person.state == NowState::Stopped)
    {
        "all stopped".to_owned()
    } else if scoped_personas
        .iter()
        .all(|person| person.state == NowState::Idle)
    {
        "all idle".to_owned()
    } else if scoped_personas
        .iter()
        .any(|person| person.state == NowState::Waiting)
    {
        "all waiting".to_owned()
    } else {
        "quiet".to_owned()
    };
    section_with_meta(ui, "Happening right now", Some(&now_meta));

    if !active_people.is_empty() {
        for person in &active_people {
            let tone = state_color(person.state, p);
            let resp = clickable_card(
                ui,
                ("overview-active", &person.id),
                Some(tone),
                false,
                |ui| {
                    ui.horizontal(|ui| {
                        let (sigil_rect, _) =
                            ui.allocate_exact_size(vec2(24.0_f32, 24.0_f32), Sense::hover());
                        view.paint_sigil(ui, sigil_rect, &person.id);
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                                ui.label(
                                    RichText::new(&person.label)
                                        .size(13.0_f32)
                                        .strong()
                                        .color(p.ink(view.color(&person.id))),
                                );
                                status_pill(
                                    ui,
                                    person.state.label(),
                                    tone,
                                    person.state.is_live(),
                                );
                                if let Some(tool) = person.tool.as_deref().and_then(non_empty) {
                                    mono_badge(ui, tool, TEAL);
                                }
                            });
                            if !person.doing.trim().is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&person.doing)
                                            .size(12.0_f32)
                                            .color(p.text),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    });
                },
            );
            if resp.clicked() {
                *focus = Focus::Persona(person.id.clone());
            }
            ui.add_space(4.0_f32);
        }
    } else if scoped_personas.is_empty() {
        editorial_card(ui, None, |ui| {
            let msg = if view.scope_work.is_some() {
                "No personas on this work yet."
            } else {
                "No personas in this workspace yet."
            };
            ui.label(RichText::new(msg).size(12.0_f32).color(p.muted));
        });
    } else {
        editorial_card(ui, None, |ui| {
            let mut shown = 0usize;
            for person in scoped_personas.iter().copied().take(6) {
                if shown > 0 {
                    hairline_divider(ui);
                }
                let tone = state_color(person.state, p);
                let reason = person
                    .waiting_on
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| (!person.doing.trim().is_empty()).then_some(person.doing.as_str()))
                    .unwrap_or("Idle");
                let inner = ui.horizontal(|ui| {
                    let (sigil_rect, _) =
                        ui.allocate_exact_size(vec2(22.0_f32, 22.0_f32), Sense::hover());
                    view.paint_sigil(ui, sigil_rect, &person.id);
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                            ui.label(
                                RichText::new(&person.label)
                                    .size(12.5_f32)
                                    .strong()
                                    .color(p.ink(view.color(&person.id))),
                            );
                            status_pill(ui, person.state.label(), tone, false);
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(clip(reason, 110))
                                    .size(11.5_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                });
                let rect = inner.response.rect.expand2(vec2(3.0_f32, 2.0_f32));
                let resp = ui
                    .interact(
                        rect,
                        ui.make_persistent_id(("overview-waiting", &person.id)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().rect_stroke(
                        rect,
                        5,
                        Stroke::new(0.85_f32, p.border),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() {
                    *focus = Focus::Persona(person.id.clone());
                }
                shown += 1;
            }
            if scoped_waiting_or_stopped > 0 {
                ui.add_space(6.0_f32);
                if compact_action_button(ui, "Wake waiting team", TEAL, !view.busy).clicked() {
                    actions.push(Action::ResumeAll);
                }
            }
        });
    }

    // Latest Team Dialogue (3 newest EntryKind::Dialogue in scope)
    let dialogue: Vec<&Entry> = model
        .timeline
        .iter()
        .rev()
        .filter(|e| {
            e.kind_group == EntryKind::Dialogue
                && !e.is_quiet()
                && view.scope_work.is_none_or(|wid| e.work == wid)
        })
        .take(3)
        .collect();
    section_with_meta(
        ui,
        "Latest team dialogue",
        (!dialogue.is_empty()).then_some("newest 3"),
    );
    if dialogue.is_empty() {
        editorial_card(ui, None, |ui| {
            let msg = if view.scope_work.is_some() {
                "No team dialogue recorded on this work yet."
            } else {
                "No team dialogue recorded yet."
            };
            ui.label(RichText::new(msg).size(12.0_f32).color(p.muted));
        });
    } else {
        editorial_card(ui, None, |ui| {
            for (idx, e) in dialogue.iter().enumerate() {
                if idx > 0 {
                    hairline_divider(ui);
                }
                let inner = ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                        if e.created > 0 {
                            ui.label(
                                RichText::new(clock(e.created))
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(p.muted),
                            );
                        }
                        ui.label(
                            RichText::new(model.label(&e.actor))
                                .size(12.0_f32)
                                .strong()
                                .color(p.ink(view.color(&e.actor))),
                        );
                        if !e.target.is_empty() && e.target != e.actor {
                            ui.label(RichText::new("→").size(11.0_f32).color(p.muted));
                            let target_col = if model.persona(&e.target).is_some() {
                                p.ink(view.color(&e.target))
                            } else {
                                p.muted
                            };
                            ui.label(
                                RichText::new(model.label(&e.target))
                                    .size(12.0_f32)
                                    .color(target_col),
                            );
                        }
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(clip(&e.summary, 145))
                                .size(12.0_f32)
                                .color(p.text),
                        )
                        .wrap(),
                    );
                });
                let rect = inner.response.rect.expand2(vec2(3.0_f32, 2.0_f32));
                let resp = ui
                    .interact(
                        rect,
                        ui.make_persistent_id(("overview-dialogue", e.seq)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() {
                    ui.painter().rect_stroke(
                        rect,
                        5,
                        Stroke::new(0.85_f32, p.border),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() {
                    *focus = Focus::Event(e.seq);
                }
            }
        });
    }

    // Direct Inline "Message the Team" Composer
    let primary_open_work = view
        .scope_work
        .and_then(|wid| model.work(wid))
        .filter(|w| w.is_open())
        .or_else(|| open_works.first().copied());
    if let Some(w) = primary_open_work {
        let meta = (open_works.len() > 1).then(|| clip(&w.title, 26));
        section_with_meta(ui, "Message the team", meta.as_deref());
        let ctx_key = format!("overview:{}", w.id);
        room_composer(ui, view, state, &ctx_key, w, actions);
    }

    // Open Work (with Recent Dissolved Work fallback when none are open)
    let dissolved_works: Vec<&WorkNode> = scoped_works
        .iter()
        .copied()
        .filter(|w| !w.is_open())
        .collect();
    section_with_meta(
        ui,
        "Open work",
        (!open_works.is_empty()).then(|| format!("{}", open_works.len())).as_deref(),
    );
    if open_works.is_empty() {
        editorial_card(ui, None, |ui| {
            let msg = if view.scope_work.is_some() {
                "No open work in this scope."
            } else {
                "No open work right now."
            };
            ui.label(RichText::new(msg).size(12.0_f32).color(p.muted));
            ui.add_space(6.0_f32);
            if ui.add(theme::primary("+ New brief")).clicked() {
                actions.push(Action::NewBrief);
            }
        });
        if !dissolved_works.is_empty() {
            section_with_meta(
                ui,
                "Recent dissolved work",
                Some(&format!("{}", dissolved_works.len())),
            );
            for &w in dissolved_works.iter().take(6) {
                overview_work_card(ui, w, focus, p);
            }
            if dissolved_works.len() > 6 {
                let rem = dissolved_works.len() - 6;
                ui.label(
                    RichText::new(format!(
                        "+{rem} more dissolved {}",
                        if rem == 1 { "work" } else { "works" }
                    ))
                    .size(11.0_f32)
                    .color(p.muted),
                );
            }
        }
    } else {
        for &w in &open_works {
            overview_work_card(ui, w, focus, p);
        }
    }

    // Latest Deliveries
    if !scoped_deliveries.is_empty() {
        section_with_meta(
            ui,
            "Latest deliveries",
            Some(&format!("{} total", scoped_deliveries.len())),
        );
        for d in scoped_deliveries.iter().take(5) {
            delivery_card(ui, view, &d.reference, focus);
        }
    }
}

fn overview_work_card(ui: &mut Ui, w: &WorkNode, focus: &mut Focus, p: theme::Palette) {
    let resp = clickable_card(ui, ("overview-work", &w.id), None, false, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(&w.title)
                    .size(13.0_f32)
                    .strong()
                    .color(p.text),
            )
            .wrap(),
        );
        ui.add_space(3.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0_f32, 3.0_f32);
            let outcomes_noun = if w.outcomes.len() == 1 {
                "outcome"
            } else {
                "outcomes"
            };
            ui.label(
                RichText::new(format!(
                    "{} · {}/{} {outcomes_noun} · {}",
                    count_label(w.members.len(), "persona", "personas"),
                    w.outcomes_complete,
                    w.outcomes.len(),
                    count_label(w.deliveries.len(), "delivery", "deliveries"),
                ))
                .size(11.0_f32)
                .color(p.muted),
            );
            if w.deliveries_issues > 0 {
                status_pill(
                    ui,
                    &format!("! {}", count_label(w.deliveries_issues, "issue", "issues")),
                    CORAL,
                    false,
                );
            } else if w.deliveries_verified > 0 {
                status_pill(
                    ui,
                    &format!("✓ {} verified", w.deliveries_verified),
                    theme::GREEN,
                    false,
                );
            } else if !w.is_open() && w.deliveries_accepted > 0 {
                status_pill(
                    ui,
                    &format!("{} accepted", w.deliveries_accepted),
                    theme::GREEN,
                    false,
                );
            }
            if w.open_requests > 0 {
                status_pill(
                    ui,
                    &format!("{} needs you", w.open_requests),
                    p.amber,
                    false,
                );
            }
        });
    });
    if resp.clicked() {
        *focus = Focus::Work(w.id.clone());
    }
    ui.add_space(4.0_f32);
}

// ---------------------------------------------------------------------------
// 2. Focus::Persona(id) — Living Persona Inspector & Direct Channel
// ---------------------------------------------------------------------------

fn resolve_paused_scope(model: &StageModel, person: &PersonaNow) -> String {
    let persona_scope = format!("persona:{}", person.id);
    if let Some(n) = model
        .needs
        .iter()
        .find(|n| n.kind == NeedKind::Paused && n.reference == persona_scope)
    {
        return n.reference.clone();
    }
    if let Some(w) = person.work.as_deref() {
        let work_scope = format!("work:{w}");
        if let Some(n) = model
            .needs
            .iter()
            .find(|n| n.kind == NeedKind::Paused && n.reference == work_scope)
        {
            return n.reference.clone();
        }
    }
    for w in &person.works {
        let work_scope = format!("work:{w}");
        if let Some(n) = model
            .needs
            .iter()
            .find(|n| n.kind == NeedKind::Paused && n.reference == work_scope)
        {
            return n.reference.clone();
        }
    }
    if let Some(n) = model.needs.iter().find(|n| {
        n.kind == NeedKind::Paused && matches!(n.reference.as_str(), "global" | "admission")
    }) {
        return n.reference.clone();
    }
    persona_scope
}

fn persona(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    id: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(person) = model.persona(id) else {
        heading(ui, "Persona", None, None, id, focus, true);
        ui.weak("Persona not found in this workspace.");
        return;
    };
    let p = theme::palette(ui);
    let hue = view.color(id);
    let tone = state_color(person.state, p);

    // Top eyebrow + breadcrumb + clear button
    let work_crumb = person.work.as_deref().map(|wid| model.work_title(wid));
    heading(ui, "Persona", Some(hue), work_crumb, "", focus, true);

    // Hero: 54px Astrolabe sigil + Name + Epoch + Model + Status Pill + Pause/Resume/Wake
    ui.horizontal(|ui| {
        let (sigil_rect, _) = ui.allocate_exact_size(vec2(54.0_f32, 54.0_f32), Sense::hover());
        view.paint_sigil(ui, sigil_rect, id);
        ui.add_space(4.0_f32);
        ui.vertical(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 2.0_f32);
                ui.label(RichText::new(&person.label).size(18.0_f32).strong().color(p.text));
                mono_badge(ui, &format!("E{}", person.epoch), p.amber);
            });
            if !person.model.trim().is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(&person.model)
                            .monospace()
                            .size(10.5_f32)
                            .color(p.muted),
                    )
                    .wrap(),
                );
            }
            ui.add_space(3.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 4.0_f32);
                status_pill(ui, person.state.label(), tone, person.state.is_live());
                if person.state == NowState::Paused {
                    let scope = resolve_paused_scope(model, person);
                    if compact_action_button(ui, "Resume", theme::GREEN, !view.busy)
                        .on_hover_text(format!("Re-enable scheduling for {scope}"))
                        .clicked()
                    {
                        actions.push(Action::Enable(scope));
                    }
                } else if person.live
                    || matches!(
                        person.state,
                        NowState::Thinking | NowState::Acting | NowState::Ready
                    )
                {
                    if compact_action_button(ui, "Pause", CORAL, !view.busy).clicked() {
                        actions.push(Action::PausePersona(id.to_owned()));
                    }
                } else if matches!(
                    person.state,
                    NowState::Waiting | NowState::Stopped | NowState::Invited
                ) {
                    if compact_action_button(ui, "Wake", TEAL, !view.busy).clicked() {
                        actions.push(Action::ResumePersona);
                    }
                }
            });
        });
    });

    // Doing Right Now card
    let last_time = person
        .last_created
        .filter(|&ts| ts > 0)
        .map(|ts| format!("{} UTC", clock(ts)));
    section_with_meta(ui, "Doing right now", last_time.as_deref());
    editorial_card(ui, Some(tone), |ui| {
        let doing_text = if !person.doing.trim().is_empty() {
            person.doing.as_str()
        } else if let Some(wait) = person.waiting_on.as_deref().filter(|s| !s.trim().is_empty()) {
            wait
        } else {
            "Idle"
        };
        ui.add(egui::Label::new(RichText::new(doing_text).size(13.0_f32).color(p.text)).wrap());

        let active_tool = person.tool.as_deref().and_then(non_empty);
        if active_tool.is_some() || person.draft.is_some() {
            ui.add_space(5.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
                if let Some(tool) = active_tool {
                    mono_badge(ui, &format!("tool · {tool}"), TEAL);
                }
                if person.draft.is_some() {
                    status_pill(ui, "Live draft", p.accent, true);
                }
            });
        }
        if let Some(draft) = person
            .draft
            .as_deref()
            .filter(|d| !d.trim().is_empty() && d.trim() != doing_text.trim())
        {
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("“{}”", draft.trim()))
                        .size(11.5_f32)
                        .italics()
                        .color(p.muted),
                )
                .wrap(),
            );
        }
        if let Some(wait) = person
            .waiting_on
            .as_deref()
            .filter(|w| !w.trim().is_empty() && w.trim() != doing_text.trim())
        {
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Waiting on · {wait}"))
                        .size(11.5_f32)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
        if let Some(work_id) = person.work.as_deref() {
            ui.add_space(5.0_f32);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("on").size(11.5_f32).color(p.muted));
                work_chip(ui, model, work_id, focus);
            });
        }
        if !person.remaining.is_empty() {
            ui.add_space(6.0_f32);
            let title = format!("Next steps ({})", person.remaining.len());
            egui::CollapsingHeader::new(
                RichText::new(title)
                    .monospace()
                    .size(10.5_f32)
                    .color(p.muted),
            )
            .id_salt(("persona-next-steps", id))
            .default_open(person.remaining.len() <= 3)
            .show(ui, |ui| {
                for step in &person.remaining {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("• {step}"))
                                .size(12.0_f32)
                                .color(p.muted),
                        )
                        .wrap(),
                    );
                }
            });
        } else if let Some(next) = person.next_step.as_deref().filter(|s| !s.trim().is_empty()) {
            ui.add_space(4.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Next · {next}"))
                        .size(11.5_f32)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
    });

    // Direct Inline Message @Name Composer
    let target_work = person
        .work
        .as_deref()
        .or_else(|| person.works.first().map(String::as_str))
        .or_else(|| model.works.iter().find(|w| w.is_open()).map(|w| w.id.as_str()));
    if let Some(work_id) = target_work {
        let ctx_key = format!("persona:{id}@{work_id}");
        if state.msg_work != ctx_key {
            state.msg_work = ctx_key;
            state.msg_target = id.to_owned();
            state.msg_draft.clear();
        }
        ui.add_space(8.0_f32);
        editorial_card(ui, None, |ui| {
            let can_send = !view.busy && !state.msg_draft.trim().is_empty();
            let mut trigger_send = false;
            let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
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
                            persona: id.to_owned(),
                        });
                    }
                    if ui.add_enabled(can_send, theme::primary("Send")).clicked() {
                        trigger_send = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut state.msg_draft)
                                .id(ui.make_persistent_id(("persona-dm", id)))
                                .hint_text(format!("Message {}…", person.label))
                                .margin(egui::Margin::symmetric(8, 5))
                                .desired_width(f32::INFINITY),
                        );
                        if resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && can_send
                        {
                            trigger_send = true;
                        }
                    });
                },
            );
            if trigger_send {
                let text = state.msg_draft.trim().to_owned();
                actions.push(Action::SendMessage {
                    work: work_id.to_owned(),
                    persona: id.to_owned(),
                    text,
                });
                state.msg_draft.clear();
            }
        });
    }

    // Living Mind (Inline Character Card)
    let is_contextual = person.eval_basis == "Contextual";
    let (basis_label, basis_tone) = match person.eval_basis.as_str() {
        "Contextual" => ("Contextual appraisal", TEAL),
        "Baseline" => ("Baseline only", p.amber),
        _ => ("Pending", p.muted),
    };
    let stance = person.stance.as_deref().and_then(non_empty);
    section(ui, "Living mind");
    editorial_card(ui, None, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
            mono_badge(ui, basis_label, basis_tone);
        });
        ui.add_space(6.0_f32);

        let has_radar = !person.radar_live.is_empty() || !person.radar_base.is_empty();
        let has_drives = !person.top_drives.is_empty();
        let has_any_mind = has_radar || has_drives || person.vad.is_some() || stance.is_some();

        if !has_any_mind && person.eval_basis == "Pending" {
            ui.add(
                egui::Label::new(
                    RichText::new("Character appraisal pending — baseline not yet initialized.")
                        .size(12.0_f32)
                        .color(p.muted),
                )
                .wrap(),
            );
        }

        if has_radar || has_drives {
            let side_by_side = has_radar && has_drives && ui.available_width() >= 290.0_f32;
            if side_by_side {
                ui.horizontal(|ui| {
                    paint_compact_radar(
                        ui,
                        &person.radar_live,
                        &person.radar_base,
                        is_contextual,
                        hue,
                        p,
                    );
                    ui.add_space(6.0_f32);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width().max(90.0_f32));
                        paint_top_drives(ui, person, hue, p);
                    });
                });
            } else {
                if has_radar {
                    ui.horizontal(|ui| {
                        paint_compact_radar(
                            ui,
                            &person.radar_live,
                            &person.radar_base,
                            is_contextual,
                            hue,
                            p,
                        );
                    });
                }
                if has_radar && has_drives {
                    ui.add_space(6.0_f32);
                }
                if has_drives {
                    paint_top_drives(ui, person, hue, p);
                }
            }
        }

        if let Some(vad) = person.vad {
            if has_radar || has_drives {
                hairline_divider(ui);
            }
            paint_vad_strip(ui, vad, hue, p);
        }

        if let Some(quote) = stance {
            if has_radar || has_drives || person.vad.is_some() {
                ui.add_space(6.0_f32);
            }
            paint_stance_quote(ui, quote, hue, p);
        }

        hairline_divider(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0_f32, 3.0_f32);
            if secondary_link(ui, "Character Lab ↗").clicked() {
                actions.push(Action::OpenTool(Tool::Character));
            }
            ui.label(RichText::new("·").color(p.muted));
            if secondary_link(ui, "Profile ↗").clicked() {
                actions.push(Action::OpenTool(Tool::Profile));
            }
        });
    });

    // Owned Outcomes
    section_with_meta(
        ui,
        "Owned outcomes",
        (!person.outcomes.is_empty())
            .then(|| format!("{}", person.outcomes.len()))
            .as_deref(),
    );
    if person.outcomes.is_empty() {
        ui.label(RichText::new("No owned outcomes yet.").size(12.0_f32).color(p.muted));
    } else {
        for r in person.outcomes.iter().take(8) {
            outcome_row(ui, view, r, focus, false, false);
        }
        if person.outcomes.len() > 8 {
            let rem = person.outcomes.len() - 8;
            ui.label(
                RichText::new(format!(
                    "+{rem} more {}",
                    if rem == 1 { "outcome" } else { "outcomes" }
                ))
                .size(11.0_f32)
                .color(p.muted),
            );
        }
    }

    // Deliveries
    section_with_meta(
        ui,
        "Deliveries",
        (!person.deliveries.is_empty())
            .then(|| format!("{}", person.deliveries.len()))
            .as_deref(),
    );
    if person.deliveries.is_empty() {
        ui.label(RichText::new("No deliveries yet.").size(12.0_f32).color(p.muted));
    } else {
        for r in person.deliveries.iter().take(8) {
            delivery_card(ui, view, r, focus);
        }
        if person.deliveries.len() > 8 {
            let rem = person.deliveries.len() - 8;
            ui.label(
                RichText::new(format!(
                    "+{rem} more {}",
                    if rem == 1 { "delivery" } else { "deliveries" }
                ))
                .size(11.0_f32)
                .color(p.muted),
            );
        }
    }

    // Collaborates With
    if model.peer_links(person, view.scope_work).next().is_some() {
        section(ui, "Collaborates with");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 5.0_f32);
            for peer in model.peer_links(person, view.scope_work) {
                let peer_label = model.label(&peer.peer);
                let text = format!("{peer_label} ×{}", peer.count);
                let resp = chip(ui, &text, view.color(&peer.peer), false);
                let resp = if let Some(snip) = peer.last_snippet.as_deref().and_then(non_empty) {
                    resp.on_hover_text(snip)
                } else {
                    resp.on_hover_text(format!("Focus {peer_label}"))
                };
                if resp.clicked() {
                    *focus = Focus::Persona(peer.peer.clone());
                }
            }
        });
    }

    // Also on (secondary works)
    if person.works.len() > 1 {
        section(ui, "Also on");
        ui.horizontal_wrapped(|ui| {
            for w in person
                .works
                .iter()
                .filter(|w| Some(w.as_str()) != person.work.as_deref())
            {
                work_chip(ui, model, w, focus);
            }
        });
    }

    // Recent Activity (last 25 non-quiet events)
    section(ui, "Recent activity");
    timeline_for_node(ui, view, state, &Node::Persona(id.to_owned()), focus, 25);
}

fn paint_compact_radar(
    ui: &mut Ui,
    live: &[(String, f32)],
    base: &[(String, f32)],
    is_contextual: bool,
    hue: Color32,
    p: theme::Palette,
) {
    let dark = palette_is_dark(p);
    let side = 108.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    let painter = ui.painter_at(rect);
    let center = rect.center();
    let radius = 43.0_f32;
    let display_pts = if is_contextual {
        live
    } else if !base.is_empty() {
        base
    } else {
        live
    };
    let n = display_pts.len().max(1);

    // Subtle recessed optical plinth
    painter.circle_filled(center, radius + 5.5_f32, p.plinth);
    painter.circle_stroke(
        center,
        radius + 5.5_f32,
        Stroke::new(0.75_f32, p.hairline),
    );

    let point_for = |i: usize, val: f32| -> Pos2 {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let norm = (val.clamp(-1.0_f32, 1.0_f32) + 1.0_f32) * 0.5_f32;
        let r = radius * (0.14_f32 + 0.86_f32 * norm);
        center + vec2(angle.cos() * r, angle.sin() * r)
    };

    // Determine hovered spoke sector for interactive inspection
    let hovered_idx = resp.hover_pos().and_then(|ptr| {
        let d = ptr - center;
        if d.length() > radius + 8.0_f32 || display_pts.is_empty() {
            return None;
        }
        let mut a = d.y.atan2(d.x) + std::f32::consts::FRAC_PI_2;
        if a < 0.0_f32 {
            a += std::f32::consts::TAU;
        }
        let sector = std::f32::consts::TAU / n as f32;
        Some(((a + sector * 0.5_f32) / sector).floor() as usize % n)
    });

    // Spokes + subtle outer calibration ticks
    let spoke_stroke = if dark {
        Stroke::new(0.55_f32, p.border.gamma_multiply(0.55_f32))
    } else {
        Stroke::new(0.65_f32, p.muted.gamma_multiply(0.28_f32))
    };
    let tick_stroke = Stroke::new(
        0.9_f32,
        if dark {
            p.muted.gamma_multiply(0.5_f32)
        } else {
            p.muted.gamma_multiply(0.55_f32)
        },
    );
    let ink = p.ink(hue);
    let hot_spoke_col = if is_contextual {
        ink.gamma_multiply(0.75_f32)
    } else {
        p.muted.gamma_multiply(0.85_f32)
    };
    let hot_tick_col = if is_contextual { ink } else { p.text };
    for i in 0..n {
        let angle = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
        let dir = vec2(angle.cos(), angle.sin());
        let is_hot = hovered_idx == Some(i);
        painter.line_segment(
            [center, center + dir * radius],
            if is_hot {
                Stroke::new(1.0_f32, hot_spoke_col)
            } else {
                spoke_stroke
            },
        );
        painter.line_segment(
            [center + dir * radius, center + dir * (radius + 3.2_f32)],
            if is_hot {
                Stroke::new(1.3_f32, hot_tick_col)
            } else {
                tick_stroke
            },
        );
    }

    // Outer rim + dashed neutral 0.0 reference ring
    let rim_stroke = if dark {
        Stroke::new(0.8_f32, p.border)
    } else {
        Stroke::new(0.9_f32, p.border.lerp_to_gamma(p.muted, 0.34_f32))
    };
    painter.circle_stroke(center, radius, rim_stroke);
    let zero_stroke = if dark {
        Stroke::new(0.75_f32, p.muted.gamma_multiply(0.46_f32))
    } else {
        Stroke::new(0.85_f32, p.muted.gamma_multiply(0.60_f32))
    };
    paint_dashed_circle(
        &painter,
        center,
        radius * RADAR_ZERO_RATIO,
        zero_stroke,
        radar_zero_dashes(radius, n),
    );

    if is_contextual {
        // Baseline ghost polygon
        if !base.is_empty() && n >= 3 {
            let base_pts: Vec<Pos2> = display_pts
                .iter()
                .enumerate()
                .map(|(i, (axis_id, _))| {
                    let bv = base
                        .iter()
                        .find(|(k, _)| k == axis_id)
                        .or_else(|| base.get(i))
                        .map_or(0.0_f32, |(_, v)| *v);
                    point_for(i, bv)
                })
                .collect();
            let base_stroke = if dark {
                Stroke::new(1.0_f32, p.muted.gamma_multiply(0.48_f32))
            } else {
                Stroke::new(1.1_f32, p.muted.gamma_multiply(0.62_f32))
            };
            painter.add(egui::Shape::closed_line(base_pts, base_stroke));
        }

        // Live colored polygon (triangle fan + crisp outline + vertex dots)
        if n >= 3 {
            let live_pts: Vec<Pos2> = display_pts
                .iter()
                .enumerate()
                .map(|(i, (_, v))| point_for(i, *v))
                .collect();
            let fill = ink.gamma_multiply(if dark { 0.24_f32 } else { 0.20_f32 });
            for i in 0..live_pts.len() {
                let next = (i + 1) % live_pts.len();
                painter.add(egui::Shape::convex_polygon(
                    vec![center, live_pts[i], live_pts[next]],
                    fill,
                    Stroke::NONE,
                ));
            }
            painter.add(egui::Shape::closed_line(
                live_pts.clone(),
                Stroke::new(1.55_f32, ink),
            ));
            for (i, pt) in live_pts.iter().enumerate() {
                let r = if hovered_idx == Some(i) { 3.0_f32 } else { 1.8_f32 };
                painter.circle_filled(*pt, r, ink);
            }
        }
    } else if n >= 3 {
        // Baseline-only polygon (distinct neutral/muted styling, no live overlay)
        let base_pts: Vec<Pos2> = display_pts
            .iter()
            .enumerate()
            .map(|(i, (_, v))| point_for(i, *v))
            .collect();
        let fill = p.muted.gamma_multiply(if dark { 0.14_f32 } else { 0.12_f32 });
        for i in 0..base_pts.len() {
            let next = (i + 1) % base_pts.len();
            painter.add(egui::Shape::convex_polygon(
                vec![center, base_pts[i], base_pts[next]],
                fill,
                Stroke::NONE,
            ));
        }
        let outline = Stroke::new(
            1.35_f32,
            p.muted.gamma_multiply(if dark { 0.80_f32 } else { 0.85_f32 }),
        );
        painter.add(egui::Shape::closed_line(base_pts.clone(), outline));
        for (i, pt) in base_pts.iter().enumerate() {
            let is_hot = hovered_idx == Some(i);
            let r = if is_hot { 2.8_f32 } else { 1.6_f32 };
            painter.circle_filled(*pt, r, if is_hot { p.text } else { p.muted });
        }
    }

    if let Some(i) = hovered_idx {
        if let Some((axis_id, val)) = display_pts.get(i) {
            let tip = if is_contextual {
                let bv = base
                    .iter()
                    .find(|(k, _)| k == axis_id)
                    .or_else(|| base.get(i))
                    .map(|(_, v)| *v);
                match bv {
                    Some(b) => format!(
                        "{axis_id}: {:+.2}\nBaseline: {:+.2} (Δ {:+.2})",
                        *val,
                        b,
                        *val - b
                    ),
                    None => format!("{axis_id}: {:+.2}", *val),
                }
            } else {
                format!(
                    "{axis_id}: {:+.2} (Baseline — no contextual appraisal yet)",
                    *val
                )
            };
            resp.on_hover_text(tip);
        }
    }
}

fn paint_top_drives(ui: &mut Ui, person: &PersonaNow, hue: Color32, p: theme::Palette) {
    let ink = p.ink(hue);
    for drive in person.top_drives.iter().take(5) {
        let val = if drive.value.is_finite() { drive.value } else { 0.0_f32 };
        let delta = (drive.delta.is_finite() && drive.delta.abs() >= 0.015_f32)
            .then_some(drive.delta);
        let label = non_empty(&drive.label).unwrap_or(&drive.id);

        let val_galley = egui::WidgetText::from(
            RichText::new(format!("{val:+.2}"))
                .monospace()
                .size(10.5_f32)
                .strong()
                .color(p.text),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        );
        let delta_galley = delta.map(|d| {
            let d_col = p.ink(if d > 0.0_f32 { TEAL } else { CORAL });
            let g = egui::WidgetText::from(
                RichText::new(format!("{d:+.2}"))
                    .monospace()
                    .size(9.5_f32)
                    .color(d_col),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::FontSelection::Default,
            );
            (g, d_col)
        });

        let row_w = ui.available_width().max(72.0_f32);
        let right_w = val_galley.size().x
            + delta_galley
                .as_ref()
                .map_or(0.0_f32, |(g, _)| g.size().x + 4.0_f32);
        let max_label_w = (row_w - right_w - 6.0_f32).max(16.0_f32);
        let label_galley = egui::WidgetText::from(
            RichText::new(label).size(11.5_f32).color(p.text),
        )
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            max_label_w,
            egui::FontSelection::Default,
        );
        let row_h = label_galley
            .size()
            .y
            .max(val_galley.size().y)
            .max(delta_galley.as_ref().map_or(0.0_f32, |(g, _)| g.size().y))
            .ceil()
            .max(14.0_f32);
        let (rect, resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());
        let painter = ui.painter();
        painter.galley(
            pos2(rect.left(), rect.center().y - label_galley.size().y * 0.5_f32),
            label_galley,
            p.text,
        );
        let mut right_x = rect.right();
        if let Some((dg, d_col)) = delta_galley {
            right_x -= dg.size().x;
            painter.galley(
                pos2(right_x, rect.center().y - dg.size().y * 0.5_f32),
                dg,
                d_col,
            );
            right_x -= 4.0_f32;
        }
        right_x -= val_galley.size().x;
        painter.galley(
            pos2(right_x, rect.center().y - val_galley.size().y * 0.5_f32),
            val_galley,
            p.text,
        );
        let tip = match delta {
            Some(d) => format!("{label}: {val:+.2} (Δ {d:+.2})"),
            None => format!("{label}: {val:+.2}"),
        };
        resp.on_hover_text(tip);

        paint_bipolar_bar(
            ui,
            val,
            if val >= 0.0_f32 { ink } else { p.ink(p.amber) },
            5.0_f32,
            p,
        );
        ui.add_space(4.0_f32);
    }
}

fn paint_vad_strip(ui: &mut Ui, vad: [f32; 3], hue: Color32, p: theme::Palette) {
    let [v, a, d] = vad;
    let v = if v.is_finite() { v } else { 0.0_f32 };
    let a = if a.is_finite() { a } else { 0.0_f32 };
    let d = if d.is_finite() { d } else { 0.0_f32 };
    let items = [
        ("Valence", "Val", v, if v >= 0.0_f32 { theme::GREEN } else { CORAL }),
        ("Arousal", "Aro", a, if a >= 0.0_f32 { p.amber } else { TEAL }),
        ("Dominance", "Dom", d, hue),
    ];
    let gap = 8.0_f32;
    let col_w = ((ui.available_width() - gap * 2.0_f32) / 3.0_f32).max(52.0_f32);
    let compact = col_w < 96.0_f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (full_name, short_name, val, col) in items {
            let display_name = if compact { short_name } else { full_name };
            let inner = ui.allocate_ui(vec2(col_w, 34.0_f32), |ui| {
                ui.set_width(col_w);
                ui.vertical(|ui| {
                    let val_galley = egui::WidgetText::from(
                        RichText::new(format!("{val:+.2}"))
                            .monospace()
                            .size(10.5_f32)
                            .strong()
                            .color(p.text),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        f32::INFINITY,
                        egui::FontSelection::Default,
                    );
                    let max_lbl_w = (col_w - val_galley.size().x - 4.0_f32).max(14.0_f32);
                    let lbl_galley = egui::WidgetText::from(
                        RichText::new(display_name)
                            .monospace()
                            .size(9.5_f32)
                            .color(p.muted),
                    )
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        max_lbl_w,
                        egui::FontSelection::Default,
                    );
                    let row_h = lbl_galley.size().y.max(val_galley.size().y).ceil().max(13.0_f32);
                    let (rect, _) = ui.allocate_exact_size(vec2(col_w, row_h), Sense::hover());
                    let painter = ui.painter();
                    painter.galley(
                        pos2(rect.left(), rect.center().y - lbl_galley.size().y * 0.5_f32),
                        lbl_galley,
                        p.muted,
                    );
                    painter.galley(
                        pos2(
                            rect.right() - val_galley.size().x,
                            rect.center().y - val_galley.size().y * 0.5_f32,
                        ),
                        val_galley,
                        p.text,
                    );
                    paint_bipolar_bar(ui, val, p.ink(col), 4.0_f32, p);
                });
            });
            inner.response.on_hover_text(format!("{full_name}: {val:+.2}"));
        }
    });
}

fn paint_bipolar_bar(ui: &mut Ui, val: f32, bar_color: Color32, height: f32, p: theme::Palette) {
    let w = ui.available_width().max(24.0_f32);
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let painter = ui.painter();
    let r = height * 0.5_f32;
    painter.rect_filled(rect, r, p.plinth);
    painter.rect_stroke(
        rect,
        r,
        Stroke::new(0.6_f32, p.hairline),
        egui::StrokeKind::Inside,
    );
    let mid_x = rect.center().x;
    let clamped = val.clamp(-1.0_f32, 1.0_f32);
    let half_w = rect.width() * 0.5_f32 - 1.0_f32;
    if clamped.abs() > 0.01_f32 && half_w > 1.0_f32 {
        let span = clamped.abs() * half_w;
        let fill_rect = if clamped >= 0.0_f32 {
            egui::Rect::from_min_max(
                pos2(mid_x, rect.top() + 0.5_f32),
                pos2((mid_x + span).min(rect.right() - 0.5_f32), rect.bottom() - 0.5_f32),
            )
        } else {
            egui::Rect::from_min_max(
                pos2((mid_x - span).max(rect.left() + 0.5_f32), rect.top() + 0.5_f32),
                pos2(mid_x, rect.bottom() - 0.5_f32),
            )
        };
        painter.rect_filled(fill_rect, r * 0.8_f32, bar_color);
    }
    painter.line_segment(
        [pos2(mid_x, rect.top()), pos2(mid_x, rect.bottom())],
        Stroke::new(0.9_f32, p.muted.gamma_multiply(0.55_f32)),
    );
}

fn paint_stance_quote(ui: &mut Ui, quote: &str, hue: Color32, p: theme::Palette) {
    let inner = ui.horizontal(|ui| {
        ui.add_space(9.0_f32);
        ui.add(
            egui::Label::new(
                RichText::new(format!("“{}”", quote.trim()))
                    .size(11.5_f32)
                    .italics()
                    .color(p.muted),
            )
            .wrap(),
        );
    });
    let r = inner.response.rect;
    ui.painter().line_segment(
        [
            pos2(r.left() + 2.0_f32, r.top() + 1.5_f32),
            pos2(r.left() + 2.0_f32, r.bottom() - 1.5_f32),
        ],
        Stroke::new(2.0_f32, p.ink(hue).gamma_multiply(0.55_f32)),
    );
}

// ---------------------------------------------------------------------------
// 3. Focus::Work(id) — Work & Outcomes Hub
// ---------------------------------------------------------------------------

fn work(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    id: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(w) = model.work(id) else {
        heading(ui, "Work", None, None, id, focus, true);
        ui.weak("Work not found.");
        return;
    };
    let p = theme::palette(ui);

    // Clear per-work search & pagination expansion when switching to a different work
    if state.delivery_search_work != id {
        state.delivery_search_work = id.to_owned();
        state.delivery_search.clear();
        state.show_all_outcomes_work.clear();
        state.show_all_deliveries_work.clear();
    }

    let phase_tone = if w.is_open() { Some(p.accent) } else { None };
    let phase_label = humanize_token(&w.phase);
    let eyebrow = if phase_label.is_empty() {
        "Work".to_owned()
    } else {
        format!("Work · {phase_label}")
    };
    heading(
        ui,
        &eyebrow,
        phase_tone,
        None,
        &w.title,
        focus,
        true,
    );

    // Compact summary pills
    let has_summary_pills = w.deliveries_accepted > 0
        || w.deliveries_verified > 0
        || w.deliveries_issues > 0
        || w.open_requests > 0;
    if has_summary_pills {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
            if w.deliveries_accepted > 0 {
                status_pill(
                    ui,
                    &format!("{} accepted", w.deliveries_accepted),
                    theme::GREEN,
                    false,
                );
            }
            if w.deliveries_verified > 0 {
                status_pill(
                    ui,
                    &format!("✓ {} verified", w.deliveries_verified),
                    TEAL,
                    false,
                );
            }
            if w.deliveries_issues > 0 {
                status_pill(
                    ui,
                    &format!("! {}", count_label(w.deliveries_issues, "issue", "issues")),
                    CORAL,
                    false,
                );
            }
            if w.open_requests > 0 {
                status_pill(
                    ui,
                    &count_label(w.open_requests, "open request", "open requests"),
                    p.amber,
                    false,
                );
            }
        });
    }

    // Clickable 28px member persona sigils
    if !w.members.is_empty() {
        if has_summary_pills {
            ui.add_space(6.0_f32);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 6.0_f32);
            for m in &w.members {
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(28.0_f32, 28.0_f32), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                view.paint_sigil(ui, rect, m);
                if resp.hovered() || resp.has_focus() {
                    ui.painter().circle_stroke(
                        rect.center(),
                        15.0_f32,
                        Stroke::new(1.5_f32, p.ink(view.color(m))),
                    );
                }
                let tip = match model.persona(m) {
                    Some(person) if !person.doing.trim().is_empty() => format!(
                        "{} · {}\n{}",
                        person.label,
                        person.state.label(),
                        clip(&person.doing, 90)
                    ),
                    Some(person) => format!("{} · {}", person.label, person.state.label()),
                    None => model.label(m).to_owned(),
                };
                if resp.on_hover_text(tip).clicked() {
                    *focus = Focus::Persona(m.clone());
                }
            }
        });
    }

    // Expandable Full brief + subtle Amend brief…
    let has_brief = !w.need.trim().is_empty();
    if has_brief || w.is_open() {
        ui.add_space(8.0_f32);
        editorial_card(ui, None, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("BRIEF")
                        .monospace()
                        .size(10.0_f32)
                        .color(p.muted)
                        .extra_letter_spacing(1.2_f32),
                );
                if w.is_open() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_amend = !view.busy;
                        let amend_resp = ui.add_enabled(
                            can_amend,
                            egui::Button::new(
                                RichText::new("Amend brief…").size(11.0_f32).color(p.muted),
                            )
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE),
                        );
                        let amend_resp = if can_amend {
                            amend_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                        } else {
                            amend_resp
                        };
                        if amend_resp.clicked() {
                            actions.push(Action::AmendBrief);
                        }
                    });
                }
            });
            if has_brief {
                egui::CollapsingHeader::new(
                    RichText::new("Full brief").size(12.0_f32).color(p.text),
                )
                .id_salt(("work-full-brief", id))
                .default_open(false)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&w.need).size(12.5_f32).color(p.text))
                            .wrap()
                            .selectable(true),
                    );
                });
            }
        });
    }

    // Direct Inline Room Composer (open works only)
    if w.is_open() {
        let work_key = format!("work:{id}");
        section(ui, "Message room");
        room_composer(ui, view, state, &work_key, w, actions);
    }

    // Outcomes ({complete}/{total})
    section_with_meta(
        ui,
        &format!("Outcomes ({}/{})", w.outcomes_complete, w.outcomes.len()),
        None,
    );
    if w.outcomes.is_empty() {
        ui.label(RichText::new("No outcomes defined yet.").size(12.0_f32).color(p.muted));
    } else {
        let truncate_outcomes =
            w.outcomes.len() > WORK_LIST_PAGE_SIZE && state.show_all_outcomes_work != id;
        let visible_outcomes = if truncate_outcomes {
            &w.outcomes[..WORK_LIST_PAGE_SIZE]
        } else {
            w.outcomes.as_slice()
        };
        for r in visible_outcomes {
            outcome_row(ui, view, r, focus, true, true);
        }
        if truncate_outcomes {
            let label = format!("Show all {} outcomes", w.outcomes.len());
            if subtle_expand_button(ui, &label).clicked() {
                state.show_all_outcomes_work = id.to_owned();
            }
        }
    }

    // Deliverables ({count}) with inline search when > 6
    section_with_meta(ui, &format!("Deliverables ({})", w.deliveries.len()), None);
    if w.deliveries.len() > 6 {
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(
            row,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if !state.delivery_search.is_empty() && ui.small_button("×").clicked() {
                    state.delivery_search.clear();
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.delivery_search)
                            .id(ui.make_persistent_id(("work-delivery-search", id)))
                            .hint_text("Filter deliverables…")
                            .margin(egui::Margin::symmetric(8, 4))
                            .desired_width(f32::INFINITY),
                    );
                });
            },
        );
        ui.add_space(5.0_f32);
    }
    if w.deliveries.is_empty() {
        ui.label(RichText::new("Nothing delivered yet.").size(12.0_f32).color(p.muted));
    } else if state.delivery_search.trim().is_empty() {
        let truncate_deliveries =
            w.deliveries.len() > WORK_LIST_PAGE_SIZE && state.show_all_deliveries_work != id;
        let visible_deliveries = if truncate_deliveries {
            &w.deliveries[..WORK_LIST_PAGE_SIZE]
        } else {
            w.deliveries.as_slice()
        };
        for r in visible_deliveries {
            delivery_card(ui, view, r, focus);
        }
        if truncate_deliveries {
            let label = format!("Show all {} deliveries", w.deliveries.len());
            if subtle_expand_button(ui, &label).clicked() {
                state.show_all_deliveries_work = id.to_owned();
            }
        }
    } else {
        let query = state.delivery_search.trim().to_ascii_lowercase();
        let filtered_deliveries: Vec<&str> = w
            .deliveries
            .iter()
            .filter(|r| {
                model.delivery(r).is_some_and(|d| {
                    d.title.to_ascii_lowercase().contains(&query)
                        || d.scope.to_ascii_lowercase().contains(&query)
                        || model.label(&d.owner).to_ascii_lowercase().contains(&query)
                        || d.artifacts.iter().any(|a| {
                            a.name.to_ascii_lowercase().contains(&query)
                                || a.path.to_ascii_lowercase().contains(&query)
                        })
                })
            })
            .map(String::as_str)
            .collect();
        if filtered_deliveries.is_empty() {
            ui.label(
                RichText::new("No deliverables match that filter.")
                    .size(12.0_f32)
                    .color(p.muted),
            );
        } else {
            let capped = filtered_deliveries.len() > WORK_DELIVERY_SEARCH_CAP;
            let visible = if capped {
                &filtered_deliveries[..WORK_DELIVERY_SEARCH_CAP]
            } else {
                filtered_deliveries.as_slice()
            };
            for r in visible {
                delivery_card(ui, view, r, focus);
            }
            if capped {
                ui.label(
                    RichText::new(format!(
                        "Showing first {WORK_DELIVERY_SEARCH_CAP} of {} matching deliveries — refine filter to narrow.",
                        filtered_deliveries.len()
                    ))
                    .size(11.0_f32)
                    .color(p.muted),
                );
            }
        }
    }

    // Subtle deep-tool row
    ui.add_space(8.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0_f32, 3.0_f32);
        if secondary_link(ui, "Activity board ↗").clicked() {
            actions.push(Action::OpenTool(Tool::Activity));
        }
        ui.label(RichText::new("·").color(p.muted));
        if secondary_link(ui, "Responsibilities ↗").clicked() {
            actions.push(Action::OpenTool(Tool::Responsibilities));
        }
        ui.label(RichText::new("·").color(p.muted));
        if secondary_link(ui, "Agreements ↗").clicked() {
            actions.push(Action::OpenTool(Tool::Agreements));
        }
    });

    // Work Timeline (last 30 non-quiet events)
    section(ui, "Timeline");
    timeline_for_node(ui, view, state, &Node::Work(id.to_owned()), focus, 30);
}

// ---------------------------------------------------------------------------
// 4. Focus::Outcome(ref) — Outcome Detail
// ---------------------------------------------------------------------------

fn outcome(ui: &mut Ui, view: &View, state: &mut State, reference: &str, focus: &mut Focus) {
    let model = view.model;
    let Some(o) = model.outcome(reference) else {
        heading(ui, "Outcome", None, None, reference, focus, true);
        ui.weak("This outcome is no longer present.");
        return;
    };
    let p = theme::palette(ui);
    let tone = outcome_state_color(&o.state, p);
    let title = non_empty(&o.short_title)
        .map(str::to_owned)
        .unwrap_or_else(|| clip(&o.description, 68));

    let state_label = humanize_token(&o.state);
    let eyebrow = if state_label.is_empty() {
        "Outcome".to_owned()
    } else {
        format!("Outcome · {state_label}")
    };
    heading(
        ui,
        &eyebrow,
        Some(tone),
        None,
        &title,
        focus,
        true,
    );

    let owner = non_empty(&o.owner);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0_f32, 4.0_f32);
        if let Some(ow) = owner {
            persona_chip(ui, view, ow, focus);
        }
        if !o.work.is_empty() {
            work_chip(ui, model, &o.work, focus);
        }
        if let Some(own_state) = non_empty(&o.ownership_state) {
            let own_tone = ownership_state_color(own_state, p);
            status_pill(ui, &humanize_token(own_state), own_tone, false);
        }
        if o.artifacts > 0 {
            mono_badge(
                ui,
                &count_label(o.artifacts, "artifact", "artifacts"),
                p.muted,
            );
        }
    });

    // Full outcome description
    section(ui, "Description");
    editorial_card(ui, Some(tone), |ui| {
        let desc = if o.description.trim().is_empty() {
            "No description recorded."
        } else {
            o.description.as_str()
        };
        ui.add(
            egui::Label::new(RichText::new(desc).size(13.0_f32).color(p.text))
                .wrap()
                .selectable(true),
        );
    });

    // Remaining items
    if !o.remaining.is_empty() {
        section_with_meta(
            ui,
            "Remaining",
            Some(&format!("{}", o.remaining.len())),
        );
        editorial_card(ui, None, |ui| {
            for item in &o.remaining {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("• {item}"))
                            .size(12.5_f32)
                            .color(p.muted),
                    )
                    .wrap(),
                );
            }
        });
    }

    // Linked deliveries owned by this persona on this work
    let linked_deliveries: Vec<&DeliveryNode> = model
        .deliveries
        .iter()
        .filter(|d| {
            d.work == o.work
                && match owner {
                    Some(ow) => d.owner == ow,
                    None => true,
                }
        })
        .collect();
    section_with_meta(
        ui,
        "Linked deliveries",
        (!linked_deliveries.is_empty())
            .then(|| format!("{}", linked_deliveries.len()))
            .as_deref(),
    );
    if linked_deliveries.is_empty() {
        ui.label(
            RichText::new("No linked deliveries yet.")
                .size(12.0_f32)
                .color(p.muted),
        );
    } else {
        for d in linked_deliveries.iter().take(8) {
            delivery_card(ui, view, &d.reference, focus);
        }
    }

    // Filtered Timeline
    section(ui, "Timeline");
    let key_focus = Focus::Outcome(reference.to_owned());
    let indices = state.cached_timeline(model.generation, &key_focus, 25, || {
        let direct: Vec<usize> = model
            .timeline_for(&Node::Outcome(reference.to_owned()))
            .filter(|e| !e.is_quiet())
            .take(25)
            .filter_map(|e| timeline_entry_index(model, e))
            .collect();
        if !direct.is_empty() || o.work.is_empty() {
            direct
        } else {
            model
                .timeline_for(&Node::Work(o.work.clone()))
                .filter(|e| {
                    !e.is_quiet()
                        && (e.kind_group == EntryKind::Outcome
                            || owner.is_some_and(|ow| e.actor == ow))
                })
                .take(20)
                .filter_map(|e| timeline_entry_index(model, e))
                .collect()
        }
    });
    timeline_list(ui, view, indices, focus);
}

// ---------------------------------------------------------------------------
// 5. Focus::Delivery(ref) — Delivery Inspection & Direct Review
// ---------------------------------------------------------------------------

fn delivery(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    reference: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(d) = model.delivery(reference) else {
        heading(ui, "Delivery", None, None, reference, focus, true);
        ui.weak("Delivery not found.");
        return;
    };
    let p = theme::palette(ui);

    // Reset transient inline return state when switching deliveries
    if state.return_delivery != reference {
        state.return_delivery = reference.to_owned();
        state.return_open = false;
        state.return_note.clear();
    }

    let (verdict_label, verdict_tone) = delivery_verdict(d, p);
    let ts_crumb = d
        .issued_created
        .filter(|&ts| ts > 0)
        .map(|ts| format!("{} UTC", clock(ts)));

    let scope_label = humanize_token(&d.scope);
    let eyebrow = if scope_label.is_empty() {
        "Delivery".to_owned()
    } else {
        format!("Delivery · {scope_label}")
    };
    heading(
        ui,
        &eyebrow,
        Some(verdict_tone),
        ts_crumb.as_deref(),
        &d.title,
        focus,
        true,
    );

    // Owner + Work chips
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
        if !d.owner.is_empty() {
            ui.label(RichText::new("by").size(11.5_f32).color(p.muted));
            persona_chip(ui, view, &d.owner, focus);
        }
        if !d.work.is_empty() {
            ui.label(RichText::new("for").size(11.5_f32).color(p.muted));
            work_chip(ui, model, &d.work, focus);
        }
    });

    // Verification & Review Card
    section(ui, "Verification & review");
    let current_brief = model
        .work(&d.work)
        .map(|w| w.brief.trim())
        .unwrap_or("");
    let mandate = d.mandate.trim();
    let brief = if !mandate.is_empty() {
        mandate
    } else {
        current_brief
    };
    let brief_amended =
        !mandate.is_empty() && !current_brief.is_empty() && mandate != current_brief;
    let inline_guard = if brief_amended {
        Some("The work brief was amended after this edition was issued. Open Delivery desk to confirm brief terms before recording your review.")
    } else if brief.is_empty() {
        Some("Brief reference unavailable for inline review.")
    } else {
        None
    };
    let inline_review_allowed = inline_guard.is_none();
    if !inline_review_allowed {
        state.return_open = false;
    }

    let card_tone = if d.checks_failed > 0 && d.accepted != Some(true) {
        CORAL
    } else {
        verdict_tone
    };
    editorial_card(ui, Some(card_tone), |ui| {
        // Status stamp + checks summary
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 4.0_f32);
            status_pill(ui, verdict_label, verdict_tone, false);
            if d.checks > 0 {
                if d.checks_passed > 0 {
                    status_pill(ui, &format!("✓ {} passed", d.checks_passed), theme::GREEN, false);
                }
                if d.checks_failed > 0 {
                    status_pill(ui, &format!("! {} failed", d.checks_failed), CORAL, false);
                }
                if d.checks_passed == 0 && d.checks_failed == 0 {
                    status_pill(ui, &count_label(d.checks, "check", "checks"), p.muted, false);
                }
            }
        });

        // Expandable individual checks_list
        if !d.checks_list.is_empty() {
            ui.add_space(6.0_f32);
            egui::CollapsingHeader::new(
                RichText::new(format!("Verification checks ({})", d.checks_list.len()))
                    .size(11.5_f32)
                    .color(p.muted),
            )
            .id_salt(("delivery-checks", reference))
            .default_open(d.checks_failed > 0)
            .show(ui, |ui| {
                for (idx, chk) in d.checks_list.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(3.0_f32);
                    }
                    let (mark, mark_col) = if chk.passed {
                        ("✓", p.ink(theme::GREEN))
                    } else {
                        ("!", p.ink(CORAL))
                    };
                    let inner = ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(5.0_f32, 2.0_f32);
                        ui.label(
                            RichText::new(mark)
                                .monospace()
                                .size(12.0_f32)
                                .strong()
                                .color(mark_col),
                        );
                        if let Some(purpose) = non_empty(&chk.purpose) {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(purpose).size(12.0_f32).color(p.text),
                                )
                                .wrap(),
                            );
                        }
                        if let Some(prog) = non_empty(&chk.program) {
                            mono_badge(ui, prog, if chk.passed { TEAL } else { CORAL });
                        }
                    });
                    if chk.seq > 0 {
                        let rect = inner.response.rect.expand2(vec2(2.0_f32, 1.0_f32));
                        let resp = ui
                            .interact(
                                rect,
                                ui.make_persistent_id(("delivery-chk", reference, idx)),
                                Sense::click(),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!("Inspect check event #{}", chk.seq));
                        if resp.hovered() {
                            ui.painter().rect_stroke(
                                rect,
                                4,
                                Stroke::new(0.75_f32, p.border),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if resp.clicked() {
                            *focus = Focus::Event(chk.seq);
                        }
                    }
                }
            });
        }

        // Direct Inline Accept / Return Controls
        ui.add_space(8.0_f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0_f32, 4.0_f32);
            let accept_label = if d.accepted == Some(true) {
                "Accepted ✓"
            } else {
                "Accept"
            };
            let can_accept = !view.busy && inline_review_allowed && d.accepted != Some(true);
            let accept_resp = ui.add_enabled(can_accept, theme::primary(accept_label));
            let accept_resp = if can_accept {
                accept_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                accept_resp
            };
            let accept_resp = if let Some(msg) = inline_guard.filter(|_| d.accepted != Some(true)) {
                accept_resp.on_disabled_hover_text(msg)
            } else {
                accept_resp
            };
            if accept_resp.clicked() {
                actions.push(Action::ReviewDelivery {
                    delivery: reference.to_owned(),
                    brief: brief.to_owned(),
                    reject: false,
                    reason: "Accepted from Stage".to_owned(),
                });
                state.return_open = false;
                state.return_note.clear();
            }

            let can_return_toggle = !view.busy && inline_review_allowed;
            let return_label = if state.return_open && inline_review_allowed {
                "Return ▾"
            } else {
                "Return…"
            };
            let return_resp = compact_action_button(ui, return_label, CORAL, can_return_toggle);
            let return_resp = if let Some(msg) = inline_guard {
                return_resp.on_disabled_hover_text(msg)
            } else {
                return_resp
            };
            if return_resp.clicked() {
                state.return_open = !state.return_open;
            }
        });

        if let Some(msg) = inline_guard {
            ui.add_space(5.0_f32);
            ui.add(
                egui::Label::new(
                    RichText::new(msg)
                        .size(11.0_f32)
                        .color(if brief_amended { p.ink(p.amber) } else { p.muted }),
                )
                .wrap(),
            );
        }

        if state.return_open && inline_review_allowed {
            ui.add_space(6.0_f32);
            let edit_id = ui.make_persistent_id(("delivery-return-note", reference));
            let has_focus = ui.memory(|m| m.has_focus(edit_id));
            let shortcut =
                egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
            let shortcut_send =
                has_focus && ui.input_mut(|i| i.consume_shortcut(&shortcut));
            ui.add(
                egui::TextEdit::multiline(&mut state.return_note)
                    .id(edit_id)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .margin(egui::Margin::symmetric(8, 6))
                    .hint_text("Note what should change before accepting…"),
            );
            ui.add_space(5.0_f32);
            let can_return =
                !view.busy && inline_review_allowed && !state.return_note.trim().is_empty();
            let mut do_return = shortcut_send && can_return;
            ui.horizontal(|ui| {
                if compact_action_button(ui, "Send return", CORAL, can_return).clicked() {
                    do_return = true;
                }
                if secondary_link(ui, "Cancel").clicked() {
                    state.return_open = false;
                }
            });
            if do_return {
                actions.push(Action::ReviewDelivery {
                    delivery: reference.to_owned(),
                    brief: brief.to_owned(),
                    reject: true,
                    reason: state.return_note.trim().to_owned(),
                });
                state.return_note.clear();
                state.return_open = false;
            }
        }

        hairline_divider(ui);
        if secondary_link(ui, "Delivery desk & previews ↗").clicked() {
            actions.push(Action::OpenTool(Tool::Delivery));
        }
    });

    // Files & Artifacts ({count})
    section_with_meta(ui, &format!("Files & artifacts ({})", d.artifacts.len()), None);
    if d.artifacts.is_empty() {
        ui.label(RichText::new("No artifacts attached.").size(12.0_f32).color(p.muted));
    } else {
        editorial_card(ui, None, |ui| {
            for (idx, artifact) in d.artifacts.iter().enumerate() {
                if idx > 0 {
                    hairline_divider(ui);
                }
                let badge = non_empty(artifact.badge).unwrap_or("FILE");
                let badge_col =
                    Color32::from_rgb(artifact.color[0], artifact.color[1], artifact.color[2]);
                let name = non_empty(&artifact.name)
                    .or_else(|| non_empty(&artifact.path))
                    .unwrap_or(&artifact.reference);
                let hover_path = non_empty(&artifact.path).unwrap_or(&artifact.reference);

                if artifact_row(ui, badge, badge_col, name, hover_path).clicked() {
                    actions.push(Action::OpenResource(artifact.reference.clone()));
                }
            }
        });
    }

    // Supported Use (if non-empty)
    if let Some(su) = non_empty(&d.supported_use) {
        section(ui, "Supported use");
        editorial_card(ui, None, |ui| {
            ui.add(
                egui::Label::new(RichText::new(su).size(12.5_f32).color(p.text))
                    .wrap()
                    .selectable(true),
            );
        });
    }

    // Remaining Items
    if !d.remaining.is_empty() {
        section_with_meta(ui, "Remaining", Some(&format!("{}", d.remaining.len())));
        editorial_card(ui, None, |ui| {
            for item in &d.remaining {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("• {item}"))
                            .size(12.5_f32)
                            .color(p.muted),
                    )
                    .wrap(),
                );
            }
        });
    }

    // Delivery Timeline
    section(ui, "Timeline");
    timeline_for_node(ui, view, state, &Node::Delivery(reference.to_owned()), focus, 25);
}

fn artifact_row(
    ui: &mut Ui,
    badge: &str,
    badge_color: Color32,
    name: &str,
    hover_path: &str,
) -> egui::Response {
    let p = theme::palette(ui);
    let dark = palette_is_dark(p);
    let row_w = ui.available_width().max(80.0_f32);
    let row_h = 26.0_f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
    let resp = resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hover_path);
    let hovered = resp.hovered() || resp.has_focus();
    let painter = ui.painter();

    if hovered {
        painter.rect_filled(rect, 5, p.hover);
    }

    // Fixed-width colored format badge pill (WCAG AA ink_on)
    let badge_w = 42.0_f32;
    let badge_h = 18.0_f32;
    let badge_rect = egui::Rect::from_min_size(
        pos2(rect.left() + 3.0_f32, rect.center().y - badge_h * 0.5_f32),
        vec2(badge_w, badge_h),
    );
    let fill = dual_wash(p, dark, badge_color);
    let ink = p.ink_on(badge_color, fill);
    painter.rect(
        badge_rect,
        4,
        fill,
        Stroke::new(0.75_f32, dual_border(p, dark, badge_color)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        badge,
        FontId::monospace(9.5_f32),
        ink,
    );

    // Truncated file name
    let name_x = badge_rect.right() + 8.0_f32;
    let right_pad = 20.0_f32;
    let max_name_w = (rect.right() - name_x - right_pad).max(24.0_f32);
    let galley = egui::WidgetText::from(
        RichText::new(name).size(12.5_f32).color(p.text),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        max_name_w,
        egui::FontSelection::Default,
    );
    painter.galley(
        pos2(name_x, rect.center().y - galley.size().y * 0.5_f32),
        galley,
        p.text,
    );

    // Subtle open glyph
    painter.text(
        pos2(rect.right() - 8.0_f32, rect.center().y),
        egui::Align2::CENTER_CENTER,
        "↗",
        FontId::proportional(11.5_f32),
        if hovered { p.text } else { p.muted },
    );

    resp
}

// ---------------------------------------------------------------------------
// 6. Focus::Event(seq) — Full Event / Message Reader
// ---------------------------------------------------------------------------

fn event(
    ui: &mut Ui,
    view: &View,
    seq: i64,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(e) = model.entry(seq) else {
        heading(ui, "Event", None, None, &format!("#{seq}"), focus, true);
        ui.weak("Event not found in timeline.");
        return;
    };
    let p = theme::palette(ui);

    let kind_label = humanize_token(&e.kind);
    let eyebrow = if kind_label.is_empty() {
        format!("Event #{seq}")
    } else {
        format!("Event #{seq} · {kind_label}")
    };
    let title = match (non_empty(model.label(&e.actor)), e.created > 0) {
        (Some(actor), true) => format!("{actor} at {} UTC", clock(e.created)),
        (Some(actor), false) => actor.to_owned(),
        (None, true) => format!("{} UTC", clock(e.created)),
        (None, false) => format!("Event #{seq}"),
    };
    heading(
        ui,
        &eyebrow,
        None,
        None,
        &title,
        focus,
        true,
    );

    // Actor → Target and Work chips
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
        if model.persona(&e.actor).is_some() {
            persona_chip(ui, view, &e.actor, focus);
        } else {
            status_pill(ui, model.label(&e.actor), p.muted, false);
        }
        if !e.target.is_empty() && e.target != e.actor {
            ui.label(RichText::new("→").size(12.0_f32).color(p.muted));
            if model.persona(&e.target).is_some() {
                persona_chip(ui, view, &e.target, focus);
            } else {
                status_pill(ui, model.label(&e.target), p.muted, false);
            }
        }
        if !e.work.is_empty() {
            work_chip(ui, model, &e.work, focus);
        }
    });

    section(ui, "Event excerpt");
    editorial_card(ui, None, |ui| {
        let body = non_empty(&e.full_text).unwrap_or(&e.summary);
        ui.add(
            egui::Label::new(RichText::new(body).size(13.0_f32).color(p.text))
                .wrap()
                .selectable(true),
        );
    });

    // Linked delivery / outcome cards
    let has_links = e
        .links
        .iter()
        .any(|l| matches!(l, Node::Delivery(_) | Node::Outcome(_)));
    if has_links {
        section(ui, "Linked");
        for link in &e.links {
            match link {
                Node::Delivery(r) => delivery_card(ui, view, r, focus),
                Node::Outcome(r) => outcome_row(ui, view, r, focus, true, false),
                _ => {}
            }
        }
    }

    // Quick navigation buttons
    ui.add_space(10.0_f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0_f32, 4.0_f32);
        if model.persona(&e.actor).is_some() {
            let label = format!("Focus {}", model.label(&e.actor));
            if compact_action_button(ui, &label, view.color(&e.actor), true).clicked() {
                *focus = Focus::Persona(e.actor.clone());
            }
        }
        let activity_label = if matches!(e.kind.as_str(), "message" | "reply" | "user_message") {
            "Read original in Activity ↗"
        } else {
            "Activity board ↗"
        };
        if !e.work.is_empty() && secondary_link(ui, activity_label).clicked() {
            actions.push(Action::OpenTool(Tool::Activity));
        }
    });
}

// ---------------------------------------------------------------------------
// 7. Focus::Request(ref) — Direct Human Request Responder
// ---------------------------------------------------------------------------

fn request(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    reference: &str,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let model = view.model;
    let Some(n) = model.need(reference) else {
        heading(ui, "Needs you · Request", Some(theme::palette(ui).amber), None, reference, focus, true);
        ui.weak("This request is no longer open.");
        return;
    };
    let p = theme::palette(ui);

    // Reset transient reply draft when switching requests
    if state.request_ref != reference {
        state.request_ref = reference.to_owned();
        state.request_reply.clear();
    }

    heading(
        ui,
        "Needs you · Request",
        Some(p.amber),
        None,
        &n.title,
        focus,
        true,
    );

    // Persona & Work chips
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0_f32, 4.0_f32);
        if let Some(pid) = &n.persona {
            if model.persona(pid).is_some() {
                persona_chip(ui, view, pid, focus);
            }
        }
        if let Some(wid) = &n.work {
            work_chip(ui, model, wid, focus);
        }
    });

    if !n.detail.trim().is_empty() {
        section(ui, "Details");
        editorial_card(ui, Some(p.amber), |ui| {
            ui.add(
                egui::Label::new(RichText::new(&n.detail).size(13.0_f32).color(p.text))
                    .wrap()
                    .selectable(true),
            );
        });
    }

    // Direct Inline Reply Composer
    section(ui, "Your reply");
    editorial_card(ui, None, |ui| {
        let edit_id = ui.make_persistent_id(("request-reply", reference));
        let has_focus = ui.memory(|m| m.has_focus(edit_id));
        let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::Enter);
        let shortcut_send = has_focus && ui.input_mut(|i| i.consume_shortcut(&shortcut));

        ui.add(
            egui::TextEdit::multiline(&mut state.request_reply)
                .id(edit_id)
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(8, 6))
                .hint_text("Write your response to unblock the team…"),
        );
        ui.add_space(6.0_f32);

        let can_send = !view.busy && !state.request_reply.trim().is_empty();
        let mut do_send = shortcut_send && can_send;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0_f32, 4.0_f32);
            if ui.add_enabled(can_send, theme::primary("Send reply")).clicked() {
                do_send = true;
            }
            if secondary_link(ui, "Full request options ↗").clicked() {
                actions.push(Action::OpenTool(Tool::Inbox));
            }
        });

        if do_send {
            let note = state.request_reply.trim().to_owned();
            actions.push(Action::RespondRequest {
                request: reference.to_owned(),
                note,
            });
            state.request_reply.clear();
        }
    });
}
