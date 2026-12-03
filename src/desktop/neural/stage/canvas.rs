//! Connected Living Stage Canvas: a calm architectural drafting surface where
//! personas (with left-gutter peer collaboration arcs) flow via live cubic
//! Bézier strands into shared Work & Outcomes cards and onward into the
//! Deliverables stream. Selecting or hovering any node lights up its entire
//! connected lineage while gently softening the rest.
use super::super::{widgets, TEAL};
use super::{
    clock,
    model::{clip, DeliveryNode, EdgeKind, Node, NowState, OutcomeNode, PersonaNow, WorkNode},
    state_color,
    stream::{self, StreamMonitorState},
    Action, Actions, Focus, View,
};
use crate::desktop::{design, theme};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Margin, Pos2, Rect,
    RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, UiBuilder, Vec2,
    WidgetText,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const CORAL_ISSUE: Color32 = Color32::from_rgb(237, 133, 130);
const HEADER_H: f32 = 22.0_f32;
const HEADER_GAP: f32 = 8.0_f32;
const DOT_SPACING: f32 = 28.0_f32;
const SIGIL_SIZE: f32 = 48.0_f32;
const PERSONA_MIN_H: f32 = 106.0_f32;
const DELIVERY_CARD_H: f32 = 102.0_f32;
const PEER_PILL_MIN_DY: f32 = 19.0_f32;
const MAX_OUTCOME_ROWS: usize = 6;
const MAX_PEER_PILLS: usize = 6;
const MAX_FORMAT_PILLS: usize = 4;

#[derive(Clone, Copy)]
struct DeliveryCardMetrics {
    card_h: f32,
    header_h: f32,
    title_h: f32,
    footer_h: f32,
}

impl DeliveryCardMetrics {
    fn compute(ui: &Ui) -> Self {
        let body_line = ui
            .ctx()
            .fonts_mut(|f| f.row_height(&FontId::proportional(12.5_f32)))
            .max(15.0_f32);
        let small_line = ui
            .ctx()
            .fonts_mut(|f| f.row_height(&FontId::proportional(11.5_f32)))
            .max(14.0_f32);
        let header_h = (small_line + 7.0_f32).max(22.0_f32);
        let title_h = (body_line * 2.0_f32 + 4.0_f32).max(36.0_f32);
        let footer_h = (small_line + 6.0_f32).max(22.0_f32);
        // 7px top + 7px bottom padding + inter-row breathing room
        let card_h = (14.0_f32 + header_h + 3.0_f32 + title_h + 4.0_f32 + footer_h)
            .ceil()
            .max(DELIVERY_CARD_H);
        Self {
            card_h,
            header_h,
            title_h,
            footer_h,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DeliveryFilter {
    #[default]
    All,
    Verified,
    Issues,
    Unreviewed,
}

#[derive(Default)]
pub(crate) struct State {
    pub delivery_filter: DeliveryFilter,
    hovered: Option<Node>,
    last_delivery_scroll_key: (Focus, DeliveryFilter, Option<String>),
}

struct LayoutMetrics {
    stage: Rect,
    header: Rect,
    body_clip: Rect,
    gutter_x0: f32,
    col1: Rect,
    col2: Rect,
    col3: Rect,
}

impl LayoutMetrics {
    fn compute(stage: Rect) -> Self {
        let avail_w = stage.width().max(320.0_f32);
        let gutter_w = if avail_w >= 760.0_f32 { 40.0_f32 } else { 28.0_f32 };
        let gap1_w = if avail_w >= 800.0_f32 { 38.0_f32 } else { 24.0_f32 };
        let gap2_w = if avail_w >= 800.0_f32 { 34.0_f32 } else { 22.0_f32 };
        let cols_w = (avail_w - gutter_w - gap1_w - gap2_w).max(240.0_f32);
        let col1_w = (cols_w * 0.38_f32).max(80.0_f32);
        let col2_w = (cols_w * 0.28_f32).max(80.0_f32);
        let col3_w = (cols_w - col1_w - col2_w).max(80.0_f32);

        let gutter_x0 = stage.left();
        let col1_x0 = gutter_x0 + gutter_w;
        let col1_x1 = col1_x0 + col1_w;
        let col2_x0 = col1_x1 + gap1_w;
        let col2_x1 = col2_x0 + col2_w;
        let col3_x0 = col2_x1 + gap2_w;
        let col3_x1 = col3_x0 + col3_w;

        let header_right = stage.right().max(stage.left() + 1.0_f32);
        let header = Rect::from_min_max(
            pos2(stage.left(), stage.top()),
            pos2(header_right, stage.top() + HEADER_H),
        );
        let body_top = header.bottom() + HEADER_GAP;
        let body_bottom = stage.bottom().max(body_top + 64.0_f32);
        let body_clip = Rect::from_min_max(
            pos2(stage.left(), body_top),
            pos2(header_right, body_bottom),
        );

        Self {
            stage,
            header,
            body_clip,
            gutter_x0,
            col1: Rect::from_min_max(pos2(col1_x0, body_top), pos2(col1_x1, body_bottom)),
            col2: Rect::from_min_max(pos2(col2_x0, body_top), pos2(col2_x1, body_bottom)),
            col3: Rect::from_min_max(pos2(col3_x0, body_top), pos2(col3_x1, body_bottom)),
        }
    }
}

/// Paint the Connected Living Stage into the central panel.
pub(super) fn show(
    ui: &mut Ui,
    view: &View,
    state: &mut State,
    stream: &StreamMonitorState,
    focus: &mut Focus,
    actions: &mut Actions,
) {
    let p = theme::palette(ui);
    let dark = widgets::palette_is_dark(p);
    let model = view.model;

    if *focus != Focus::None
        && !ui.ctx().wants_keyboard_input()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.ctx().memory(|m| m.top_modal_layer().is_none())
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        *focus = Focus::None;
    }

    let stage_rect = ui.available_rect_before_wrap();
    paint_dot_grid(ui.painter(), stage_rect, p, dark);

    if model.personas.is_empty() {
        paint_empty_workspace(ui, stage_rect, p, dark, actions);
        ui.expand_to_include_rect(stage_rect);
        return;
    }

    let scoped_works: Vec<&WorkNode> = match view.scope_work {
        Some(wid) => model.works.iter().filter(|w| w.id == wid).collect(),
        None => model.works.iter().collect(),
    };
    let scoped_deliveries: Vec<&DeliveryNode> = match view.scope_work {
        Some(wid) => model.deliveries.iter().filter(|d| d.work == wid).collect(),
        None => model.deliveries.iter().collect(),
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

    // Only animate when at least one persona is live or settling (strict 0.0 Hz when idle).
    let ui_now = ui.ctx().input(|i| i.time);
    let any_live = scoped_personas.iter().any(|person| person.state.is_live());
    let animating = any_live || stream.is_animating(model, ui_now);
    let time = if animating {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        ui_now
    } else {
        0.0_f64
    };

    let layout = LayoutMetrics::compute(stage_rect);
    let has_focus = *focus != Focus::None;
    let active_lit = resolve_active_lit(view, focus, state.hovered.as_ref());

    paint_micro_header(ui, view, &layout, focus, actions, p, dark);

    let mut next_hovered: Option<Node> = None;
    let mut persona_order: Vec<(String, Rect)> = Vec::new();
    let mut persona_rects: BTreeMap<String, Rect> = BTreeMap::new();
    let mut work_rects: BTreeMap<String, Rect> = BTreeMap::new();
    let mut delivery_rects: Vec<(String, String, String, Rect)> = Vec::new();

    // Column 1: Persona Living Cards
    ui.scope_builder(
        UiBuilder::new()
            .id_salt("stage-col1-personas")
            .max_rect(layout.col1)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            paint_personas_column(
                ui,
                view,
                stream,
                &scoped_personas,
                layout.col1,
                &active_lit,
                has_focus,
                state.hovered.as_ref(),
                time,
                focus,
                actions,
                &mut next_hovered,
                &mut persona_order,
                &mut persona_rects,
                p,
                dark,
            );
        },
    );

    // Column 2: Shared Work & Outcomes Cards
    ui.scope_builder(
        UiBuilder::new()
            .id_salt("stage-col2-works")
            .max_rect(layout.col2)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            paint_works_column(
                ui,
                view,
                &scoped_works,
                layout.col2,
                &active_lit,
                has_focus,
                state.hovered.as_ref(),
                time,
                focus,
                actions,
                &mut next_hovered,
                &mut work_rects,
                p,
                dark,
            );
        },
    );

    // Column 3: Deliverables Stream
    ui.scope_builder(
        UiBuilder::new()
            .id_salt("stage-col3-deliveries")
            .max_rect(layout.col3)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            paint_deliveries_column(
                ui,
                view,
                &scoped_deliveries,
                scoped_personas.len(),
                layout.col3,
                state,
                &active_lit,
                has_focus,
                focus,
                &mut next_hovered,
                &mut delivery_rects,
                p,
                dark,
            );
        },
    );

    // Live Cubic Bézier Connection Layer + Left-Gutter Peer Collaboration Arcs
    let conn_painter = ui.painter().with_clip_rect(layout.body_clip);
    paint_peer_arcs(
        ui,
        &conn_painter,
        view,
        &layout,
        &persona_order,
        &active_lit,
        time,
        animating,
        focus,
        p,
        dark,
    );
    paint_persona_work_strands(
        &conn_painter,
        view,
        &scoped_personas,
        &persona_rects,
        &work_rects,
        &active_lit,
        focus,
        time,
        p,
        dark,
    );
    paint_work_delivery_strands(
        &conn_painter,
        view,
        &work_rects,
        &delivery_rects,
        &active_lit,
        p,
        dark,
    );
    paint_anchor_ports(
        &conn_painter,
        view,
        &persona_rects,
        &work_rects,
        &delivery_rects,
        &active_lit,
        p,
        dark,
    );

    if next_hovered != state.hovered {
        state.hovered = next_hovered;
        ui.ctx().request_repaint();
    }
    ui.expand_to_include_rect(layout.stage);
}

fn resolve_active_lit(view: &View, focus: &Focus, hovered: Option<&Node>) -> BTreeSet<Node> {
    if *focus != Focus::None {
        view.lit(focus)
    } else if let Some(node) = hovered {
        view.model.neighbors(node)
    } else {
        BTreeSet::new()
    }
}

fn node_opacity(dark: bool, node: &Node, active_lit: &BTreeSet<Node>, has_focus: bool) -> f32 {
    if active_lit.is_empty() || active_lit.contains(node) {
        1.0_f32
    } else if has_focus {
        if dark { 0.38_f32 } else { 0.52_f32 }
    } else if dark {
        0.62_f32
    } else {
        0.72_f32
    }
}

fn paint_dot_grid(painter: &egui::Painter, rect: Rect, p: theme::Palette, dark: bool) {
    if !rect.is_finite() || rect.width() <= 0.0_f32 || rect.height() <= 0.0_f32 {
        return;
    }
    let cols = ((rect.width() / DOT_SPACING).ceil() as usize).min(512);
    let rows = ((rect.height() / DOT_SPACING).ceil() as usize).min(512);
    let total = cols.saturating_mul(rows);
    if total == 0 {
        return;
    }
    let dot_col = p.muted.gamma_multiply(if dark { 0.07_f32 } else { 0.08_f32 });
    let half = 0.9_f32;
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices(total * 4);
    mesh.reserve_triangles(total * 2);
    let mut y = rect.top() + DOT_SPACING * 0.5_f32;
    let mut row = 0usize;
    while y < rect.bottom() && row < 512 {
        let mut x = rect.left() + DOT_SPACING * 0.5_f32;
        let mut col = 0usize;
        while x < rect.right() && col < 512 {
            mesh.add_colored_rect(
                Rect::from_min_max(pos2(x - half, y - half), pos2(x + half, y + half)),
                dot_col,
            );
            x += DOT_SPACING;
            col += 1;
        }
        y += DOT_SPACING;
        row += 1;
    }
    if !mesh.is_empty() {
        painter.with_clip_rect(rect).add(Shape::mesh(mesh));
    }
}

fn paint_empty_workspace(
    ui: &mut Ui,
    stage_rect: Rect,
    p: theme::Palette,
    dark: bool,
    actions: &mut Actions,
) {
    let card_w = stage_rect.width().min(420.0_f32).max(240.0_f32);
    let height_id = ui.id().with(("stage-empty-workspace-h", card_w as i32));
    let prev_h = ui
        .ctx()
        .data(|d| d.get_temp::<f32>(height_id))
        .unwrap_or(176.0_f32);
    let top_pad = ((stage_rect.height() - prev_h) * 0.5_f32).max(0.0_f32);
    let left_pad = ((stage_rect.width() - card_w) * 0.5_f32).max(0.0_f32);
    let card_rect = Rect::from_min_max(
        pos2(stage_rect.left() + left_pad, stage_rect.top() + top_pad),
        pos2(
            stage_rect.left() + left_pad + card_w,
            stage_rect
                .bottom()
                .max(stage_rect.top() + top_pad + 1.0_f32),
        ),
    );
    let inner_w = (card_w - 48.0_f32).max(160.0_f32);
    let card = ui.scope_builder(
        UiBuilder::new()
            .id_salt("stage-empty-workspace")
            .max_rect(card_rect)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            egui::Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(CornerRadius::same(12))
                .shadow(widgets::folio_shadow(dark))
                .inner_margin(Margin::symmetric(24, 20))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("LIVING STAGE")
                                .monospace()
                                .size(10.0_f32)
                                .extra_letter_spacing(1.2_f32)
                                .color(p.muted),
                        );
                        ui.add_space(4.0_f32);
                        ui.label(
                            RichText::new("No personas yet")
                                .size(19.0_f32)
                                .strong()
                                .color(p.text),
                        );
                        ui.add_space(4.0_f32);
                        ui.add(
                            egui::Label::new(
                                RichText::new("Create a persona, then give it a brief to see work and deliverables flow here.")
                                    .size(12.5_f32)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(12.0_f32);
                        let btn_pad_x = ui.spacing().button_padding.x * 2.0_f32 + 2.0_f32;
                        let btn_gap = 8.0_f32;
                        let persona_w = (WidgetText::from(RichText::new("+ Persona").strong())
                            .into_galley(
                                ui,
                                Some(TextWrapMode::Extend),
                                f32::INFINITY,
                                TextStyle::Button,
                            )
                            .size()
                            .x
                            + btn_pad_x)
                            .ceil();
                        let brief_w = (WidgetText::from("+ Brief")
                            .into_galley(
                                ui,
                                Some(TextWrapMode::Extend),
                                f32::INFINITY,
                                TextStyle::Button,
                            )
                            .size()
                            .x
                            + btn_pad_x)
                            .ceil();
                        let row_w = persona_w + btn_gap + brief_w;
                        let row_h = ui.spacing().interact_size.y;
                        ui.allocate_ui_with_layout(
                            vec2(row_w.min(inner_w), row_h),
                            egui::Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = btn_gap;
                                if ui
                                    .add_sized([persona_w, row_h], theme::primary("+ Persona"))
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    actions.push(Action::NewPersona);
                                }
                                if ui
                                    .add_sized(
                                        [brief_w, row_h],
                                        egui::Button::new("+ Brief")
                                            .wrap_mode(TextWrapMode::Extend),
                                    )
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    actions.push(Action::NewBrief);
                                }
                            },
                        );
                    });
                })
        },
    );
    let actual_h = card.inner.response.rect.height();
    if actual_h.is_finite() && (actual_h - prev_h).abs() > 1.0_f32 {
        ui.ctx().data_mut(|d| d.insert_temp(height_id, actual_h));
        ui.ctx().request_repaint();
    }
}

fn paint_micro_header(
    ui: &mut Ui,
    view: &View,
    layout: &LayoutMetrics,
    focus: &mut Focus,
    actions: &mut Actions,
    p: theme::Palette,
    dark: bool,
) {
    let cy = layout.header.center().y;

    // Right-aligned calm control pills first, adapting label length so "03 DELIVERABLES" stays visible.
    let mut right_x = layout.header.right();
    let narrow_col3 = layout.col3.width() < 260.0_f32;
    let very_narrow_col3 = layout.col3.width() < 195.0_f32;
    if *focus != Focus::None {
        let esc_label = if very_narrow_col3 || (narrow_col3 && view.scope_work.is_some()) {
            "Esc ×"
        } else {
            "Esc · show all"
        };
        if let Some(res) = paint_header_pill(
            ui,
            right_x,
            cy,
            esc_label,
            p.accent,
            "Clear focus and reveal the full Stage (Esc)",
            "stage-clear-focus",
            p,
            dark,
        ) {
            if res.clicked {
                *focus = Focus::None;
            }
            right_x = res.rect.left() - 6.0_f32;
        }
    }
    if let Some(wid) = view.scope_work {
        let label = if very_narrow_col3 {
            "Scope ×".to_owned()
        } else if narrow_col3 {
            format!("{} ×", clip(view.model.work_title(wid), 10))
        } else {
            format!("Scope: {} ×", clip(view.model.work_title(wid), 20))
        };
        if let Some(res) = paint_header_pill(
            ui,
            right_x,
            cy,
            &label,
            TEAL,
            "Clear work filter and show all work",
            "stage-clear-scope",
            p,
            dark,
        ) {
            if res.clicked {
                actions.push(Action::SetScope(None));
            }
            right_x = res.rect.left() - 6.0_f32;
        }
    }

    let painter = ui.painter().with_clip_rect(layout.header);
    let eyebrow_font = FontId::monospace(10.0_f32);
    let col3_avail = (right_x - layout.col3.left() - 6.0_f32).max(28.0_f32);
    let col3_label_max = col3_avail.min((layout.col3.width() - 4.0_f32).max(28.0_f32));
    let col3_text = if col3_label_max >= 104.0_f32 {
        "03 DELIVERABLES"
    } else if col3_label_max >= 56.0_f32 {
        "03 DELIV"
    } else {
        "03"
    };
    let eyebrows = [
        (layout.col1.left(), (layout.col1.width() - 8.0_f32).max(40.0_f32), "01 PERSONAS · DOING NOW"),
        (layout.col2.left(), (layout.col2.width() - 8.0_f32).max(40.0_f32), "02 WORK & OUTCOMES"),
        (layout.col3.left(), col3_label_max, col3_text),
    ];
    for (x, max_w, text) in eyebrows {
        let rich = RichText::new(text)
            .font(eyebrow_font.clone())
            .color(p.muted)
            .extra_letter_spacing(1.2_f32);
        let galley = WidgetText::from(rich).into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            max_w,
            TextStyle::Small,
        );
        let gh = galley.size().y;
        painter.galley(pos2(x, cy - gh * 0.5_f32), galley, p.muted);
    }

    // Subtle calibration rule beneath the micro-header
    ui.painter().hline(
        layout.col1.left()..=layout.header.right(),
        layout.header.bottom() + 2.0_f32,
        Stroke::new(0.75_f32, p.hairline.gamma_multiply(if dark { 0.7_f32 } else { 0.85_f32 })),
    );
}

struct PillResult {
    rect: Rect,
    clicked: bool,
}

#[allow(clippy::too_many_arguments)]
fn paint_header_pill(
    ui: &mut Ui,
    right_edge: f32,
    cy: f32,
    label: &str,
    tone: Color32,
    tip: &str,
    id_salt: &str,
    p: theme::Palette,
    dark: bool,
) -> Option<PillResult> {
    let galley = WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(10.0_f32)
            .extra_letter_spacing(0.3_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let pill_w = galley.size().x + 14.0_f32;
    let pill_h = (galley.size().y + 5.0_f32).clamp(18.0_f32, HEADER_H);
    let rect = Rect::from_min_size(pos2(right_edge - pill_w, cy - pill_h * 0.5_f32), vec2(pill_w, pill_h));
    if rect.left() < ui.clip_rect().left() {
        return None;
    }
    let resp = ui
        .interact(rect, ui.id().with(id_salt), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    let fill = if resp.hovered() {
        p.panel.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(0.85_f32, ink.gamma_multiply(if resp.hovered() { 0.78_f32 } else { 0.42_f32 })),
        StrokeKind::Inside,
    );
    let gsz = galley.size();
    painter.galley(
        pos2(rect.center().x - gsz.x * 0.5_f32, rect.center().y - gsz.y * 0.5_f32),
        galley,
        ink,
    );
    Some(PillResult { rect, clicked: resp.clicked() })
}

#[allow(clippy::too_many_arguments)]
fn paint_personas_column(
    ui: &mut Ui,
    view: &View,
    stream: &StreamMonitorState,
    personas: &[&PersonaNow],
    col_rect: Rect,
    active_lit: &BTreeSet<Node>,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    focus: &mut Focus,
    actions: &mut Actions,
    next_hovered: &mut Option<Node>,
    persona_order: &mut Vec<(String, Rect)>,
    persona_rects: &mut BTreeMap<String, Rect>,
    p: theme::Palette,
    dark: bool,
) {
    if personas.is_empty() {
        ui.add_space(16.0_f32);
        ui.label(RichText::new("No personas in this work scope.").size(12.5_f32).color(p.muted));
        if view.scope_work.is_some()
            && ui
                .small_button("Show all work")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
        {
            actions.push(Action::SetScope(None));
        }
        return;
    }

    let card_w = (col_rect.width() - 8.0_f32).max(80.0_f32);
    egui::ScrollArea::vertical()
        .id_salt("stage-personas")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(card_w);
            ui.spacing_mut().item_spacing.y = 10.0_f32;
            for person in personas {
                let card_rect = paint_persona_card(
                    ui,
                    view,
                    stream,
                    person,
                    card_w,
                    active_lit,
                    has_focus,
                    hovered_node,
                    time,
                    focus,
                    next_hovered,
                    p,
                    dark,
                );
                if card_rect.center().y >= col_rect.top() - 2.0_f32
                    && card_rect.center().y <= col_rect.bottom() + 2.0_f32
                {
                    persona_order.push((person.id.clone(), card_rect));
                    persona_rects.insert(person.id.clone(), card_rect);
                }
            }
            ui.add_space(8.0_f32);
        });
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_card(
    ui: &mut Ui,
    view: &View,
    stream: &StreamMonitorState,
    person: &PersonaNow,
    card_w: f32,
    active_lit: &BTreeSet<Node>,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let node = Node::Persona(person.id.clone());
    let selected = *focus == Focus::Persona(person.id.clone());
    let hovered = hovered_node == Some(&node);
    let is_lit = active_lit.contains(&node);
    let alpha = node_opacity(dark, &node, active_lit, has_focus);
    let persona_col = view.color(&person.id);
    let state_tone = state_color(person.state, p);

    let fill = if selected {
        p.panel.lerp_to_gamma(persona_col, if dark { 0.14_f32 } else { 0.08_f32 })
    } else if hovered {
        p.panel.lerp_to_gamma(p.hover, if dark { 0.60_f32 } else { 0.45_f32 })
    } else if person.state.is_live() {
        p.panel.lerp_to_gamma(TEAL, if dark { 0.055_f32 } else { 0.035_f32 })
    } else {
        p.panel
    };

    let (base_border, elevated_ring) = if selected {
        let col = p.ink_on(persona_col, fill);
        (col, Some(Stroke::new(1.5_f32, col)))
    } else if hovered {
        let col = p.ink_on(persona_col, fill);
        (
            p.border.lerp_to_gamma(col, 0.55_f32),
            Some(Stroke::new(1.5_f32, col.gamma_multiply(0.82_f32))),
        )
    } else if person.state.is_live() {
        let col = p.border.lerp_to_gamma(p.ink(TEAL), if dark { 0.65_f32 } else { 0.55_f32 });
        (col, Some(Stroke::new(1.25_f32, col)))
    } else if is_lit && !active_lit.is_empty() {
        let col = widgets::dual_border(p, dark, persona_col);
        (col, Some(Stroke::new(1.25_f32, col)))
    } else {
        (p.border, None)
    };

    let mut card_rect = Rect::NOTHING;
    ui.scope(|ui| {
        if alpha < 0.99_f32 {
            ui.multiply_opacity(alpha);
        }
        let inner_margin = Margin { left: 13, right: 12, top: 10, bottom: 10 };
        let inner_w = (card_w - f32::from(inner_margin.left + inner_margin.right) - 2.0_f32).max(60.0_f32);
        let content_w = (inner_w - SIGIL_SIZE - 11.0_f32).max(48.0_f32);
        let corner = CornerRadius::same(10);

        let frame_resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, base_border))
            .corner_radius(corner)
            .shadow(widgets::folio_shadow(dark))
            .inner_margin(inner_margin)
            .show(ui, |ui| {
                ui.set_width(inner_w);
                ui.set_min_width(inner_w);
                ui.set_min_height((PERSONA_MIN_H - f32::from(inner_margin.top + inner_margin.bottom)).max(64.0_f32));
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 11.0_f32;

                    // Astrolabe Sigil (48px) — persona_sigil renders its own calm breathing halo when live.
                    ui.vertical(|ui| {
                        ui.add_space(4.0_f32);
                        let (sigil_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(SIGIL_SIZE), Sense::hover());
                        view.paint_sigil(ui, sigil_rect, &person.id);
                    });

                    // Right content stack (desired height 0.0 so card grows naturally inside ScrollArea)
                    ui.allocate_ui_with_layout(
                        vec2(content_w, 0.0_f32),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(content_w);
                            ui.spacing_mut().item_spacing.y = 4.0_f32;

                            // Row 1: Name · Epoch · Unified Status Pill · subtle turn/folio counter
                            paint_persona_header(ui, person, content_w, state_tone, p, dark);

                            // Row 2: Live streaming snippet (with phosphor caret) OR Hero "Doing Now" body
                            let live_draft = person
                                .state
                                .is_live()
                                .then(|| person.live_draft.as_deref())
                                .flatten()
                                .filter(|t| !t.trim().is_empty());
                            if let Some(draft_text) = live_draft {
                                stream::paint_live_snippet_line(
                                    ui,
                                    draft_text,
                                    persona_col,
                                    time,
                                    content_w,
                                    p,
                                    dark,
                                );
                            } else {
                                let doing_src = if !person.doing.trim().is_empty() {
                                    person.doing.as_str()
                                } else {
                                    person.last_line.as_deref().unwrap_or("Quiet on the Stage")
                                };
                                let char_budget = (((content_w / 7.4_f32).floor() as usize).clamp(24, 68)) * 2;
                                let doing_text = clip(doing_src, char_budget);
                                let doing_col = match person.state {
                                    NowState::Thinking | NowState::Acting | NowState::Ready => p.text,
                                    NowState::Waiting | NowState::Invited | NowState::Paused => {
                                        p.text.lerp_to_gamma(p.muted, 0.24_f32)
                                    }
                                    NowState::Stopped | NowState::Idle => p.muted,
                                };
                                ui.add(
                                    egui::Label::new(RichText::new(doing_text).size(12.5_f32).color(doing_col))
                                        .wrap_mode(TextWrapMode::Wrap)
                                        .selectable(false),
                                );
                            }

                            // Inline live telemetry micro-bar: active tool/phase pill + 7-bar cadence sparkline + bytes/elapsed chip
                            if person.state.is_live() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0_f32;
                                    if let Some(tool) =
                                        person.tool.as_deref().filter(|t| !t.trim().is_empty())
                                    {
                                        paint_tool_pill(ui, &clip(tool, 24), TEAL, p, dark);
                                    } else if let Some(phase) = stream::MindPhase::from_persona(person)
                                    {
                                        paint_phase_micro_chip(ui, phase.label(), persona_col, p, dark);
                                    }
                                    stream::paint_micro_cadence_spark(
                                        ui,
                                        stream.trace(&person.id),
                                        person,
                                        persona_col,
                                        time,
                                        p,
                                        dark,
                                    );
                                    let elapsed = stream::format_elapsed(person.call_started_at);
                                    let telemetry = match (person.stream_bytes > 0, elapsed) {
                                        (true, Some(el)) => Some(format!(
                                            "{} · {el}",
                                            stream::format_bytes(person.stream_bytes)
                                        )),
                                        (true, None) => {
                                            Some(stream::format_bytes(person.stream_bytes))
                                        }
                                        (false, Some(el)) => Some(el),
                                        (false, None) => None,
                                    };
                                    if let Some(chip_text) = telemetry {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(chip_text)
                                                    .monospace()
                                                    .size(9.5_f32)
                                                    .color(p.ink_on(persona_col, fill)),
                                            )
                                            .truncate()
                                            .selectable(false),
                                        );
                                    }
                                });
                            } else if let Some(tool) =
                                person.tool.as_deref().filter(|t| !t.trim().is_empty())
                            {
                                paint_tool_pill(ui, &clip(tool, 34), TEAL, p, dark);
                            }

                            // Row 3: Connected footer line (Next · ... / last_line | counts)
                            paint_persona_footer(ui, person, content_w, p);
                        },
                    );
                });
            });

        card_rect = frame_resp.response.rect;

        // Subtle machined top catchlight in Graphite dark mode
        if dark {
            ui.painter().line_segment(
                [
                    pos2(card_rect.left() + 12.0_f32, card_rect.top() + 1.0_f32),
                    pos2(card_rect.right() - 12.0_f32, card_rect.top() + 1.0_f32),
                ],
                Stroke::new(1.0_f32, p.specular),
            );
        }

        if let Some(ring) = elevated_ring {
            ui.painter().rect_stroke(card_rect, corner, ring, StrokeKind::Inside);
        }

        // Left vertical accent spine (3px rounded bar)
        let spine_col = match person.state {
            NowState::Thinking | NowState::Acting => p.ink(TEAL),
            NowState::Ready => p.ink(theme::GREEN),
            NowState::Waiting | NowState::Invited => p.amber,
            NowState::Paused => p.ink(CORAL_ISSUE),
            NowState::Stopped | NowState::Idle => p.muted.gamma_multiply(0.45_f32),
        };
        let spine_inset = 10.0_f32.min(card_rect.height() * 0.25_f32);
        let spine_rect = Rect::from_min_max(
            pos2(card_rect.left() + 3.0_f32, card_rect.top() + spine_inset),
            pos2(card_rect.left() + 6.0_f32, card_rect.bottom() - spine_inset),
        );
        ui.painter().rect_filled(spine_rect, CornerRadius::same(2), spine_col);

        let resp = frame_resp
            .response
            .interact(Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.hovered() {
            *next_hovered = Some(node);
        }
        if resp.clicked() {
            if selected {
                *focus = Focus::None;
            } else {
                *focus = Focus::Persona(person.id.clone());
            }
        }
    });

    card_rect
}

fn paint_persona_header(
    ui: &mut Ui,
    person: &PersonaNow,
    content_w: f32,
    state_tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let status_word = person.state.label();
    let epoch_text = format!("E{}", person.epoch);

    let status_w = measure_status_pill_width(ui, status_word);
    let epoch_w = measure_pill_width(ui, &epoch_text, 9.5_f32, true);

    let counter = if person.turn > 0 {
        Some(format!("{}t", person.turn))
    } else if !person.deliveries.is_empty() {
        let n = person.deliveries.len();
        let verbose = if n == 1 { "1 folio".to_owned() } else { format!("{n} folios") };
        let verbose_w = WidgetText::from(RichText::new(&verbose).monospace().size(10.5_f32))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
            .size()
            .x
            + 6.0_f32;
        if content_w - status_w - epoch_w - verbose_w - 14.0_f32 >= 84.0_f32 {
            Some(verbose)
        } else {
            Some(format!("{n}f"))
        }
    } else {
        None
    };

    let counter_galley = counter.as_deref().and_then(|txt| {
        let galley = WidgetText::from(RichText::new(txt).monospace().size(10.5_f32).color(p.muted))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let cw = galley.size().x + 6.0_f32;
        (content_w - status_w - epoch_w - cw - 14.0_f32 >= 84.0_f32).then_some(galley)
    });
    let counter_w = counter_galley.as_ref().map_or(0.0_f32, |g| g.size().x + 6.0_f32);
    let name_max_w = (content_w - counter_w - status_w - epoch_w - 14.0_f32).max(40.0_f32);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0_f32;
        ui.add_sized(
            [name_max_w.min(measure_name_width(ui, &person.label)), 18.0_f32],
            egui::Label::new(RichText::new(&person.label).size(15.0_f32).strong().color(p.text))
                .truncate()
                .selectable(false)
                .halign(Align::Min),
        );

        // Epoch mono badge
        paint_epoch_badge(ui, &epoch_text, p);

        // Unified Live Status Pill with crisp vector state mark
        paint_status_pill(ui, person.state, state_tone, p, dark);

        if let Some(galley) = counter_galley {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let sz = galley.size();
                let (r, _) = ui.allocate_exact_size(vec2(sz.x, 18.0_f32), Sense::hover());
                ui.painter().galley(pos2(r.left(), r.center().y - sz.y * 0.5_f32), galley, p.muted);
            });
        }
    });
}

fn paint_persona_footer(ui: &mut Ui, person: &PersonaNow, content_w: f32, p: theme::Palette) {
    let out_n = person.outcomes.len();
    let del_n = person.deliveries.len();
    let counts = match (out_n, del_n) {
        (0, 0) => None,
        (o, 0) => Some(format!("{o} out")),
        (0, d) => Some(format!("{d} del")),
        (o, d) => Some(format!("{o} out · {d} del")),
    };

    let left_text = if let Some(next) = person.next_step.as_deref().filter(|s| !s.trim().is_empty()) {
        Some((true, next))
    } else {
        person.last_line.as_deref().filter(|s| !s.trim().is_empty()).map(|s| (false, s))
    };

    if left_text.is_none() && counts.is_none() {
        return;
    }

    ui.add_space(1.0_f32);
    let counts_galley = counts.as_deref().map(|txt| {
        WidgetText::from(RichText::new(txt).monospace().size(10.5_f32).color(p.muted))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
    });
    let right_w = counts_galley.as_ref().map_or(0.0_f32, |g| g.size().x + 4.0_f32);
    let left_w = if counts_galley.is_some() {
        (content_w - right_w - 8.0_f32).max(0.0_f32)
    } else {
        content_w
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0_f32;
        if let Some((is_next, body)) = left_text {
            if left_w >= 20.0_f32 {
                let line = if is_next {
                    format!("Next · {}", clip(body, 96))
                } else {
                    clip(body, 96)
                };
                ui.add_sized(
                    [left_w, 15.0_f32],
                    egui::Label::new(RichText::new(line).size(11.0_f32).color(p.muted))
                        .truncate()
                        .selectable(false)
                        .halign(Align::Min),
                );
            }
        }
        if let Some(galley) = counts_galley {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let sz = galley.size();
                let (r, _) = ui.allocate_exact_size(vec2(sz.x, 15.0_f32), Sense::hover());
                ui.painter().galley(pos2(r.left(), r.center().y - sz.y * 0.5_f32), galley, p.muted);
            });
        }
    });
}

fn measure_status_pill_width(ui: &Ui, label: &str) -> f32 {
    WidgetText::from(RichText::new(label).size(10.5_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
        .size()
        .x
        .ceil()
        + 23.0_f32
}

fn measure_name_width(ui: &Ui, label: &str) -> f32 {
    WidgetText::from(RichText::new(label).size(15.0_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Body)
        .size()
        .x
        .ceil()
        + 2.0_f32
}

fn measure_pill_width(ui: &Ui, label: &str, font_size: f32, mono: bool) -> f32 {
    let rt = if mono {
        RichText::new(label).monospace().size(font_size)
    } else {
        RichText::new(label).size(font_size).strong()
    };
    WidgetText::from(rt)
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
        .size()
        .x
        .ceil()
        + 12.0_f32
}

fn paint_epoch_badge(ui: &mut Ui, label: &str, p: theme::Palette) {
    let galley = WidgetText::from(RichText::new(label).monospace().size(9.5_f32).color(p.muted))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = galley.size();
    let (rect, _) = ui.allocate_exact_size(vec2(sz.x + 8.0_f32, (sz.y + 3.0_f32).max(16.0_f32)), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(4), p.field);
    ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(0.75_f32, p.hairline), StrokeKind::Inside);
    ui.painter().galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        p.muted,
    );
}

fn paint_status_pill(
    ui: &mut Ui,
    state: NowState,
    tone: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let fill = if tone == p.muted {
        p.field
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let galley = WidgetText::from(RichText::new(state.label()).size(10.5_f32).strong().color(ink))
        .into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (ui.available_width() - 20.0_f32).max(32.0_f32),
            TextStyle::Small,
        );
    let sz = galley.size();
    let mark_zone = 12.0_f32;
    let (rect, _) = ui.allocate_exact_size(
        vec2(sz.x + mark_zone + 11.0_f32, (sz.y + 4.0_f32).max(17.0_f32)),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(
            0.75_f32,
            ink.gamma_multiply(if tone == p.muted { 0.25_f32 } else { 0.36_f32 }),
        ),
        StrokeKind::Inside,
    );
    let c = pos2(rect.left() + 9.0_f32, rect.center().y);
    match state {
        NowState::Thinking | NowState::Acting | NowState::Ready => {
            painter.circle_filled(c, 2.8_f32, ink);
        }
        NowState::Waiting | NowState::Invited => {
            painter.circle_stroke(c, 2.8_f32, Stroke::new(1.0_f32, ink));
            painter.circle_filled(c, 1.3_f32, ink);
        }
        NowState::Paused => {
            let bw = 1.7_f32;
            let bh = 6.2_f32;
            let gap = 1.5_f32;
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x - (bw + gap) * 0.5_f32, c.y), vec2(bw, bh)),
                CornerRadius::same(1),
                ink,
            );
            painter.rect_filled(
                Rect::from_center_size(pos2(c.x + (bw + gap) * 0.5_f32, c.y), vec2(bw, bh)),
                CornerRadius::same(1),
                ink,
            );
        }
        NowState::Stopped | NowState::Idle => {
            painter.circle_stroke(c, 2.8_f32, Stroke::new(1.0_f32, ink));
        }
    }
    painter.galley(
        pos2(rect.left() + mark_zone + 4.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
}

fn paint_tool_pill(ui: &mut Ui, label: &str, tone: Color32, p: theme::Palette, dark: bool) {
    let fill = widgets::dual_wash(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let galley = WidgetText::from(RichText::new(label).monospace().size(10.0_f32).color(ink))
        .into_galley(
            ui,
            Some(TextWrapMode::Truncate),
            (ui.available_width() - 22.0_f32).max(40.0_f32),
            TextStyle::Small,
        );
    let sz = galley.size();
    let icon_zone = 13.0_f32;
    let (rect, _) = ui.allocate_exact_size(
        vec2(sz.x + icon_zone + 11.0_f32, (sz.y + 4.0_f32).max(17.0_f32)),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(0.75_f32, ink.gamma_multiply(0.36_f32)),
        StrokeKind::Inside,
    );
    // Crisp vector gear/sprocket mark (no Unicode ⚙ emoji).
    let c = pos2(rect.left() + 9.5_f32, rect.center().y);
    painter.circle_stroke(c, 2.4_f32, Stroke::new(1.1_f32, ink));
    for (dx, dy) in [(0.0_f32, -1.0_f32), (1.0_f32, 0.0_f32), (0.0_f32, 1.0_f32), (-1.0_f32, 0.0_f32)] {
        painter.line_segment(
            [pos2(c.x + dx * 2.5_f32, c.y + dy * 2.5_f32), pos2(c.x + dx * 4.0_f32, c.y + dy * 4.0_f32)],
            Stroke::new(1.1_f32, ink),
        );
    }
    painter.galley(
        pos2(rect.left() + icon_zone + 4.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
}

fn paint_phase_micro_chip(ui: &mut Ui, label: &str, tone: Color32, p: theme::Palette, dark: bool) {
    let fill = widgets::dual_wash(p, dark, tone);
    let ink = p.ink_on(tone, fill);
    let galley = WidgetText::from(RichText::new(label).monospace().size(9.5_f32).strong().color(ink))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = galley.size();
    let (rect, _) = ui.allocate_exact_size(
        vec2(sz.x + 12.0_f32, (sz.y + 4.0_f32).max(16.0_f32)),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(0.75_f32, ink.gamma_multiply(0.38_f32)),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_works_column(
    ui: &mut Ui,
    view: &View,
    works: &[&WorkNode],
    col_rect: Rect,
    active_lit: &BTreeSet<Node>,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    focus: &mut Focus,
    actions: &mut Actions,
    next_hovered: &mut Option<Node>,
    work_rects: &mut BTreeMap<String, Rect>,
    p: theme::Palette,
    dark: bool,
) {
    let card_w = (col_rect.width() - 8.0_f32).max(80.0_f32);
    if works.is_empty() {
        ui.add_space(20.0_f32);
        egui::Frame::new()
            .fill(p.panel.gamma_multiply(0.65_f32))
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(14, 14))
            .show(ui, |ui| {
                ui.set_min_width((card_w - 30.0_f32).max(60.0_f32));
                ui.label(RichText::new("No active work yet").size(13.5_f32).strong().color(p.text));
                ui.add_space(3.0_f32);
                ui.label(RichText::new("Give the ensemble a brief so personas converge here.").size(11.5_f32).color(p.muted));
                ui.add_space(8.0_f32);
                if ui
                    .add(theme::primary("+ Brief"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    actions.push(Action::NewBrief);
                }
            });
        return;
    }

    // Center 1-2 work cards vertically so the Work prism sits gracefully across from Personas.
    let height_key = ui.id().with((
        "col2-works-content-h",
        works.first().map(|w| w.id.as_str()),
        works.len(),
        card_w as i32,
    ));
    let can_center = works.len() <= 2 && col_rect.height() > 260.0_f32;
    let prev_measured = if can_center {
        ui.ctx().data(|d| d.get_temp::<f32>(height_key))
    } else {
        None
    };
    let top_pad = if can_center {
        match prev_measured {
            Some(content_h) if content_h > 20.0_f32 && content_h < col_rect.height() - 24.0_f32 => {
                ((col_rect.height() - content_h) * 0.42_f32).clamp(0.0_f32, col_rect.height() * 0.30_f32)
            }
            Some(_) => 0.0_f32,
            None => {
                if works.len() == 1 {
                    (col_rect.height() * 0.16_f32).clamp(12.0_f32, 92.0_f32)
                } else {
                    12.0_f32
                }
            }
        }
    } else {
        0.0_f32
    };

    egui::ScrollArea::vertical()
        .id_salt("stage-works")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(card_w);
            if top_pad > 0.5_f32 {
                ui.add_space(top_pad);
            }
            let start_y = ui.cursor().min.y;
            ui.spacing_mut().item_spacing.y = 12.0_f32;
            for work in works {
                let card_rect = paint_work_card(
                    ui,
                    view,
                    work,
                    card_w,
                    active_lit,
                    has_focus,
                    hovered_node,
                    time,
                    focus,
                    next_hovered,
                    p,
                    dark,
                );
                if card_rect.intersects(col_rect) {
                    let vis_top = card_rect.top().max(col_rect.top());
                    let vis_bottom = card_rect.bottom().min(col_rect.bottom());
                    if vis_bottom > vis_top + 4.0_f32 {
                        let inset = 12.0_f32.min((vis_bottom - vis_top) * 0.5_f32);
                        let anchor_y = card_rect
                            .center()
                            .y
                            .clamp(vis_top + inset, vis_bottom - inset);
                        let anchor_rect = Rect::from_min_max(
                            pos2(card_rect.left(), anchor_y),
                            pos2(card_rect.right(), anchor_y),
                        );
                        work_rects.insert(work.id.clone(), anchor_rect);
                    }
                }
            }
            let content_h = (ui.cursor().min.y - start_y).max(0.0_f32);
            if can_center {
                ui.ctx().data_mut(|d| d.insert_temp(height_key, content_h));
                if prev_measured.is_none_or(|prev| (prev - content_h).abs() > 1.0_f32) {
                    ui.ctx().request_repaint();
                }
            }
            ui.add_space(8.0_f32);
        });
}

#[allow(clippy::too_many_arguments)]
fn paint_work_card(
    ui: &mut Ui,
    view: &View,
    work: &WorkNode,
    card_w: f32,
    active_lit: &BTreeSet<Node>,
    has_focus: bool,
    hovered_node: Option<&Node>,
    time: f64,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let model = view.model;
    let node = Node::Work(work.id.clone());
    let selected = *focus == Focus::Work(work.id.clone());
    let hovered = hovered_node == Some(&node);
    let is_lit = active_lit.contains(&node);
    let alpha = node_opacity(dark, &node, active_lit, has_focus);
    let work_live = work.is_open()
        && work
            .members
            .iter()
            .any(|m| model.persona(m).is_some_and(|person| person.state.is_live()));

    let base_fill = if work.is_open() {
        p.panel.lerp_to_gamma(p.accent, if dark { 0.04_f32 } else { 0.03_f32 })
    } else {
        p.panel
    };
    let fill = if selected {
        p.panel.lerp_to_gamma(p.accent, if dark { 0.13_f32 } else { 0.08_f32 })
    } else if hovered {
        base_fill.lerp_to_gamma(p.hover, if dark { 0.55_f32 } else { 0.45_f32 })
    } else {
        base_fill
    };

    let (base_border, elevated_ring) = if selected {
        let col = p.ink_on(p.accent, fill);
        (col, Some(Stroke::new(1.5_f32, col)))
    } else if hovered {
        let col = p.ink_on(p.accent, fill);
        (
            p.border.lerp_to_gamma(col, 0.55_f32),
            Some(Stroke::new(1.5_f32, col.gamma_multiply(0.80_f32))),
        )
    } else if work_live {
        let col = p.border.lerp_to_gamma(p.ink(TEAL), if dark { 0.62_f32 } else { 0.50_f32 });
        (col, Some(Stroke::new(1.3_f32, col)))
    } else if is_lit && !active_lit.is_empty() {
        let col = widgets::dual_border(p, dark, p.accent);
        (col, Some(Stroke::new(1.25_f32, col)))
    } else {
        (p.border, None)
    };

    let mut card_rect = Rect::NOTHING;
    ui.scope(|ui| {
        if alpha < 0.99_f32 {
            ui.multiply_opacity(alpha);
        }
        let inner_margin = Margin::symmetric(13, 11);
        let inner_w = (card_w - f32::from(inner_margin.left + inner_margin.right) - 2.0_f32).max(60.0_f32);
        let corner = CornerRadius::same(12);
        let mut work_clicked = false;
        let mut work_hovered = false;
        let mut any_outcome_hovered = false;

        let frame_resp = egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, base_border))
            .corner_radius(corner)
            .shadow(widgets::folio_shadow(dark))
            .inner_margin(inner_margin)
            .show(ui, |ui| {
                ui.set_width(inner_w);
                ui.set_min_width(inner_w);
                ui.spacing_mut().item_spacing.y = 6.0_f32;

                // Clickable top zone: status pill + counts + wrapped Work title
                let header_resp = ui
                    .vertical(|ui| {
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing.y = 6.0_f32;

                        // Row 1: LIVE / OPEN / DISSOLVED mono pill + right counts
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0_f32;
                            let (phase_label, phase_tone) = if work_live {
                                ("LIVE", TEAL)
                            } else if work.is_open() {
                                ("OPEN", theme::GREEN)
                            } else {
                                ("DISSOLVED", p.muted)
                            };
                            paint_work_phase_pill(ui, phase_label, phase_tone, work_live, time, p, dark);

                            let members_n = work.members.len();
                            let deliveries_n = work.deliveries.len();
                            let counts_text = if inner_w >= 265.0_f32 {
                                let p_word = if members_n == 1 { "persona" } else { "personas" };
                                let d_word = if deliveries_n == 1 { "delivery" } else { "deliveries" };
                                format!("{members_n} {p_word} · {deliveries_n} {d_word}")
                            } else {
                                format!("{members_n}p · {deliveries_n} del")
                            };
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(counts_text)
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(p.muted),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            });
                        });

                        // Row 2: Crisp wrapped Work Title (up to ~3 lines, never truncated to 3 words)
                        let title_text = if work.title.trim().is_empty() {
                            "Untitled work"
                        } else {
                            work.title.as_str()
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(title_text)
                                    .size(14.5_f32)
                                    .strong()
                                    .color(p.text),
                            )
                            .wrap_mode(TextWrapMode::Wrap)
                            .selectable(false),
                        );
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);

                let header_resp = if !work.need.trim().is_empty() {
                    header_resp.on_hover_text(clip(&work.need, 360))
                } else {
                    header_resp
                };
                if header_resp.hovered() {
                    work_hovered = true;
                }
                if header_resp.clicked() {
                    work_clicked = true;
                }

                // Row 3: Outcomes Breakdown inside the Work card
                if !work.outcomes.is_empty() {
                    ui.add_space(2.0_f32);
                    let rule_y = ui.cursor().min.y;
                    let rule_x0 = ui.cursor().left();
                    ui.painter().hline(
                        rule_x0..=rule_x0 + inner_w,
                        rule_y,
                        Stroke::new(0.75_f32, p.hairline),
                    );
                    ui.add_space(5.0_f32);

                    let outcomes_hdr = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "OUTCOMES ({}/{})",
                                    work.outcomes_complete,
                                    work.outcomes.len()
                                ))
                                .monospace()
                                .size(9.5_f32)
                                .extra_letter_spacing(0.9_f32)
                                .color(p.muted),
                            )
                            .sense(Sense::click())
                            .selectable(false),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if outcomes_hdr.hovered() {
                        work_hovered = true;
                    }
                    if outcomes_hdr.clicked() {
                        work_clicked = true;
                    }

                    ui.spacing_mut().item_spacing.y = 2.5_f32;
                    for outcome_ref in work.outcomes.iter().take(MAX_OUTCOME_ROWS) {
                        let Some(outcome) = model.outcome(outcome_ref) else {
                            continue;
                        };
                        if paint_outcome_row(
                            ui,
                            view,
                            outcome,
                            inner_w,
                            active_lit,
                            time,
                            focus,
                            next_hovered,
                            p,
                            dark,
                        ) {
                            any_outcome_hovered = true;
                        }
                    }

                    if work.outcomes.len() > MAX_OUTCOME_ROWS {
                        let extra = work.outcomes.len() - MAX_OUTCOME_ROWS;
                        let more_resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!("+{extra} more outcomes"))
                                        .size(10.5_f32)
                                        .color(p.muted),
                                )
                                .sense(Sense::click())
                                .selectable(false),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if more_resp.hovered() {
                            work_hovered = true;
                        }
                        if more_resp.clicked() {
                            work_clicked = true;
                        }
                    }
                }

                // Row 4: Verification / Readiness Bar
                if !work.deliveries.is_empty() {
                    ui.add_space(3.0_f32);
                    let foot_resp = ui
                        .vertical(|ui| {
                            ui.set_width(inner_w);
                            ui.spacing_mut().item_spacing.y = 4.0_f32;
                            paint_readiness_bar(ui, work, inner_w, p, dark);
                            paint_readiness_footer(ui, work, fill, p);
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if foot_resp.hovered() {
                        work_hovered = true;
                    }
                    if foot_resp.clicked() {
                        work_clicked = true;
                    }
                }
            });

        card_rect = frame_resp.response.rect;

        if work_live {
            let breath = 0.55_f32 + 0.45_f32 * (((time * 2.5_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
            let live_accent = p.border.lerp_to_gamma(TEAL, 0.55_f32 + 0.45_f32 * breath);
            design::specimen_card_chrome(ui.painter(), card_rect, 12.0_f32, Some(live_accent), p, dark);
            let spine_inset = 14.0_f32.min(card_rect.height() * 0.22_f32);
            let recv_spine = Rect::from_min_max(
                pos2(card_rect.left() + 2.5_f32, card_rect.top() + spine_inset),
                pos2(card_rect.left() + 5.0_f32, card_rect.bottom() - spine_inset),
            );
            ui.painter().rect_filled(
                recv_spine,
                CornerRadius::same(2),
                p.ink(TEAL).gamma_multiply(0.32_f32 + 0.48_f32 * breath),
            );
        } else if dark {
            ui.painter().line_segment(
                [
                    pos2(card_rect.left() + 14.0_f32, card_rect.top() + 1.0_f32),
                    pos2(card_rect.right() - 14.0_f32, card_rect.top() + 1.0_f32),
                ],
                Stroke::new(1.0_f32, p.specular),
            );
        }

        if let Some(ring) = elevated_ring {
            let draw_ring = if work_live && !selected && !hovered {
                let breath = 0.55_f32 + 0.45_f32 * (((time * 2.5_f64).sin() as f32) * 0.5_f32 + 0.5_f32);
                Stroke::new(ring.width, ring.color.gamma_multiply(0.68_f32 + 0.32_f32 * breath))
            } else {
                ring
            };
            ui.painter().rect_stroke(card_rect, corner, draw_ring, StrokeKind::Inside);
        }

        if (work_hovered || frame_resp.response.hovered()) && !any_outcome_hovered {
            *next_hovered = Some(node);
        }
        if work_clicked {
            if selected {
                *focus = Focus::None;
            } else {
                *focus = Focus::Work(work.id.clone());
            }
        }
    });

    card_rect
}

fn paint_work_phase_pill(
    ui: &mut Ui,
    label: &str,
    tone: Color32,
    live: bool,
    time: f64,
    p: theme::Palette,
    dark: bool,
) {
    let fill = if tone == p.muted {
        p.field
    } else {
        widgets::dual_wash(p, dark, tone)
    };
    let ink = p.ink_on(tone, fill);
    let galley = WidgetText::from(
        RichText::new(label)
            .monospace()
            .size(9.5_f32)
            .strong()
            .extra_letter_spacing(0.7_f32),
    )
    .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = galley.size();
    let dot_space = 11.0_f32;
    let (rect, _) = ui.allocate_exact_size(
        vec2(sz.x + dot_space + 12.0_f32, (sz.y + 4.0_f32).max(17.0_f32)),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(9), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(0.8_f32, ink.gamma_multiply(if tone == p.muted { 0.28_f32 } else { 0.42_f32 })),
        StrokeKind::Inside,
    );

    let dot_center = pos2(rect.left() + 8.5_f32, rect.center().y);
    if live {
        let pulse = ((time * 3.0_f64).sin() * 0.5_f64 + 0.5_f64) as f32;
        painter.circle_filled(dot_center, 4.6_f32 + pulse * 1.4_f32, ink.gamma_multiply(0.22_f32));
    }
    painter.circle_filled(dot_center, 3.0_f32, ink);
    painter.galley(
        pos2(rect.left() + dot_space + 5.0_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        ink,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_outcome_row(
    ui: &mut Ui,
    view: &View,
    outcome: &OutcomeNode,
    width: f32,
    active_lit: &BTreeSet<Node>,
    time: f64,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let selected = *focus == Focus::Outcome(outcome.reference.clone());
    let outcome_node = Node::Outcome(outcome.reference.clone());
    let outcome_lit = !active_lit.is_empty() && active_lit.contains(&outcome_node);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0_f32), Sense::click());
    let hovered = resp.hovered();

    let owner_col = if outcome.owner.is_empty() {
        p.muted
    } else {
        view.color(&outcome.owner)
    };
    let owner_persona = (!outcome.owner.is_empty()).then(|| view.model.persona(&outcome.owner)).flatten();
    let owner_live = owner_persona.is_some_and(|person| person.state.is_live());
    let actively_advancing = owner_live
        && owner_persona
            .is_some_and(|person| person.active_outcome_id.as_deref() == Some(outcome.reference.as_str()));
    let breath = if actively_advancing {
        0.50_f32 + 0.50_f32 * (((time * 2.8_f64).sin() as f32) * 0.5_f32 + 0.5_f32)
    } else {
        0.0_f32
    };

    let row_bg = if selected {
        widgets::dual_wash(p, dark, owner_col)
    } else if hovered {
        p.hover.gamma_multiply(if dark { 0.72_f32 } else { 0.80_f32 })
    } else if actively_advancing {
        p.panel.lerp_to_gamma(
            owner_col,
            (if dark { 0.08_f32 } else { 0.05_f32 }) + 0.045_f32 * breath,
        )
    } else if outcome_lit {
        p.panel.lerp_to_gamma(owner_col, if dark { 0.09_f32 } else { 0.06_f32 })
    } else {
        Color32::TRANSPARENT
    };

    let painter = ui.painter();
    if row_bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(5), row_bg);
        if selected {
            painter.rect_stroke(
                rect,
                CornerRadius::same(5),
                Stroke::new(1.0_f32, p.ink_on(owner_col, row_bg).gamma_multiply(0.65_f32)),
                StrokeKind::Inside,
            );
        }
    }

    let (glyph, glyph_tone) = outcome_state_visual(outcome, owner_live, p);
    let bg_for_contrast = if row_bg == Color32::TRANSPARENT { p.panel } else { row_bg };
    let owner_ink = p.ink_on(owner_col, bg_for_contrast);

    if actively_advancing {
        let edge_rect = Rect::from_min_max(
            pos2(rect.left() + 1.0_f32, rect.top() + 3.0_f32),
            pos2(rect.left() + 3.2_f32, rect.bottom() - 3.0_f32),
        );
        painter.rect_filled(
            edge_rect,
            CornerRadius::same(1),
            owner_ink.gamma_multiply(0.50_f32 + 0.45_f32 * breath),
        );
    }

    // Tiny colored owner dot (with subtle breathing halo when owner is actively advancing this outcome)
    let dot_c = pos2(rect.left() + 7.5_f32, rect.center().y);
    if actively_advancing {
        painter.circle_filled(
            dot_c,
            4.5_f32 + 1.1_f32 * breath,
            owner_ink.gamma_multiply(0.22_f32 * breath),
        );
    }
    painter.circle_filled(dot_c, 3.0_f32, owner_ink);

    // State glyph
    painter.text(
        pos2(rect.left() + 18.0_f32, rect.center().y),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(10.0_f32),
        p.ink_on(glyph_tone, bg_for_contrast),
    );

    // Crisp single-line truncated outcome title
    let text_x = rect.left() + 27.0_f32;
    let text_max_w = (rect.right() - text_x - 5.0_f32).max(30.0_f32);
    let label_col = if selected || hovered || outcome_lit {
        p.text
    } else {
        p.text.lerp_to_gamma(p.muted, 0.18_f32)
    };
    let galley = WidgetText::from(RichText::new(&outcome.short_title).size(11.5_f32).color(label_col))
        .into_galley(ui, Some(TextWrapMode::Truncate), text_max_w, TextStyle::Small);
    let gh = galley.size().y;
    painter.galley(
        pos2(text_x, rect.center().y - gh * 0.5_f32),
        galley,
        label_col,
    );

    // Rich hover tooltip (owner, state, full description, remaining count)
    let owner_name = if outcome.owner.is_empty() {
        "Unassigned"
    } else {
        view.model.label(&outcome.owner)
    };
    let state_clean = outcome.state.replace('_', " ");
    let rem_n = outcome.remaining.len();
    let mut tip = format!("{owner_name} · {state_clean}");
    if !outcome.description.trim().is_empty() {
        tip.push('\n');
        tip.push_str(&clip(&outcome.description, 260));
    }
    if rem_n > 0 {
        tip.push_str(&format!("\nRemaining: {rem_n}"));
        if let Some(first) = outcome.remaining.first() {
            tip.push_str(&format!(" — {}", clip(first, 110)));
        }
    }

    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    if hovered {
        *next_hovered = Some(outcome_node);
    }
    if resp.clicked() {
        if selected {
            *focus = Focus::None;
        } else {
            *focus = Focus::Outcome(outcome.reference.clone());
        }
    }
    hovered
}

fn outcome_state_visual(
    outcome: &OutcomeNode,
    owner_live: bool,
    p: theme::Palette,
) -> (&'static str, Color32) {
    let st = outcome.state.as_str();
    let own = outcome.ownership_state.as_str();
    if matches!(st, "complete" | "claimed_complete" | "achieved" | "done") || own == "claimed_complete" {
        ("●", theme::GREEN)
    } else if matches!(st, "partial" | "in_progress" | "active" | "working")
        || matches!(own, "ready_owner" | "waiting_owner")
    {
        ("◐", if owner_live { TEAL } else { p.amber })
    } else {
        ("○", p.muted)
    }
}

fn paint_readiness_bar(ui: &mut Ui, work: &WorkNode, width: f32, p: theme::Palette, dark: bool) {
    let total = work.deliveries.len().max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 4.5_f32), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), p.plinth);
    painter.rect_stroke(
        rect,
        CornerRadius::same(2),
        Stroke::new(0.5_f32, p.hairline),
        StrokeKind::Inside,
    );

    let verified_f = (work.deliveries_verified as f32 / total).clamp(0.0_f32, 1.0_f32);
    let issues_f = (work.deliveries_issues as f32 / total).clamp(0.0_f32, 1.0_f32 - verified_f);
    let mut x = rect.left();
    if verified_f > 0.0_f32 {
        let w = (rect.width() * verified_f).max(3.0_f32).min(rect.right() - x);
        let seg = Rect::from_min_max(pos2(x, rect.top()), pos2(x + w, rect.bottom()));
        painter.rect_filled(
            seg,
            CornerRadius::same(2),
            p.ink(theme::GREEN).gamma_multiply(if dark { 0.92_f32 } else { 0.88_f32 }),
        );
        x += w + 1.0_f32;
    }
    if issues_f > 0.0_f32 && x < rect.right() {
        let w = (rect.width() * issues_f).max(3.0_f32).min(rect.right() - x);
        let seg = Rect::from_min_max(pos2(x, rect.top()), pos2(x + w, rect.bottom()));
        painter.rect_filled(
            seg,
            CornerRadius::same(2),
            p.ink(CORAL_ISSUE).gamma_multiply(if dark { 0.92_f32 } else { 0.88_f32 }),
        );
    }
}

fn paint_readiness_footer(ui: &mut Ui, work: &WorkNode, card_fill: Color32, p: theme::Palette) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0_f32;
        if work.deliveries_verified > 0 || work.deliveries_issues > 0 {
            if work.deliveries_verified > 0 {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("✓ {} verified", work.deliveries_verified))
                            .monospace()
                            .size(10.0_f32)
                            .color(p.ink_on(theme::GREEN, card_fill)),
                    )
                    .selectable(false),
                );
            }
            if work.deliveries_verified > 0 && work.deliveries_issues > 0 {
                ui.add(
                    egui::Label::new(RichText::new("·").monospace().size(10.0_f32).color(p.muted))
                        .selectable(false),
                );
            }
            if work.deliveries_issues > 0 {
                let issue_label = if work.deliveries_issues == 1 {
                    "! 1 issue".to_owned()
                } else {
                    format!("! {} issues", work.deliveries_issues)
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(issue_label)
                            .monospace()
                            .size(10.0_f32)
                            .color(p.ink_on(CORAL_ISSUE, card_fill)),
                    )
                    .selectable(false),
                );
            }
        } else {
            let del_n = work.deliveries.len();
            let del_word = if del_n == 1 { "delivery" } else { "deliveries" };
            let summary = if work.deliveries_accepted > 0 {
                format!("{del_n} {del_word} · {} accepted", work.deliveries_accepted)
            } else {
                format!("{del_n} {del_word} · 0 reviewed")
            };
            ui.add(
                egui::Label::new(RichText::new(summary).monospace().size(10.0_f32).color(p.muted))
                    .selectable(false),
            );
        }
    });
}

fn delivery_has_issue(d: &DeliveryNode) -> bool {
    d.checks_failed > 0
}

fn delivery_is_verified(d: &DeliveryNode) -> bool {
    d.checks > 0 && d.checks_failed == 0
}

fn delivery_is_unreviewed(d: &DeliveryNode) -> bool {
    !d.reviewed && d.accepted.is_none()
}

fn paint_delivery_filters(
    ui: &mut Ui,
    scoped_deliveries: &[&DeliveryNode],
    col_w: f32,
    state: &mut State,
    p: theme::Palette,
    dark: bool,
) {
    let total_n = scoped_deliveries.len();
    let verified_n = scoped_deliveries.iter().filter(|d| delivery_is_verified(d)).count();
    let issues_n = scoped_deliveries.iter().filter(|d| delivery_has_issue(d)).count();
    let unrev_n = scoped_deliveries.iter().filter(|d| delivery_is_unreviewed(d)).count();

    let verbose_labels = [
        format!("All ({total_n})"),
        if verified_n > 0 { format!("✓ Verified ({verified_n})") } else { "✓ Verified".into() },
        if issues_n > 0 { format!("! Issues ({issues_n})") } else { "! Issues".into() },
        if unrev_n > 0 { format!("Review ({unrev_n})") } else { "Review".into() },
    ];
    let avail_w = col_w.min(ui.available_width());
    let verbose_total_w: f32 = verbose_labels
        .iter()
        .map(|lbl| {
            WidgetText::from(RichText::new(lbl.as_str()).size(10.5_f32).strong())
                .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
                .size()
                .x
                + 9.0_f32
        })
        .sum::<f32>()
        + 12.0_f32;
    let compact = col_w < 330.0_f32 || verbose_total_w > avail_w - 2.0_f32;

    let labels = if compact {
        [
            format!("All {total_n}"),
            format!("✓ {verified_n}"),
            format!("! {issues_n}"),
            if unrev_n > 0 { format!("Review {unrev_n}") } else { "Review".into() },
        ]
    } else {
        verbose_labels
    };

    let filters = [
        (DeliveryFilter::All, labels[0].as_str(), p.muted, "All deliveries"),
        (DeliveryFilter::Verified, labels[1].as_str(), theme::GREEN, "Verified checks passed"),
        (DeliveryFilter::Issues, labels[2].as_str(), CORAL_ISSUE, "Check issues"),
        (DeliveryFilter::Unreviewed, labels[3].as_str(), p.amber, "Awaiting operator review"),
    ];

    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 20.0_f32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0_f32, 4.0_f32);
            for (kind, label, tone, tip) in filters {
                if paint_filter_pill(ui, label, tip, tone, state.delivery_filter == kind, p, dark) {
                    state.delivery_filter = kind;
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_deliveries_column(
    ui: &mut Ui,
    view: &View,
    scoped_deliveries: &[&DeliveryNode],
    scoped_persona_count: usize,
    col_rect: Rect,
    state: &mut State,
    active_lit: &BTreeSet<Node>,
    has_focus: bool,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    delivery_rects: &mut Vec<(String, String, String, Rect)>,
    p: theme::Palette,
    dark: bool,
) {
    let card_w = (col_rect.width() - 8.0_f32).max(80.0_f32);
    ui.spacing_mut().item_spacing.y = 6.0_f32;

    // Inline filter bar (shown when scoped deliveries > 5 or an explicit filter is active)
    let show_filters = scoped_deliveries.len() > 5 || state.delivery_filter != DeliveryFilter::All;
    if show_filters {
        paint_delivery_filters(ui, scoped_deliveries, col_rect.width(), state, p, dark);
    }

    // Reset deliveries scroll position to top whenever Focus, Filter, or Scope changes
    let reset_scroll = state.last_delivery_scroll_key.0 != *focus
        || state.last_delivery_scroll_key.1 != state.delivery_filter
        || state.last_delivery_scroll_key.2.as_deref() != view.scope_work;
    if reset_scroll {
        state.last_delivery_scroll_key = (
            focus.clone(),
            state.delivery_filter,
            view.scope_work.map(str::to_owned),
        );
    }

    // Subtle tinted banner pill when a Persona is focused (only when deliveries exist & >1 persona)
    if !scoped_deliveries.is_empty() && scoped_persona_count > 1 {
        if let Focus::Persona(pid) = &*focus {
            let owner_col = view.color(pid);
            let fill = widgets::dual_wash(p, dark, owner_col);
            let ink = p.ink_on(owner_col, fill);
            let label = format!("Showing {}'s deliveries first", view.model.label(pid));
            let galley = WidgetText::from(RichText::new(label).size(11.0_f32).strong().color(ink))
                .into_galley(ui, Some(TextWrapMode::Truncate), (card_w - 26.0_f32).max(60.0_f32), TextStyle::Small);
            let sz = galley.size();
            let (rect, _) = ui.allocate_exact_size(vec2((sz.x + 24.0_f32).min(card_w), (sz.y + 8.0_f32).max(22.0_f32)), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(7),
                Stroke::new(0.85_f32, ink.gamma_multiply(0.40_f32)),
                StrokeKind::Inside,
            );
            ui.painter().circle_filled(pos2(rect.left() + 9.0_f32, rect.center().y), 3.0_f32, ink);
            ui.painter().galley(
                pos2(rect.left() + 17.0_f32, rect.center().y - sz.y * 0.5_f32),
                galley,
                ink,
            );
        }
    }

    // Filter and float deliveries connected to the focused node to the TOP (O(1) per delivery)
    let ordered: Vec<&DeliveryNode> = {
        let focus_target = match &*focus {
            Focus::Delivery(r) => DeliveryFocusTarget::Delivery {
                reference: r.as_str(),
                owner: view.model.delivery(r).map(|sel| sel.owner.as_str()),
            },
            Focus::Persona(pid) => DeliveryFocusTarget::Persona(pid.as_str()),
            Focus::Work(wid) => DeliveryFocusTarget::Work(wid.as_str()),
            Focus::Outcome(oref) => match view.model.outcome(oref) {
                Some(o) => DeliveryFocusTarget::Outcome {
                    owner: o.owner.as_str(),
                    work: o.work.as_str(),
                },
                None => DeliveryFocusTarget::OutcomeMissing,
            },
            _ => DeliveryFocusTarget::None,
        };
        let mut items: Vec<(u8, usize, &DeliveryNode)> = scoped_deliveries
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, d)| match state.delivery_filter {
                DeliveryFilter::All => true,
                DeliveryFilter::Verified => delivery_is_verified(d),
                DeliveryFilter::Issues => delivery_has_issue(d),
                DeliveryFilter::Unreviewed => delivery_is_unreviewed(d),
            })
            .map(|(idx, d)| (delivery_focus_priority(d, &focus_target), idx, d))
            .collect();
        if !matches!(focus_target, DeliveryFocusTarget::None) {
            items.sort_by_key(|&(prio, idx, _)| (prio, idx));
        }
        items.into_iter().map(|(_, _, d)| d).collect()
    };

    let list_viewport = Rect::from_min_max(
        pos2(col_rect.left(), ui.cursor().min.y),
        pos2(col_rect.right(), col_rect.bottom().max(ui.cursor().min.y + 20.0_f32)),
    );

    if ordered.is_empty() {
        ui.add_space(10.0_f32);
        let msg = if scoped_deliveries.is_empty() {
            "No deliverables yet."
        } else {
            "No deliverables match this filter."
        };
        ui.label(RichText::new(msg).size(12.0_f32).color(p.muted));
        if state.delivery_filter != DeliveryFilter::All
            && ui
                .small_button("Show all")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
        {
            state.delivery_filter = DeliveryFilter::All;
        }
        return;
    }

    let hovered_node = state.hovered.clone();
    let card_metrics = DeliveryCardMetrics::compute(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 8.0_f32;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("stage-deliveries")
            .auto_shrink([false, false]);
        if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.0_f32);
        }
        scroll.show_rows(ui, card_metrics.card_h, ordered.len(), |ui, row_range| {
            ui.set_min_width(card_w);
            let start = row_range.start.min(ordered.len());
            let end = row_range.end.min(ordered.len()).max(start);
            for &d in &ordered[start..end] {
                let card_rect = paint_delivery_card(
                    ui,
                    view,
                    d,
                    card_w,
                    card_metrics,
                    active_lit,
                    has_focus,
                    hovered_node.as_ref(),
                    focus,
                    next_hovered,
                    p,
                    dark,
                );
                let cy = card_rect.center().y;
                if cy >= list_viewport.top() && cy <= list_viewport.bottom() {
                    delivery_rects.push((
                        d.reference.clone(),
                        d.work.clone(),
                        d.owner.clone(),
                        card_rect,
                    ));
                }
            }
        });
    });
}

enum DeliveryFocusTarget<'a> {
    None,
    Delivery { reference: &'a str, owner: Option<&'a str> },
    Persona(&'a str),
    Work(&'a str),
    Outcome { owner: &'a str, work: &'a str },
    OutcomeMissing,
}

fn delivery_focus_priority(d: &DeliveryNode, target: &DeliveryFocusTarget<'_>) -> u8 {
    match *target {
        DeliveryFocusTarget::Delivery { reference, owner } => {
            if d.reference == reference {
                0
            } else if owner.is_some_and(|sel_owner| !sel_owner.is_empty() && sel_owner == d.owner) {
                1
            } else {
                2
            }
        }
        DeliveryFocusTarget::Persona(pid) => {
            if d.owner == pid { 0 } else { 1 }
        }
        DeliveryFocusTarget::Work(wid) => {
            if d.work == wid { 0 } else { 1 }
        }
        DeliveryFocusTarget::Outcome { owner, work } => {
            if !owner.is_empty() && d.owner == owner && d.work == work {
                0
            } else if d.work == work {
                1
            } else {
                2
            }
        }
        DeliveryFocusTarget::OutcomeMissing => 1,
        DeliveryFocusTarget::None => 0,
    }
}

fn paint_filter_pill(
    ui: &mut Ui,
    label: &str,
    tip: &str,
    tone: Color32,
    selected: bool,
    p: theme::Palette,
    dark: bool,
) -> bool {
    let fill = if selected {
        p.panel.lerp_to_gamma(tone, if dark { 0.24_f32 } else { 0.14_f32 })
    } else {
        p.field
    };
    let galley = WidgetText::from(RichText::new(label).size(10.5_f32).strong())
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let sz = galley.size();
    let (rect, resp) = ui.allocate_exact_size(
        vec2(sz.x + 9.0_f32, (sz.y + 5.0_f32).max(20.0_f32)),
        Sense::click(),
    );
    let hovered = resp.hovered();
    let draw_fill = if hovered && !selected { p.hover } else { fill };
    let draw_ink = if !selected && tone == p.muted {
        if hovered { p.text } else { p.muted }
    } else {
        p.ink_on(tone, draw_fill)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), draw_fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(
            if selected { 1.15_f32 } else { 0.8_f32 },
            if selected {
                draw_ink.gamma_multiply(0.75_f32)
            } else {
                p.border
            },
        ),
        StrokeKind::Inside,
    );
    painter.galley(
        pos2(rect.center().x - sz.x * 0.5_f32, rect.center().y - sz.y * 0.5_f32),
        galley,
        draw_ink,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

#[allow(clippy::too_many_arguments)]
fn paint_delivery_card(
    ui: &mut Ui,
    view: &View,
    d: &DeliveryNode,
    card_w: f32,
    metrics: DeliveryCardMetrics,
    active_lit: &BTreeSet<Node>,
    has_focus: bool,
    hovered_node: Option<&Node>,
    focus: &mut Focus,
    next_hovered: &mut Option<Node>,
    p: theme::Palette,
    dark: bool,
) -> Rect {
    let node = Node::Delivery(d.reference.clone());
    let selected = *focus == Focus::Delivery(d.reference.clone());
    let hovered = hovered_node == Some(&node);
    let is_lit = active_lit.contains(&node);
    let alpha = node_opacity(dark, &node, active_lit, has_focus);
    let owner_col = if d.owner.is_empty() {
        p.muted
    } else {
        view.color(&d.owner)
    };

    let fill = if selected {
        p.panel.lerp_to_gamma(owner_col, if dark { 0.14_f32 } else { 0.08_f32 })
    } else if hovered {
        p.panel.lerp_to_gamma(p.hover, if dark { 0.55_f32 } else { 0.45_f32 })
    } else {
        p.panel
    };

    let (base_border, elevated_ring) = if selected {
        let col = p.ink_on(owner_col, fill);
        (col, Some(Stroke::new(1.5_f32, col)))
    } else if hovered {
        let col = p.ink_on(owner_col, fill);
        (
            p.border.lerp_to_gamma(col, 0.55_f32),
            Some(Stroke::new(1.5_f32, col.gamma_multiply(0.80_f32))),
        )
    } else if is_lit && !active_lit.is_empty() {
        let col = widgets::dual_border(p, dark, owner_col);
        (col, Some(Stroke::new(1.25_f32, col)))
    } else {
        (p.border, None)
    };

    let mut card_rect = Rect::NOTHING;
    ui.scope(|ui| {
        if alpha < 0.99_f32 {
            ui.multiply_opacity(alpha);
        }
        let (_, rect) = ui.allocate_space(vec2(card_w, metrics.card_h));
        card_rect = rect;
        if !ui.is_rect_visible(rect) {
            return;
        }

        let corner = CornerRadius::same(9);
        {
            let painter = ui.painter();
            painter.add(Shape::from(widgets::folio_shadow(dark).as_shape(rect, corner)));
            painter.rect_filled(rect, corner, fill);
            painter.rect_stroke(rect, corner, Stroke::new(1.0_f32, base_border), StrokeKind::Inside);

            if dark {
                painter.line_segment(
                    [
                        pos2(rect.left() + 10.0_f32, rect.top() + 1.0_f32),
                        pos2(rect.right() - 10.0_f32, rect.top() + 1.0_f32),
                    ],
                    Stroke::new(1.0_f32, p.specular),
                );
            }
            if let Some(ring) = elevated_ring {
                painter.rect_stroke(rect, corner, ring, StrokeKind::Inside);
            }
        }

        let inner_rect = Rect::from_min_max(
            pos2(rect.left() + 11.0_f32, rect.top() + 7.0_f32),
            pos2((rect.right() - 11.0_f32).max(rect.left() + 12.0_f32), rect.bottom() - 7.0_f32),
        );
        let inner_w = inner_rect.width().max(56.0_f32);

        // Row 1: Owner dot + owner name · check/scope badge | right review stamp / time
        let header_rect = Rect::from_min_size(inner_rect.min, vec2(inner_w, metrics.header_h));
        paint_delivery_header(ui, view, d, header_rect, owner_col, fill, p, dark);

        // Row 2: Crisp 2-line wrapped Delivery Title (height scaled to active text line height)
        let title_rect = Rect::from_min_size(
            pos2(inner_rect.left(), inner_rect.top() + metrics.header_h + 2.0_f32),
            vec2(inner_w, metrics.title_h),
        );
        let title_clip = title_rect.intersect(ui.clip_rect());
        if title_clip.is_positive() {
            let budget = (((inner_w / 7.1_f32).floor() as usize).clamp(20, 64)) * 2;
            let title_galley = WidgetText::from(
                RichText::new(clip(&d.title, budget))
                    .size(12.5_f32)
                    .color(p.text),
            )
            .into_galley(ui, Some(TextWrapMode::Wrap), inner_w, TextStyle::Body);
            ui.painter()
                .with_clip_rect(title_clip)
                .galley(title_rect.min, title_galley, p.text);
        }

        // Row 3: Bottom-pinned artifact format pills (up to 4 unique) + right-aligned file count
        let footer_rect = Rect::from_min_size(
            pos2(inner_rect.left(), inner_rect.bottom() - metrics.footer_h),
            vec2(inner_w, metrics.footer_h),
        );
        paint_delivery_artifacts_row(ui, d, footer_rect, p, dark);

        let resp = ui
            .interact(rect, ui.id().with(("del-card", &d.reference)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.hovered() {
            *next_hovered = Some(node);
        }
        if resp.clicked() {
            if selected {
                *focus = Focus::None;
            } else {
                *focus = Focus::Delivery(d.reference.clone());
            }
        }
    });

    card_rect
}

#[allow(clippy::too_many_arguments)]
fn paint_delivery_header(
    ui: &Ui,
    view: &View,
    d: &DeliveryNode,
    header_rect: Rect,
    owner_col: Color32,
    card_fill: Color32,
    p: theme::Palette,
    dark: bool,
) {
    let header_clip = header_rect.intersect(ui.clip_rect());
    if !header_clip.is_positive() {
        return;
    }
    let inner_w = header_rect.width();
    let cy = header_rect.center().y;
    let owner_ink = p.ink_on(owner_col, card_fill);
    let owner_name = if d.owner.is_empty() {
        "Unassigned"
    } else {
        view.model.label(&d.owner)
    };

    let (stamp_text, stamp_col, stamp_strong) = match d.accepted {
        Some(true) => (Some("✓ Accepted".to_owned()), p.ink_on(theme::GREEN, card_fill), true),
        Some(false) => (Some("↩ Returned".to_owned()), p.ink_on(CORAL_ISSUE, card_fill), true),
        None => match d.issued_created {
            Some(ts) => (Some(clock(ts)), p.muted, false),
            None if d.reviewed => (Some("Reviewed".to_owned()), p.muted, false),
            None => (None, p.muted, false),
        },
    };

    let (badge_text, badge_tone): (Option<String>, Color32) = if d.checks_failed > 0 {
        (Some(format!("! {}", d.checks_failed)), CORAL_ISSUE)
    } else if d.checks_passed > 0 {
        (Some(format!("✓ {}", d.checks_passed)), theme::GREEN)
    } else if d.checks > 0 {
        (Some(format!("✓ {}", d.checks)), theme::GREEN)
    } else if !d.scope.trim().is_empty() {
        let label = match d.scope.as_str() {
            "claimed_complete" => "complete".to_owned(),
            other => other.replace('_', " "),
        };
        (Some(label), p.muted)
    } else {
        (None, p.muted)
    };

    let stamp_galley = stamp_text.as_deref().map(|txt| {
        let rt = if stamp_strong {
            RichText::new(txt).size(10.5_f32).strong().color(stamp_col)
        } else {
            RichText::new(txt).monospace().size(10.0_f32).color(stamp_col)
        };
        WidgetText::from(rt).into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small)
    });
    let stamp_w = stamp_galley.as_ref().map_or(0.0_f32, |g| g.size().x + 6.0_f32);

    let badge_prepared = badge_text.as_deref().map(|txt| {
        let fill = if badge_tone == p.muted {
            p.field
        } else {
            widgets::dual_wash(p, dark, badge_tone)
        };
        let ink = p.ink_on(badge_tone, fill);
        let galley = WidgetText::from(RichText::new(txt).monospace().size(9.5_f32).color(ink))
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
        let pill_w = galley.size().x + 11.0_f32;
        (galley, pill_w, fill, ink)
    });
    let badge_w = badge_prepared.as_ref().map_or(0.0_f32, |(_, pw, _, _)| pw + 5.0_f32);
    let show_badge = badge_prepared.is_some() && inner_w - stamp_w - badge_w - 17.0_f32 >= 32.0_f32;
    let used_badge_w = if show_badge { badge_w } else { 0.0_f32 };
    let owner_max_w = (inner_w - stamp_w - used_badge_w - 17.0_f32).max(28.0_f32);

    let painter = ui.painter().with_clip_rect(header_clip);
    let mut x = header_rect.left();

    painter.circle_filled(pos2(x + 3.5_f32, cy), 3.2_f32, owner_ink);
    x += 12.0_f32;

    let owner_galley = WidgetText::from(RichText::new(owner_name).size(11.5_f32).strong().color(owner_ink))
        .into_galley(ui, Some(TextWrapMode::Truncate), owner_max_w, TextStyle::Small);
    let osz = owner_galley.size();
    painter.galley(pos2(x, cy - osz.y * 0.5_f32), owner_galley, owner_ink);
    x += osz.x.min(owner_max_w) + 5.0_f32;

    if show_badge {
        if let Some((galley, pill_w, fill, ink)) = badge_prepared {
            let max_right = header_rect.right() - stamp_w;
            if x + pill_w <= max_right + 1.0_f32 {
                let bsz = galley.size();
                let pill_h = (bsz.y + 4.0_f32).clamp(17.0_f32, header_rect.height() - 2.0_f32);
                let pill_rect =
                    Rect::from_min_size(pos2(x, cy - pill_h * 0.5_f32), vec2(pill_w, pill_h));
                painter.rect_filled(pill_rect, CornerRadius::same(9), fill);
                painter.rect_stroke(
                    pill_rect,
                    CornerRadius::same(9),
                    Stroke::new(
                        0.75_f32,
                        ink.gamma_multiply(if badge_tone == p.muted { 0.25_f32 } else { 0.36_f32 }),
                    ),
                    StrokeKind::Inside,
                );
                painter.galley(
                    pos2(
                        pill_rect.center().x - bsz.x * 0.5_f32,
                        pill_rect.center().y - bsz.y * 0.5_f32,
                    ),
                    galley,
                    ink,
                );
            }
        }
    }

    if let Some(galley) = stamp_galley {
        let sz = galley.size();
        painter.galley(pos2(header_rect.right() - sz.x, cy - sz.y * 0.5_f32), galley, stamp_col);
    }
}

fn paint_delivery_artifacts_row(
    ui: &Ui,
    d: &DeliveryNode,
    footer_rect: Rect,
    p: theme::Palette,
    dark: bool,
) {
    let footer_clip = footer_rect.intersect(ui.clip_rect());
    if !footer_clip.is_positive() {
        return;
    }
    let inner_w = footer_rect.width();
    let cy = footer_rect.center().y;
    let mut unique_badges: Vec<(&str, [u8; 3])> = Vec::with_capacity(MAX_FORMAT_PILLS);
    for a in &d.artifacts {
        let badge = a.badge;
        if badge.is_empty() {
            continue;
        }
        if !unique_badges.iter().any(|(b, _)| *b == badge) {
            unique_badges.push((badge, a.color));
            if unique_badges.len() >= MAX_FORMAT_PILLS {
                break;
            }
        }
    }

    let file_n = d.artifacts.len();
    let files_label = if file_n == 0 {
        "record".to_owned()
    } else if file_n == 1 {
        "1 file".to_owned()
    } else {
        format!("{file_n} files")
    };
    let files_galley = WidgetText::from(RichText::new(files_label).monospace().size(10.0_f32).color(p.muted))
        .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let fsz = files_galley.size();
    let right_w = fsz.x + 8.0_f32;
    let avail_pills_w = (inner_w - right_w).max(0.0_f32);

    let painter = ui.painter().with_clip_rect(footer_clip);
    if unique_badges.is_empty() {
        if avail_pills_w >= 36.0_f32 {
            let rec_galley = WidgetText::from(RichText::new("Record only").size(10.0_f32).color(p.muted))
                .into_galley(
                    ui,
                    Some(TextWrapMode::Truncate),
                    avail_pills_w.min(72.0_f32),
                    TextStyle::Small,
                );
            let rsz = rec_galley.size();
            painter.galley(pos2(footer_rect.left(), cy - rsz.y * 0.5_f32), rec_galley, p.muted);
        }
    } else {
        let mut x = footer_rect.left();
        let mut used_w = 0.0_f32;
        for (badge, [r, g, b]) in unique_badges {
            let col = Color32::from_rgb(r, g, b);
            let fill = widgets::dual_wash(p, dark, col);
            let ink = p.ink_on(col, fill);
            let galley = WidgetText::from(
                RichText::new(badge).monospace().size(9.0_f32).strong().color(ink),
            )
            .into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
            let gsz = galley.size();
            let pill_w = gsz.x + 8.0_f32;
            if used_w + pill_w > avail_pills_w {
                break;
            }
            let pill_h = (gsz.y + 4.0_f32).clamp(16.0_f32, footer_rect.height() - 2.0_f32);
            let pill_rect =
                Rect::from_min_size(pos2(x, cy - pill_h * 0.5_f32), vec2(pill_w, pill_h));
            painter.rect_filled(pill_rect, CornerRadius::same(4), fill);
            painter.rect_stroke(
                pill_rect,
                CornerRadius::same(4),
                Stroke::new(0.7_f32, ink.gamma_multiply(0.36_f32)),
                StrokeKind::Inside,
            );
            painter.galley(
                pos2(
                    pill_rect.center().x - gsz.x * 0.5_f32,
                    pill_rect.center().y - gsz.y * 0.5_f32,
                ),
                galley,
                ink,
            );
            x += pill_w + 4.0_f32;
            used_w += pill_w + 4.0_f32;
        }
    }

    painter.galley(
        pos2(footer_rect.right() - fsz.x, cy - fsz.y * 0.5_f32),
        files_galley,
        p.muted,
    );
}

struct PeerArc<'a> {
    idx_a: usize,
    idx_b: usize,
    id_a: &'a str,
    id_b: &'a str,
    rect_a: Rect,
    rect_b: Rect,
    count: u32,
    last_seq: i64,
    snippet: Option<&'a str>,
}

#[allow(clippy::too_many_arguments)]
fn paint_peer_arcs(
    ui: &mut Ui,
    painter: &egui::Painter,
    view: &View,
    layout: &LayoutMetrics,
    persona_order: &[(String, Rect)],
    active_lit: &BTreeSet<Node>,
    time: f64,
    animating: bool,
    focus: &mut Focus,
    p: theme::Palette,
    dark: bool,
) {
    if persona_order.len() < 2 {
        return;
    }
    let model = view.model;
    let visible_idx: BTreeMap<&str, (usize, Rect)> = persona_order
        .iter()
        .enumerate()
        .map(|(i, (id, rect))| (id.as_str(), (i, *rect)))
        .collect();
    let mut arcs: Vec<PeerArc<'_>> = Vec::new();
    for (i, (id_a, rect_a)) in persona_order.iter().enumerate() {
        let Some(person_a) = model.persona(id_a) else {
            continue;
        };
        for link in &person_a.peers {
            if link.count == 0 {
                continue;
            }
            let Some(&(j, rect_b)) = visible_idx.get(link.peer.as_str()) else {
                continue;
            };
            if j <= i {
                continue;
            }
            arcs.push(PeerArc {
                idx_a: i,
                idx_b: j,
                id_a: id_a.as_str(),
                id_b: persona_order[j].0.as_str(),
                rect_a: *rect_a,
                rect_b,
                count: link.count,
                last_seq: link.last_seq,
                snippet: link.last_snippet.as_deref(),
            });
        }
    }
    if arcs.is_empty() {
        return;
    }

    // Identify top 6 strongest pairs for apex count pills
    let mut ranked: Vec<usize> = (0..arcs.len()).collect();
    ranked.sort_by(|&a, &b| arcs[b].count.cmp(&arcs[a].count));
    let top_pill_indices: BTreeSet<usize> = ranked.iter().copied().take(MAX_PEER_PILLS).collect();

    // Paint weaker arcs first so strongest arcs sit cleanly on top
    let mut draw_order: Vec<usize> = (0..arcs.len()).collect();
    draw_order.sort_by(|&a, &b| arcs[a].count.cmp(&arcs[b].count));

    let gutter_depth = (layout.col1.left() - layout.gutter_x0 - 4.0_f32).max(12.0_f32);
    let mut placed_pills: Vec<Rect> = Vec::new();
    let mut pill_specs: Vec<(usize, [Pos2; 4], Color32, bool)> = Vec::new();
    let mut hottest_spark: Option<([Pos2; 4], Color32, bool)> = None;

    for idx in draw_order {
        let arc = &arcs[idx];
        let p0 = pos2(arc.rect_a.left(), arc.rect_a.center().y);
        let p3 = pos2(arc.rect_b.left(), arc.rect_b.center().y);
        let frac = if persona_order.len() == 2 {
            0.85_f32
        } else {
            let span = (arc.idx_b - arc.idx_a) as f32;
            let stagger = ((arc.idx_a % 3) as f32) * 0.06_f32;
            (0.55_f32 + 0.22_f32 * (span - 1.0_f32).min(3.0_f32) + stagger).clamp(0.55_f32, 1.25_f32)
        };
        let depth = gutter_depth * frac;
        let ctrl = [p0, pos2(p0.x - depth, p0.y), pos2(p3.x - depth, p3.y), p3];

        let col_a = p.ink(view.color(arc.id_a));
        let col_b = p.ink(view.color(arc.id_b));
        let blended = col_a.lerp_to_gamma(col_b, 0.5_f32);

        let hottest_dir = model.hottest_peer_edge.as_ref().and_then(|(from, to, _ts)| {
            if from.as_str() == arc.id_a && to.as_str() == arc.id_b {
                Some(true)
            } else if from.as_str() == arc.id_b && to.as_str() == arc.id_a {
                Some(false)
            } else {
                None
            }
        });

        let a_lit = active_lit.contains(&Node::Persona(arc.id_a.to_owned()));
        let b_lit = active_lit.contains(&Node::Persona(arc.id_b.to_owned()));
        let endpoint_lit = !active_lit.is_empty() && (a_lit || b_lit);
        let dimmed = !active_lit.is_empty() && !endpoint_lit;

        let alpha = if endpoint_lit {
            0.85_f32
        } else if dimmed {
            if dark { 0.10_f32 } else { 0.18_f32 }
        } else if hottest_dir.is_some() {
            if dark { 0.52_f32 } else { 0.60_f32 }
        } else if dark {
            0.28_f32
        } else {
            0.40_f32
        };
        let stroke_w = 1.2_f32 + (arc.count as f32).ln().clamp(0.0_f32, 2.2_f32);
        let stroke = Stroke::new(stroke_w, blended.gamma_multiply(alpha));

        paint_bezier_solid(painter, ctrl, stroke, 20);
        painter.circle_filled(p0, 2.3_f32, blended.gamma_multiply(alpha.max(0.25_f32)));
        painter.circle_filled(p3, 2.3_f32, blended.gamma_multiply(alpha.max(0.25_f32)));

        if let Some(forward) = hottest_dir {
            if !dimmed {
                let spark_col = if forward { col_a } else { col_b }.lerp_to_gamma(p.ink(TEAL), 0.35_f32);
                hottest_spark = Some((ctrl, spark_col, forward));
            }
        }

        if top_pill_indices.contains(&idx) {
            pill_specs.push((idx, ctrl, blended, endpoint_lit));
        }
    }

    // Live directional conversation spark along the hottest peer arc (`Forge ↔ Orion`)
    if let Some((ctrl, spark_col, forward)) = hottest_spark {
        if animating {
            let u = ((time * 0.36_f64) % 1.0_f64) as f32;
            let t = if forward { u } else { 1.0_f32 - u };
            let env = (u / 0.10_f32).min(1.0_f32) * ((1.0_f32 - u) / 0.10_f32).min(1.0_f32);
            let trail_u = (u - 0.055_f32).rem_euclid(1.0_f32);
            let trail_t = if forward { trail_u } else { 1.0_f32 - trail_u };
            let trail_env =
                (trail_u / 0.10_f32).min(1.0_f32) * ((1.0_f32 - trail_u) / 0.10_f32).min(1.0_f32);
            let trail_pt = bezier_point(ctrl, trail_t);
            painter.circle_filled(
                trail_pt,
                3.6_f32,
                spark_col.gamma_multiply(0.14_f32 * trail_env),
            );
            painter.circle_filled(
                trail_pt,
                1.8_f32,
                spark_col.gamma_multiply(0.55_f32 * trail_env),
            );
            let pt = bezier_point(ctrl, t);
            painter.circle_filled(pt, 5.8_f32, spark_col.gamma_multiply(0.22_f32 * env));
            painter.circle_filled(pt, 2.9_f32, spark_col.gamma_multiply(0.95_f32 * env));
            painter.circle_filled(
                pt,
                1.2_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, (215.0_f32 * env) as u8),
            );
        } else {
            // Calm static marker when workspace is completely idle (0.0 Hz)
            let pt = bezier_point(ctrl, if forward { 0.56_f32 } else { 0.44_f32 });
            painter.circle_filled(pt, 4.2_f32, spark_col.gamma_multiply(0.18_f32));
            painter.circle_filled(pt, 2.1_f32, spark_col.gamma_multiply(0.75_f32));
        }
    }

    // Pass 1: Layout apex count pills (strongest first), resolve hover/click, and re-stroke any hovered arc BEFORE painting pills.
    pill_specs.sort_by(|a, b| arcs[b.0].count.cmp(&arcs[a.0].count));
    let max_pill_w = (layout.col1.left() - layout.gutter_x0 - 2.0_f32).max(20.0_f32);
    let mut pills_to_paint = Vec::with_capacity(pill_specs.len());
    for (idx, ctrl, blended, endpoint_lit) in pill_specs {
        let arc = &arcs[idx];
        let text = format!("×{}", arc.count);
        let galley = WidgetText::from(RichText::new(&text).monospace().size(9.0_f32).strong())
            .into_galley(
                ui,
                Some(TextWrapMode::Truncate),
                (max_pill_w - 7.0_f32).max(12.0_f32),
                TextStyle::Small,
            );
        let pill_w = (galley.size().x + 7.0_f32).min(max_pill_w);
        let pill_h = (galley.size().y + 3.0_f32).max(14.0_f32);

        // Try curve apex, then slight offsets along curve to avoid pill crowding or overlap
        let mut chosen_rect = None;
        for t in [0.50_f32, 0.38_f32, 0.62_f32, 0.28_f32, 0.72_f32, 0.22_f32, 0.78_f32] {
            let pt = bezier_point(ctrl, t);
            let min_x = layout.gutter_x0 + 1.0_f32;
            let max_x = (layout.col1.left() - pill_w - 2.0_f32).max(min_x);
            let cx_left = (pt.x - pill_w * 0.5_f32).clamp(min_x, max_x);
            let cand = Rect::from_min_size(pos2(cx_left, pt.y - pill_h * 0.5_f32), vec2(pill_w, pill_h));
            let collides = placed_pills.iter().any(|r| {
                (r.center().y - cand.center().y).abs() < PEER_PILL_MIN_DY
                    || r.expand(2.5_f32).intersects(cand)
            });
            if layout.body_clip.contains_rect(cand) && !collides {
                chosen_rect = Some(cand);
                break;
            }
        }
        let Some(pill_rect) = chosen_rect else {
            continue;
        };
        placed_pills.push(pill_rect);

        let label_a = model.label(arc.id_a);
        let label_b = model.label(arc.id_b);
        let tip = match arc.snippet.filter(|s| !s.trim().is_empty()) {
            Some(snip) => format!(
                "{label_a} ↔ {label_b} · {} exchanges\nLatest: \"{}\"",
                arc.count,
                clip(snip, 140)
            ),
            None => format!("{label_a} ↔ {label_b} · {} exchanges", arc.count),
        };
        let resp = ui
            .interact(pill_rect, ui.id().with(("peer-arc-pill", arc.id_a, arc.id_b)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip);

        let hovered = resp.hovered();
        if hovered {
            // Re-stroke arc vividly on direct pill hover before painting pills (clean Z-order)
            let hover_w = 1.4_f32 + (arc.count as f32).ln().clamp(0.0_f32, 2.2_f32);
            paint_bezier_solid(painter, ctrl, Stroke::new(hover_w, blended.gamma_multiply(0.88_f32)), 20);
            painter.circle_filled(ctrl[0], 2.6_f32, blended.gamma_multiply(0.92_f32));
            painter.circle_filled(ctrl[3], 2.6_f32, blended.gamma_multiply(0.92_f32));
        }
        if resp.clicked() {
            *focus = Focus::Event(arc.last_seq);
        }
        pills_to_paint.push((pill_rect, galley, blended, endpoint_lit || hovered));
    }

    // Pass 2: Paint all apex pills cleanly above every arc stroke.
    for (pill_rect, galley, blended, bright) in pills_to_paint {
        let pill_fill = if bright {
            p.panel.lerp_to_gamma(blended, if dark { 0.24_f32 } else { 0.14_f32 })
        } else {
            p.panel.lerp_to_gamma(p.field, 0.5_f32)
        };
        let ink = if bright {
            p.ink_on(blended, pill_fill)
        } else {
            p.muted
        };
        painter.rect_filled(pill_rect, CornerRadius::same(7), pill_fill);
        painter.rect_stroke(
            pill_rect,
            CornerRadius::same(7),
            Stroke::new(
                if bright { 1.0_f32 } else { 0.75_f32 },
                blended.gamma_multiply(if bright {
                    0.85_f32
                } else if dark {
                    0.36_f32
                } else {
                    0.46_f32
                }),
            ),
            StrokeKind::Inside,
        );
        let gsz = galley.size();
        painter.galley(
            pos2(
                pill_rect.center().x - gsz.x * 0.5_f32,
                pill_rect.center().y - gsz.y * 0.5_f32,
            ),
            galley,
            ink,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_persona_work_strands(
    painter: &egui::Painter,
    view: &View,
    scoped_personas: &[&PersonaNow],
    persona_rects: &BTreeMap<String, Rect>,
    work_rects: &BTreeMap<String, Rect>,
    active_lit: &BTreeSet<Node>,
    focus: &Focus,
    time: f64,
    p: theme::Palette,
    dark: bool,
) {
    let model = view.model;
    let mut links: BTreeSet<(String, String)> = BTreeSet::new();

    for edge in &model.edges {
        if edge.kind == EdgeKind::Participates {
            if let (Node::Persona(pid), Node::Work(wid)) = (&edge.from, &edge.to) {
                if persona_rects.contains_key(pid) && work_rects.contains_key(wid) {
                    links.insert((pid.clone(), wid.clone()));
                }
            }
        }
    }
    for person in scoped_personas {
        if !persona_rects.contains_key(&person.id) {
            continue;
        }
        if let Some(wid) = &person.work {
            if work_rects.contains_key(wid) {
                links.insert((person.id.clone(), wid.clone()));
            }
        }
        for wid in &person.works {
            if work_rects.contains_key(wid) {
                links.insert((person.id.clone(), wid.clone()));
            }
        }
    }

    // Order: dimmed first (0), default middle (1), highlighted/live on top (2)
    let mut ordered: Vec<(u8, String, String)> = links
        .into_iter()
        .map(|(pid, wid)| {
            let is_live = model.persona(&pid).is_some_and(|person| person.state.is_live());
            let both_lit = active_lit.contains(&Node::Persona(pid.clone()))
                && active_lit.contains(&Node::Work(wid.clone()));
            let is_peer_in_persona_focus = matches!(focus, Focus::Persona(fp) if fp != &pid);
            let layer = if both_lit {
                if is_peer_in_persona_focus { 1 } else { 2 }
            } else if active_lit.is_empty() && is_live {
                2
            } else if !active_lit.is_empty() {
                0
            } else {
                1
            };
            (layer, pid, wid)
        })
        .collect();
    ordered.sort_by_key(|(layer, _, _)| *layer);

    for (layer, pid, wid) in ordered {
        let Some(&p_rect) = persona_rects.get(&pid) else { continue };
        let Some(&w_rect) = work_rects.get(&wid) else { continue };
        let start = p_rect.right_center();
        let end = w_rect.left_center();
        let dx = (end.x - start.x) * 0.48_f32;
        let ctrl = [start, pos2(start.x + dx, start.y), pos2(end.x - dx, end.y), end];

        let person = model.persona(&pid);
        let is_live = person.is_some_and(|pr| pr.state.is_live());
        let is_waiting = person.is_some_and(|pr| pr.state == NowState::Waiting);
        let both_lit = active_lit.contains(&Node::Persona(pid.clone()))
            && active_lit.contains(&Node::Work(wid.clone()));

        let base_col = p.ink(view.color(&pid));
        let strand_col = if is_live {
            base_col.lerp_to_gamma(p.ink(TEAL), 0.45_f32)
        } else {
            base_col
        };

        let (width, alpha) = match layer {
            2 => (2.2_f32, 0.90_f32),
            0 => (1.0_f32, if dark { 0.12_f32 } else { 0.20_f32 }),
            _ => (1.3_f32, if dark { 0.48_f32 } else { 0.56_f32 }),
        };

        if layer == 2 {
            // Soft outer optical bloom behind highlighted/live strands
            paint_bezier_solid(painter, ctrl, Stroke::new(5.2_f32, strand_col.gamma_multiply(0.15_f32)), 22);
        }

        let stroke = Stroke::new(width, strand_col.gamma_multiply(alpha));
        if is_waiting && !both_lit && layer != 0 {
            paint_bezier_dashed(painter, ctrl, stroke, 22);
        } else {
            paint_bezier_solid(painter, ctrl, stroke, 22);
        }

        // Multi-packet kinetic energy trails (3 staggered luminous pulse packets along the Bézier strand)
        if is_live && layer != 0 {
            let streaming = person.is_some_and(|pr| pr.stream_bytes > 0 || pr.live_draft.is_some());
            let speed = if streaming { 0.50_f64 } else { 0.38_f64 };
            let phase = phase_for(&pid);
            let lead_t = ((time * speed + phase) % 1.0_f64) as f32;
            paint_strand_pulse_train(painter, ctrl, strand_col, lead_t, 1.0_f32);
            if streaming {
                let echo_t = (lead_t + 0.5_f32) % 1.0_f32;
                paint_strand_pulse_train(painter, ctrl, strand_col, echo_t, 0.72_f32);
            }
        }
    }
}

fn paint_strand_pulse_train(
    painter: &egui::Painter,
    ctrl: [Pos2; 4],
    strand_col: Color32,
    lead_t: f32,
    intensity: f32,
) {
    // 3 staggered packets: leading crisp orb + 2 soft trailing glow halos
    const PACKETS: [(f32, f32, f32, bool); 3] = [
        (-0.125_f32, 0.54_f32, 0.42_f32, false),
        (-0.062_f32, 0.76_f32, 0.72_f32, false),
        (0.000_f32, 1.00_f32, 1.00_f32, true),
    ];
    for (offset, r_scale, a_scale, has_core) in PACKETS {
        let t = (lead_t + offset).rem_euclid(1.0_f32);
        let env = ((t / 0.085_f32).min(1.0_f32) * ((1.0_f32 - t) / 0.085_f32).min(1.0_f32))
            .clamp(0.0_f32, 1.0_f32);
        if env <= 0.02_f32 {
            continue;
        }
        let pt = bezier_point(ctrl, t);
        let alpha = a_scale * intensity * env;
        painter.circle_filled(
            pt,
            7.4_f32 * r_scale,
            strand_col.gamma_multiply(0.18_f32 * alpha),
        );
        painter.circle_filled(
            pt,
            3.5_f32 * r_scale,
            strand_col.gamma_multiply(alpha),
        );
        if has_core {
            painter.circle_filled(
                pt,
                1.45_f32 * intensity.max(0.75_f32),
                Color32::from_rgba_unmultiplied(255, 255, 255, (225.0_f32 * env * intensity) as u8),
            );
        }
    }
}

fn paint_work_delivery_strands(
    painter: &egui::Painter,
    view: &View,
    work_rects: &BTreeMap<String, Rect>,
    delivery_rects: &[(String, String, String, Rect)],
    active_lit: &BTreeSet<Node>,
    p: theme::Palette,
    dark: bool,
) {
    let mut ordered: Vec<(u8, usize)> = delivery_rects
        .iter()
        .enumerate()
        .map(|(i, (d_ref, _, _, _))| {
            let d_lit = active_lit.contains(&Node::Delivery(d_ref.clone()));
            let layer = if !active_lit.is_empty() && d_lit {
                2
            } else if !active_lit.is_empty() {
                0
            } else {
                1
            };
            (layer, i)
        })
        .collect();
    ordered.sort_by_key(|&(layer, _)| layer);

    for (layer, i) in ordered {
        let (_, ref wid, ref owner_id, d_rect) = delivery_rects[i];
        let Some(&w_rect) = work_rects.get(wid) else {
            continue;
        };
        let start = w_rect.right_center();
        let end = d_rect.left_center();
        let dx = (end.x - start.x) * 0.48_f32;
        let ctrl = [start, pos2(start.x + dx, start.y), pos2(end.x - dx, end.y), end];

        let owner_ink = if owner_id.is_empty() {
            p.muted
        } else {
            p.ink(view.color(owner_id))
        };
        match layer {
            2 => {
                paint_bezier_solid(painter, ctrl, Stroke::new(4.6_f32, owner_ink.gamma_multiply(0.14_f32)), 20);
                paint_bezier_solid(painter, ctrl, Stroke::new(2.0_f32, owner_ink.gamma_multiply(0.85_f32)), 20);
            }
            0 => {
                let alpha = if dark { 0.10_f32 } else { 0.18_f32 };
                paint_bezier_solid(painter, ctrl, Stroke::new(0.9_f32, owner_ink.gamma_multiply(alpha)), 18);
            }
            _ => {
                let alpha = if dark { 0.32_f32 } else { 0.42_f32 };
                paint_bezier_solid(painter, ctrl, Stroke::new(1.1_f32, owner_ink.gamma_multiply(alpha)), 20);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_anchor_ports(
    painter: &egui::Painter,
    view: &View,
    persona_rects: &BTreeMap<String, Rect>,
    work_rects: &BTreeMap<String, Rect>,
    delivery_rects: &[(String, String, String, Rect)],
    active_lit: &BTreeSet<Node>,
    p: theme::Palette,
    dark: bool,
) {
    let dimmed_alpha = if dark { 0.35_f32 } else { 0.55_f32 };

    // Persona right-edge anchor ports (4px) — omitted when no works are visible
    if !work_rects.is_empty() {
        for (pid, rect) in persona_rects {
            let node = Node::Persona(pid.clone());
            let is_live = view.model.persona(pid).is_some_and(|pr| pr.state.is_live());
            let lit = active_lit.is_empty() || active_lit.contains(&node);
            let col = p.ink(view.color(pid));
            let fill = if !lit {
                p.border.gamma_multiply(dimmed_alpha)
            } else if is_live || !active_lit.is_empty() {
                col
            } else {
                p.border.lerp_to_gamma(col, 0.55_f32)
            };
            let pt = rect.right_center();
            painter.circle_filled(pt, 5.2_f32, p.canvas);
            painter.circle_filled(pt, 4.0_f32, fill);
            if lit && !is_live && active_lit.is_empty() {
                painter.circle_filled(pt, 1.6_f32, p.panel);
            }
        }
    }

    // Work left & right anchor ports (4.5px) — omit right port when a work has no deliveries
    for (wid, rect) in work_rects {
        let work = view.model.work(wid);
        let node = Node::Work(wid.clone());
        let lit = active_lit.is_empty() || active_lit.contains(&node);
        let work_live = work.is_some_and(|w| {
            w.is_open()
                && w.members
                    .iter()
                    .any(|m| view.model.persona(m).is_some_and(|pr| pr.state.is_live()))
        });
        let accent_col = if work_live { p.ink(TEAL) } else { p.ink(p.accent) };
        let fill = if !lit {
            p.border.gamma_multiply(dimmed_alpha)
        } else if !active_lit.is_empty() || work_live {
            accent_col
        } else {
            p.border.lerp_to_gamma(accent_col, 0.45_f32)
        };
        let has_deliveries = work.is_some_and(|w| !w.deliveries.is_empty());
        let left_pt = rect.left_center();
        painter.circle_filled(left_pt, 5.8_f32, p.canvas);
        painter.circle_filled(left_pt, 4.5_f32, fill);
        if lit {
            painter.circle_filled(left_pt, 1.8_f32, p.panel);
        }
        if has_deliveries {
            let right_pt = rect.right_center();
            painter.circle_filled(right_pt, 5.8_f32, p.canvas);
            painter.circle_filled(right_pt, 4.5_f32, fill);
            if lit {
                painter.circle_filled(right_pt, 1.8_f32, p.panel);
            }
        }
    }

    // Delivery left-edge anchor ports tinted in owner color
    for (d_ref, _, owner_id, rect) in delivery_rects {
        let lit = active_lit.is_empty() || active_lit.contains(&Node::Delivery(d_ref.clone()));
        let col = if owner_id.is_empty() {
            p.muted
        } else {
            p.ink(view.color(owner_id))
        };
        let fill = if lit {
            col.gamma_multiply(if active_lit.is_empty() { 0.78_f32 } else { 0.95_f32 })
        } else {
            p.border.gamma_multiply(dimmed_alpha)
        };
        let pt = rect.left_center();
        painter.circle_filled(pt, 4.8_f32, p.canvas);
        painter.circle_filled(pt, 3.5_f32, fill);
    }
}

fn bezier_point(ctrl: [Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0_f32 - t;
    let uu = u * u;
    let tt = t * t;
    let uuu = uu * u;
    let ttt = tt * t;
    pos2(
        uuu * ctrl[0].x + 3.0_f32 * uu * t * ctrl[1].x + 3.0_f32 * u * tt * ctrl[2].x + ttt * ctrl[3].x,
        uuu * ctrl[0].y + 3.0_f32 * uu * t * ctrl[1].y + 3.0_f32 * u * tt * ctrl[2].y + ttt * ctrl[3].y,
    )
}

fn sample_bezier(ctrl: [Pos2; 4], steps: usize) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        pts.push(bezier_point(ctrl, i as f32 / steps as f32));
    }
    pts
}

fn paint_bezier_solid(painter: &egui::Painter, ctrl: [Pos2; 4], stroke: Stroke, steps: usize) {
    painter.add(Shape::line(sample_bezier(ctrl, steps), stroke));
}

fn paint_bezier_dashed(painter: &egui::Painter, ctrl: [Pos2; 4], stroke: Stroke, steps: usize) {
    let pts = sample_bezier(ctrl, steps);
    painter.extend(Shape::dashed_line(&pts, stroke, 4.5_f32, 3.5_f32));
}

fn phase_for(id: &str) -> f64 {
    let mut h = 0u64;
    for b in id.bytes() {
        h = h.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    (h % 1000) as f64 / 1000.0_f64
}
